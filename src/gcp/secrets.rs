//! The five Secret Manager calls gsecret makes. Global secrets only.

use crate::error::GsecretError;
use crate::gcp::client::GcpClient;
use crate::secret::SecretValue;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;
use zeroize::Zeroize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct SecretMeta {
    pub id: String,
    pub create_time: String,
    pub labels: BTreeMap<String, String>,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "SCREAMING_SNAKE_CASE")]
pub enum VersionState {
    Enabled,
    Disabled,
    Destroyed,
    Unknown,
}

impl VersionState {
    fn parse(s: &str) -> Self {
        match s {
            "ENABLED" => Self::Enabled,
            "DISABLED" => Self::Disabled,
            "DESTROYED" => Self::Destroyed,
            _ => Self::Unknown,
        }
    }

    pub fn as_str(self) -> &'static str {
        match self {
            Self::Enabled => "ENABLED",
            Self::Disabled => "DISABLED",
            Self::Destroyed => "DESTROYED",
            Self::Unknown => "UNKNOWN",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct VersionMeta {
    pub number: u64,
    pub state: VersionState,
    pub create_time: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawSecret {
    name: String,
    #[serde(default)]
    create_time: String,
    #[serde(default)]
    labels: BTreeMap<String, String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct RawVersion {
    name: String,
    #[serde(default)]
    state: String,
    #[serde(default)]
    create_time: String,
}

impl RawVersion {
    fn into_meta(self) -> Result<VersionMeta, GsecretError> {
        let number = last_segment(&self.name)
            .parse::<u64>()
            .map_err(|_| GsecretError::Gcp(format!("unexpected version name `{}`", self.name)))?;
        Ok(VersionMeta {
            number,
            state: VersionState::parse(&self.state),
            create_time: self.create_time,
        })
    }
}

#[derive(Deserialize)]
struct RawAccess {
    payload: RawPayload,
}

#[derive(Deserialize)]
struct RawPayload {
    #[serde(default)]
    data: String,
}

fn last_segment(name: &str) -> &str {
    name.rsplit('/').next().unwrap_or(name)
}

/// Ids go into URL paths, so anything outside Secret Manager's own alphabet
/// (letters, digits, `-`, `_`; projects may also use `.` and `:`) is refused.
pub fn check_id(id: &str) -> Result<(), GsecretError> {
    check(id, "secret", |c| {
        c.is_ascii_alphanumeric() || c == '-' || c == '_'
    })
}

fn check_project(id: &str) -> Result<(), GsecretError> {
    check(id, "project", |c| {
        c.is_ascii_alphanumeric() || matches!(c, '-' | '_' | '.' | ':')
    })
}

pub fn check_version(v: &str) -> Result<(), GsecretError> {
    if v == "latest" || (!v.is_empty() && v.chars().all(|c| c.is_ascii_digit())) {
        Ok(())
    } else {
        Err(GsecretError::Usage(format!(
            "invalid version `{v}`: use a number or `latest`"
        )))
    }
}

fn check(id: &str, what: &str, ok: impl Fn(char) -> bool) -> Result<(), GsecretError> {
    if id.is_empty() || id.len() > 255 || !id.chars().all(ok) {
        return Err(GsecretError::Usage(format!("invalid {what} id `{id}`")));
    }
    Ok(())
}

pub async fn list_secrets(c: &GcpClient, project: &str) -> Result<Vec<SecretMeta>, GsecretError> {
    check_project(project)?;
    let raw: Vec<RawSecret> = c
        .get_all(&format!("v1/projects/{project}/secrets"), "secrets")
        .await?;
    let mut out: Vec<SecretMeta> = raw
        .into_iter()
        .map(|r| SecretMeta {
            id: last_segment(&r.name).to_string(),
            create_time: r.create_time,
            labels: r.labels,
        })
        .collect();
    out.sort_by(|a, b| a.id.cmp(&b.id));
    Ok(out)
}

pub async fn list_versions(
    c: &GcpClient,
    project: &str,
    secret: &str,
) -> Result<Vec<VersionMeta>, GsecretError> {
    check_project(project)?;
    check_id(secret)?;
    let raw: Vec<RawVersion> = c
        .get_all(
            &format!("v1/projects/{project}/secrets/{secret}/versions"),
            "versions",
        )
        .await?;
    let mut out = raw
        .into_iter()
        .map(RawVersion::into_meta)
        .collect::<Result<Vec<_>, _>>()?;
    out.sort_by_key(|v| std::cmp::Reverse(v.number));
    Ok(out)
}

pub async fn access(
    c: &GcpClient,
    project: &str,
    secret: &str,
    version: &str,
) -> Result<SecretValue, GsecretError> {
    check_project(project)?;
    check_id(secret)?;
    check_version(version)?;
    let mut raw: RawAccess = c
        .get(&format!(
            "v1/projects/{project}/secrets/{secret}/versions/{version}:access"
        ))
        .await?;
    let decoded = STANDARD.decode(raw.payload.data.as_bytes());
    raw.payload.data.zeroize();
    decoded.map(SecretValue::new).map_err(|_| {
        GsecretError::Gcp("Secret Manager returned a payload that is not base64".into())
    })
}

pub async fn add_version(
    c: &GcpClient,
    project: &str,
    secret: &str,
    value: &SecretValue,
) -> Result<VersionMeta, GsecretError> {
    check_project(project)?;
    check_id(secret)?;
    let mut data = STANDARD.encode(value.expose());
    let body = serde_json::json!({ "payload": { "data": &data } });
    data.zeroize();
    let raw: Result<RawVersion, _> = c
        .post(
            &format!("v1/projects/{project}/secrets/{secret}:addVersion"),
            &body,
        )
        .await;
    // The request body holds the encoded value; scrub it once sent
    if let serde_json::Value::Object(mut m) = body
        && let Some(serde_json::Value::Object(mut p)) = m.remove("payload")
        && let Some(serde_json::Value::String(mut s)) = p.remove("data")
    {
        s.zeroize();
    }
    raw?.into_meta()
}

pub async fn disable_version(
    c: &GcpClient,
    project: &str,
    secret: &str,
    number: u64,
) -> Result<VersionMeta, GsecretError> {
    check_project(project)?;
    check_id(secret)?;
    let raw: RawVersion = c
        .post(
            &format!("v1/projects/{project}/secrets/{secret}/versions/{number}:disable"),
            &serde_json::json!({}),
        )
        .await?;
    raw.into_meta()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gcp::client::TokenSource;
    use serde_json::json;
    use wiremock::matchers::{body_json, method, path};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    fn client(server: &MockServer) -> GcpClient {
        GcpClient::new(TokenSource::Static("t".into()), server.uri())
    }

    #[tokio::test]
    async fn list_secrets_strips_the_resource_prefix() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/projects/p/secrets"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"secrets":[
                {"name":"projects/p/secrets/zeta","createTime":"2026-01-02T00:00:00Z"},
                {"name":"projects/p/secrets/db-pass","createTime":"2026-01-01T00:00:00Z","labels":{"team":"x"}}
            ]})))
            .mount(&server)
            .await;
        let got = list_secrets(&client(&server), "p").await.unwrap();
        assert_eq!(got[0].id, "db-pass");
        assert_eq!(got[0].labels.get("team").map(String::as_str), Some("x"));
        assert_eq!(got[1].id, "zeta");
    }

    #[tokio::test]
    async fn list_versions_sorts_newest_first() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/projects/p/secrets/s/versions"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"versions":[
                {"name":"projects/1/secrets/s/versions/1","state":"WHATEVER","createTime":"t1"},
                {"name":"projects/1/secrets/s/versions/3","state":"ENABLED","createTime":"t3"}
            ]})))
            .mount(&server)
            .await;
        let got = list_versions(&client(&server), "p", "s").await.unwrap();
        let numbers: Vec<u64> = got.iter().map(|v| v.number).collect();
        assert_eq!(numbers, [3, 1]);
        assert_eq!(got[0].state, VersionState::Enabled);
        assert_eq!(got[1].state, VersionState::Unknown);
    }

    #[tokio::test]
    async fn access_decodes_base64() {
        let server = MockServer::start().await;
        Mock::given(method("GET"))
            .and(path("/v1/projects/p/secrets/s/versions/latest:access"))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "name":"projects/1/secrets/s/versions/2","payload":{"data":"aHVudGVyMg=="}
            })))
            .mount(&server)
            .await;
        let v = access(&client(&server), "p", "s", "latest").await.unwrap();
        assert_eq!(v.expose(), b"hunter2");
    }

    #[tokio::test]
    async fn add_version_sends_base64_payload() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/projects/p/secrets/s:addVersion"))
            .and(body_json(json!({"payload":{"data":"aHVudGVyMg=="}})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "name":"projects/1/secrets/s/versions/4","state":"ENABLED","createTime":"t"
            })))
            .expect(1)
            .mount(&server)
            .await;
        let value = SecretValue::new(b"hunter2".to_vec());
        let v = add_version(&client(&server), "p", "s", &value)
            .await
            .unwrap();
        assert_eq!(v.number, 4);
    }

    #[tokio::test]
    async fn disable_version_posts_empty_object() {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path("/v1/projects/p/secrets/s/versions/2:disable"))
            .and(body_json(json!({})))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({
                "name":"projects/1/secrets/s/versions/2","state":"DISABLED","createTime":"t"
            })))
            .expect(1)
            .mount(&server)
            .await;
        let v = disable_version(&client(&server), "p", "s", 2)
            .await
            .unwrap();
        assert_eq!((v.number, v.state), (2, VersionState::Disabled));
    }

    #[test]
    fn a_secret_name_with_a_slash_is_refused() {
        assert!(check_id("a/b").is_err());
        assert!(check_id("").is_err());
        assert!(check_id("db_PASS-1").is_ok());
    }
}
