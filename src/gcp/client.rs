//! The REST client for Secret Manager.
//!
//! One token per client, reused until a 401, which renews it and retries the
//! request once (a 401 means the server did nothing). Only `GET` retries on
//! 429/503, three attempts in all: a repeated `addVersion` would create a
//! duplicate version, so `POST` is never retried for anything else.

use crate::config::Account;
use crate::error::GsecretError;
use crate::gcp::gcloud;
use reqwest::{Method, StatusCode};
use serde::de::DeserializeOwned;
use serde::Serialize;
use std::time::Duration;
use tokio::sync::Mutex;
use zeroize::Zeroizing;

pub const DEFAULT_BASE_URL: &str = "https://secretmanager.googleapis.com";
const GET_ATTEMPTS: u32 = 3;
const REQUEST_TIMEOUT: Duration = Duration::from_secs(30);

#[cfg(not(test))]
const BACKOFF: Duration = Duration::from_millis(500);
#[cfg(test)]
const BACKOFF: Duration = Duration::from_millis(1);

/// Redirects every request, and the token with it. It exists only in debug
/// builds: the binary people install has no way to send the token elsewhere,
/// and CI checks that the release binary does not contain the name.
#[cfg(debug_assertions)]
const ENDPOINT_VAR: &str = "GSECRET_SECRETMANAGER_URL";

#[cfg(debug_assertions)]
fn base_url_from(env: &dyn Fn(&str) -> Option<String>) -> String {
    env(ENDPOINT_VAR)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| DEFAULT_BASE_URL.to_string())
}

#[cfg(not(debug_assertions))]
fn base_url_from(_env: &dyn Fn(&str) -> Option<String>) -> String {
    DEFAULT_BASE_URL.to_string()
}

#[derive(Debug, Clone)]
pub enum TokenSource {
    Gcloud(Account),
    Static(String),
}

impl TokenSource {
    async fn fetch(&self) -> Result<String, GsecretError> {
        match self {
            Self::Gcloud(acct) => gcloud::access_token(acct).await,
            Self::Static(t) => Ok(t.clone()),
        }
    }

    fn auth_hint(&self) -> String {
        match self {
            Self::Gcloud(acct) => gcloud::login_hint(acct),
            Self::Static(_) => "check the credentials".into(),
        }
    }
}

pub struct GcpClient {
    http: reqwest::Client,
    base_url: String,
    source: TokenSource,
    token: Mutex<Option<String>>,
}

// The token never reaches a log or an error message
impl std::fmt::Debug for GcpClient {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("GcpClient")
            .field("base_url", &self.base_url)
            .finish_non_exhaustive()
    }
}

impl GcpClient {
    pub fn new(source: TokenSource, base_url: String) -> Self {
        let http = crate::http::client_builder()
            .timeout(REQUEST_TIMEOUT)
            .build()
            .unwrap_or_default();
        Self {
            http,
            base_url: base_url.trim_end_matches('/').to_string(),
            source,
            token: Mutex::new(None),
        }
    }

    /// The public endpoint. A debug build also honours
    /// `$GSECRET_SECRETMANAGER_URL`, so the tests can point it at a mock.
    pub fn for_account(acct: &Account) -> Self {
        let base = base_url_from(&|name| std::env::var(name).ok());
        Self::new(TokenSource::Gcloud(acct.clone()), base)
    }

    pub async fn get<T: DeserializeOwned>(&self, path: &str) -> Result<T, GsecretError> {
        let body = self.send(Method::GET, path, &[], None).await?;
        decode(path, &body)
    }

    /// Every page of a list call, following `nextPageToken`.
    pub async fn get_all<T: DeserializeOwned>(
        &self,
        path: &str,
        items_key: &str,
    ) -> Result<Vec<T>, GsecretError> {
        let mut out = Vec::new();
        let mut page_token: Option<String> = None;
        loop {
            let mut query = vec![("pageSize".to_string(), "250".to_string())];
            if let Some(t) = &page_token {
                query.push(("pageToken".to_string(), t.clone()));
            }
            let body = self.send(Method::GET, path, &query, None).await?;
            let mut page: serde_json::Value = decode(path, &body)?;
            if let Some(items) = page.get_mut(items_key).map(serde_json::Value::take) {
                let items: Vec<T> = serde_json::from_value(items).map_err(|e| {
                    GsecretError::Gcp(format!("unexpected response from {path}: {e}"))
                })?;
                out.extend(items);
            }
            match page.get("nextPageToken").and_then(|v| v.as_str()) {
                Some(t) if !t.is_empty() => page_token = Some(t.to_string()),
                _ => return Ok(out),
            }
        }
    }

