//! Cores shared by the CLI and the TUI. Each returns a typed result and
//! prints nothing.

use crate::error::GsecretError;
use crate::gcp::client::GcpClient;
use crate::gcp::secrets::{self, VersionState};
use crate::secret::SecretValue;
use serde::Serialize;

#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct RotateOutcome {
    pub new_version: u64,
    pub disabled: Vec<u64>,
    /// Versions still enabled because disabling them failed, with the reason.
    pub failed: Vec<(u64, String)>,
    /// Set when the new version was published but the versions could not be
    /// listed, so the previous ones may all still be enabled.
    pub list_error: Option<String>,
}

impl RotateOutcome {
    /// Everything the rotation set out to do was done.
    pub fn is_complete(&self) -> bool {
        self.failed.is_empty() && self.list_error.is_none()
    }
}

/// Publish `value` as a new version and, unless `keep_previous`, disable
/// every other enabled version. A failure to disable one version does not
/// stop the others; it is reported in `failed`.
pub async fn rotate(
    c: &GcpClient,
    project: &str,
    secret: &str,
    value: &SecretValue,
    keep_previous: bool,
) -> Result<RotateOutcome, GsecretError> {
    let new = secrets::add_version(c, project, secret, value).await?;
    let mut out = RotateOutcome {
        new_version: new.number,
        disabled: Vec::new(),
        failed: Vec::new(),
        list_error: None,
    };
    if keep_previous {
        return Ok(out);
    }
    // The version exists now: a failure from here on is reported in the
    // outcome, never as an error that would hide the publish
    let versions = match secrets::list_versions(c, project, secret).await {
        Ok(v) => v,
        Err(e) => {
            out.list_error = Some(e.to_string());
            return Ok(out);
        }
    };
    for v in versions
        .iter()
        .filter(|v| v.state == VersionState::Enabled && v.number != new.number)
    {
        match secrets::disable_version(c, project, secret, v.number).await {
            Ok(_) => out.disabled.push(v.number),
            Err(e) => out.failed.push((v.number, e.to_string())),
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gcp::client::TokenSource;
    use serde_json::json;
    use wiremock::matchers::{method, path, path_regex};
    use wiremock::{Mock, MockServer, ResponseTemplate};

    const BASE: &str = "/v1/projects/p/secrets/s";

    fn version(n: u64, state: &str) -> serde_json::Value {
        json!({"name": format!("projects/1/secrets/s/versions/{n}"), "state": state, "createTime": "t"})
    }

    async fn server_with_new_version_4(add_status: u16) -> MockServer {
        let server = MockServer::start().await;
        Mock::given(method("POST"))
            .and(path(format!("{BASE}:addVersion")))
            .respond_with(ResponseTemplate::new(add_status).set_body_json(version(4, "ENABLED")))
            .mount(&server)
            .await;
        server
    }

    async fn mount_versions(server: &MockServer) {
        Mock::given(method("GET"))
            .and(path(format!("{BASE}/versions")))
            .respond_with(ResponseTemplate::new(200).set_body_json(json!({"versions":[
                version(4, "ENABLED"), version(3, "ENABLED"), version(2, "ENABLED"), version(1, "DISABLED")
            ]})))
            .mount(server)
            .await;
    }

    async fn mount_disable(server: &MockServer, n: u64, status: u16, times: u64) {
        Mock::given(method("POST"))
            .and(path(format!("{BASE}/versions/{n}:disable")))
            .respond_with(ResponseTemplate::new(status).set_body_json(version(n, "DISABLED")))
            .expect(times)
            .mount(server)
            .await;
    }

    fn client(server: &MockServer) -> GcpClient {
        GcpClient::new(TokenSource::Static("t".into()), server.uri())
    }

    fn value() -> SecretValue {
        SecretValue::new(b"hunter2".to_vec())
    }

    #[tokio::test]
    async fn rotate_disables_every_other_enabled_version() {
        let server = server_with_new_version_4(200).await;
        mount_versions(&server).await;
        mount_disable(&server, 3, 200, 1).await;
        mount_disable(&server, 2, 200, 1).await;
        mount_disable(&server, 1, 200, 0).await;
        mount_disable(&server, 4, 200, 0).await;
        let out = rotate(&client(&server), "p", "s", &value(), false)
            .await
            .unwrap();
        assert_eq!(out.new_version, 4);
        assert_eq!(out.disabled, [3, 2]);
        assert!(out.failed.is_empty());
    }

    #[tokio::test]
    async fn list_failure_after_publish_still_reports_the_new_version() {
        let server = server_with_new_version_4(200).await;
        Mock::given(method("GET"))
            .and(path(format!("{BASE}/versions")))
            .respond_with(ResponseTemplate::new(503))
            .mount(&server)
            .await;
        let out = rotate(&client(&server), "p", "s", &value(), false)
            .await
            .unwrap();
        assert_eq!(out.new_version, 4);
        assert!(out.list_error.is_some());
        assert!(!out.is_complete());
    }

    #[tokio::test]
    async fn keep_previous_disables_nothing() {
        let server = server_with_new_version_4(200).await;
        Mock::given(path_regex("/versions"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        let out = rotate(&client(&server), "p", "s", &value(), true)
            .await
            .unwrap();
        assert_eq!(out.new_version, 4);
        assert!(out.disabled.is_empty());
    }

    #[tokio::test]
    async fn partial_failure_is_reported_not_fatal() {
        let server = server_with_new_version_4(200).await;
        mount_versions(&server).await;
        mount_disable(&server, 3, 200, 1).await;
        mount_disable(&server, 2, 500, 1).await;
        let out = rotate(&client(&server), "p", "s", &value(), false)
            .await
            .unwrap();
        assert_eq!(out.disabled, [3]);
        assert_eq!(out.failed.len(), 1);
        assert_eq!(out.failed[0].0, 2);
    }

    #[tokio::test]
    async fn add_failure_disables_nothing() {
        let server = server_with_new_version_4(403).await;
        Mock::given(path_regex(":disable"))
            .respond_with(ResponseTemplate::new(200))
            .expect(0)
            .mount(&server)
            .await;
        let err = rotate(&client(&server), "p", "s", &value(), false)
            .await
            .unwrap_err();
        assert_eq!(err.kind(), "auth");
    }
}