    pub async fn post<B: Serialize, T: DeserializeOwned>(
        &self,
        path: &str,
        body: &B,
    ) -> Result<T, GsecretError> {
        let payload = serde_json::to_vec(body)
            .map_err(|e| GsecretError::Gcp(format!("failed to encode request: {e}")))?;
        // An addVersion body holds the encoded value; scrub this copy once sent
        let payload = Zeroizing::new(payload);
        let resp = self.send(Method::POST, path, &[], Some(&payload)).await?;
        decode(path, &resp)
    }

    async fn token(&self, renew: bool) -> Result<String, GsecretError> {
        let mut slot = self.token.lock().await;
        if renew || slot.is_none() {
            *slot = Some(self.source.fetch().await?);
        }
        Ok(slot.clone().unwrap_or_default())
    }

    async fn send(
        &self,
        method: Method,
        path: &str,
        query: &[(String, String)],
        body: Option<&[u8]>,
    ) -> Result<Vec<u8>, GsecretError> {
        let url = format!("{}/{}", self.base_url, path.trim_start_matches('/'));
        let retries = method == Method::GET;
        let mut attempt = 0;
        let mut renewed = false;
        loop {
            attempt += 1;
            let token = self.token(false).await?;
            let mut req = self
                .http
                .request(method.clone(), &url)
                .bearer_auth(&token)
                .query(query);
            if let Some(b) = body {
                req = req
                    .header(reqwest::header::CONTENT_TYPE, "application/json")
                    .body(b.to_vec());
            }
            let resp = match req.send().await {
                Ok(r) => r,
                Err(e) => {
                    return Err(GsecretError::Gcp(format!(
                        "request to Secret Manager failed: {}",
                        e.without_url()
                    )));
                }
            };
            let status = resp.status();
            let bytes = resp.bytes().await.map(|b| b.to_vec()).unwrap_or_default();
            if status.is_success() {
                return Ok(bytes);
            }
            if status == StatusCode::UNAUTHORIZED && !renewed {
                renewed = true;
                self.token(true).await?;
                attempt -= 1;
                continue;
            }
            let transient = matches!(
                status,
                StatusCode::TOO_MANY_REQUESTS | StatusCode::SERVICE_UNAVAILABLE
            );
            if retries && transient && attempt < GET_ATTEMPTS {
                tokio::time::sleep(BACKOFF * 2u32.pow(attempt - 1)).await;
                continue;
            }
            return Err(self.status_error(status, path, &bytes));
        }
    }

    fn status_error(&self, status: StatusCode, path: &str, body: &[u8]) -> GsecretError {
        let google = if is_access(path) {
            None
        } else {
            google_message(body)
        };
        let msg = match google {
            Some(m) => format!("{m} (HTTP {})", status.as_u16()),
            None => format!("Secret Manager returned HTTP {}", status.as_u16()),
        };
        match status {
            StatusCode::UNAUTHORIZED | StatusCode::FORBIDDEN => {
                GsecretError::Auth(format!("{msg}; {}", self.source.auth_hint()))
            }
            StatusCode::NOT_FOUND => GsecretError::NotFound(msg),
            _ => GsecretError::Gcp(msg),
        }
    }
}

// A `:access` response carries the value, so nothing of it may reach an error
fn is_access(path: &str) -> bool {
    path.ends_with(":access")
}

fn decode<T: DeserializeOwned>(path: &str, body: &[u8]) -> Result<T, GsecretError> {
    serde_json::from_slice(body).map_err(|e| {
        if is_access(path) {
            GsecretError::Gcp("unexpected response from Secret Manager to an access call".into())
        } else {
            GsecretError::Gcp(format!("unexpected response from {path}: {e}"))
        }
    })
}

fn google_message(body: &[u8]) -> Option<String> {
    let v: serde_json::Value = serde_json::from_slice(body).ok()?;
    v.get("error")?.get("message")?.as_str().map(str::to_string)
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde::Deserialize;
    use wiremock::matchers::{header, method, path, query_param, query_param_is_missing};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    #[derive(Debug, Deserialize)]
    struct Named {
        name: String,
    }

    fn client(server: &MockServer) -> GcpClient {
        GcpClient::new(TokenSource::Static("t".into()), server.uri())
    }

    #[cfg(debug_assertions)]
    #[test]
    fn the_endpoint_variable_points_the_client_at_that_base() {
        let got =
            base_url_from(&|name| (name == ENDPOINT_VAR).then(|| "http://127.0.0.1:9".to_string()));
        assert_eq!(got, "http://127.0.0.1:9");
    }

    #[test]
    fn without_the_variable_the_client_uses_the_public_endpoint() {
        assert_eq!(base_url_from(&|_| None), DEFAULT_BASE_URL);
        assert_eq!(base_url_from(&|_| Some(String::new())), DEFAULT_BASE_URL);
    }

    #[tokio::test]
    async fn get_sends_bearer_token() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/x"))
            .and(header("authorization", "Bearer t"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"name":"a"})))
            .expect(1)
            .mount(&server)
            .await;
        let got: Named = client(&server).get("v1/x").await.unwrap();
        assert_eq!(got.name, "a");
    }

    #[tokio::test]
    async fn get_all_follows_next_page_token() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/s"))
            .and(query_param_is_missing("pageToken"))
            .respond_with(
                ResponseTemplate::new(200).set_body_json(
                    serde_json::json!({"secrets":[{"name":"a"}],"nextPageToken":"p2"}),
                ),
            )
            .expect(1)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .and(path("/v1/s"))
            .and(query_param("pageToken", "p2"))
            .respond_with(
                ResponseTemplate::new(200)
                    .set_body_json(serde_json::json!({"secrets":[{"name":"b"}]})),
            )
            .expect(1)
            .mount(&server)
            .await;
        let got: Vec<Named> = client(&server).get_all("v1/s", "secrets").await.unwrap();
        let names: Vec<&str> = got.iter().map(|n| n.name.as_str()).collect();
        assert_eq!(names, ["a", "b"]);
    }

    #[tokio::test]
    async fn get_all_of_an_empty_list_is_empty() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({})))
            .mount(&server)
            .await;
        let got: Vec<Named> = client(&server).get_all("v1/s", "secrets").await.unwrap();
        assert!(got.is_empty());
    }

    #[tokio::test]
    async fn get_retries_503_then_succeeds() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(503))
            .up_to_n_times(2)
            .expect(2)
            .mount(&server)
            .await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_json(serde_json::json!({"name":"a"})))
            .expect(1)
            .mount(&server)
            .await;
        let got: Result<Named, _> = client(&server).get("v1/x").await;
        assert!(got.is_ok());
    }

    #[tokio::test]
    async fn get_gives_up_after_three_attempts() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(429))
            .expect(3)
            .mount(&server)
            .await;
        let got: Result<Named, _> = client(&server).get("v1/x").await;
        assert_eq!(got.unwrap_err().kind(), "gcp");
    }

    #[tokio::test]
    async fn post_is_never_retried() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(503))
            .expect(1)
            .mount(&server)
            .await;
        let got: Result<Named, _> = client(&server)
            .post("v1/x:addVersion", &serde_json::json!({}))
            .await;
        assert_eq!(got.unwrap_err().kind(), "gcp");
    }

    // A 307 keeps the method and the body, so following one would send a
    // value being published to wherever the Location header pointed
    #[tokio::test]
    async fn redirects_are_not_followed() {
        let elsewhere = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(200).set_body_string("{}"))
            .expect(0)
            .mount(&elsewhere)
            .await;
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(
                ResponseTemplate::new(307)
                    .insert_header("location", format!("{}/v1/x:addVersion", elsewhere.uri())),
            )
            .expect(1)
            .mount(&server)
            .await;
        let got: Result<serde_json::Value, _> = client(&server)
            .post(
                "v1/x:addVersion",
                &serde_json::json!({"payload": {"data": "c2VjcmV0"}}),
            )
            .await;
        assert_eq!(got.unwrap_err().kind(), "gcp");
    }

    #[tokio::test]
    async fn status_401_is_auth() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(401))
            .mount(&server)
            .await;
        let got: Result<Named, _> = client(&server).get("v1/x").await;
        assert_eq!(got.unwrap_err().kind(), "auth");
    }

    #[tokio::test]
    async fn status_404_is_not_found() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(404).set_body_json(
                serde_json::json!({"error":{"code":404,"message":"Secret [s] not found","status":"NOT_FOUND"}}),
            ))
            .mount(&server)
            .await;
        let err = client(&server).get::<Named>("v1/x").await.unwrap_err();
        assert_eq!(err.kind(), "not_found");
        assert!(err.message().contains("Secret [s] not found"), "{err}");
    }

    #[tokio::test]
    async fn google_error_message_is_surfaced() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .respond_with(ResponseTemplate::new(400).set_body_json(
                serde_json::json!({"error":{"code":400,"message":"bad payload","status":"INVALID_ARGUMENT"}}),
            ))
            .mount(&server)
            .await;
        let err = client(&server)
            .post::<_, Named>("v1/x:addVersion", &serde_json::json!({}))
            .await
            .unwrap_err();
        assert_eq!(err.kind(), "gcp");
        assert!(err.message().contains("bad payload"), "{err}");
    }

    #[tokio::test]
    async fn access_errors_never_carry_the_body() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .respond_with(ResponseTemplate::new(200).set_body_string("hunter2 is not json"))
            .mount(&server)
            .await;
        let err = client(&server)
            .get::<Named>("v1/p/versions/1:access")
            .await
            .unwrap_err();
        assert!(!err.message().contains("hunter2"), "{err}");
    }
}
