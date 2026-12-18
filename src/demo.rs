//! Synthetic secrets for `gsecret demo`: an in-memory [`SecretStore`] that
//! behaves like Secret Manager for one made-up project. Nothing here reads a
//! config file, runs gcloud or opens a connection.

use crate::error::GsecretError;
use crate::gcp::secrets::{self, SecretMeta, VersionMeta, VersionState};
use crate::secret::SecretValue;
use crate::store::SecretStore;
use std::collections::BTreeMap;
use std::sync::Mutex;

pub const DEMO_PROJECT: &str = "acme-demo";
pub const DEMO_ACCOUNT: &str = "demo";
/// The creation time of every version the demo publishes, so a recording
/// reads the same whenever it is made.
pub const DEMO_NOW: &str = "2026-12-18T10:00:00Z";

struct DemoVersion {
    number: u64,
    state: VersionState,
    create_time: String,
    value: Vec<u8>,
}

struct DemoSecret {
    meta: SecretMeta,
    versions: Vec<DemoVersion>,
}

/// The made-up project. Writes change this copy only, and each process
/// starts again from the same fixture.
pub struct DemoStore {
    secrets: Mutex<Vec<DemoSecret>>,
}

// Ids only: the values never reach Debug output
impl std::fmt::Debug for DemoStore {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let secrets = self.lock();
        f.debug_struct("DemoStore")
            .field("project", &DEMO_PROJECT)
            .field(
                "secrets",
                &secrets
                    .iter()
                    .map(|s| s.meta.id.as_str())
                    .collect::<Vec<_>>(),
            )
            .finish()
    }
}

impl Default for DemoStore {
    fn default() -> Self {
        Self::new()
    }
}

impl DemoStore {
    pub fn new() -> Self {
        Self {
            secrets: Mutex::new(fixture()),
        }
    }

    fn lock(&self) -> std::sync::MutexGuard<'_, Vec<DemoSecret>> {
        // A panic while holding the lock leaves plain data behind; keep going
        self.secrets.lock().unwrap_or_else(|p| p.into_inner())
    }
}

fn not_found(secret: &str) -> GsecretError {
    GsecretError::NotFound(format!("Secret [{secret}] not found"))
}

fn meta(v: &DemoVersion) -> VersionMeta {
    VersionMeta {
        number: v.number,
        state: v.state,
        create_time: v.create_time.clone(),
    }
}

fn find<'a>(secrets: &'a mut [DemoSecret], id: &str) -> Result<&'a mut DemoSecret, GsecretError> {
    secrets::check_id(id)?;
    secrets
        .iter_mut()
        .find(|s| s.meta.id == id)
        .ok_or_else(|| not_found(id))
}

impl SecretStore for DemoStore {
    fn project(&self) -> &str {
        DEMO_PROJECT
    }

    async fn list_secrets(&self) -> Result<Vec<SecretMeta>, GsecretError> {
        let mut out: Vec<SecretMeta> = self.lock().iter().map(|s| s.meta.clone()).collect();
        out.sort_by(|a, b| a.id.cmp(&b.id));
        Ok(out)
    }

    async fn list_versions(&self, secret: &str) -> Result<Vec<VersionMeta>, GsecretError> {
        let mut guard = self.lock();
        let s = find(&mut guard, secret)?;
        let mut out: Vec<VersionMeta> = s.versions.iter().map(meta).collect();
        out.sort_by_key(|v| std::cmp::Reverse(v.number));
        Ok(out)
    }

    async fn access(&self, secret: &str, version: &str) -> Result<SecretValue, GsecretError> {
        secrets::check_version(version)?;
        let mut guard = self.lock();
        let s = find(&mut guard, secret)?;
        let v = if version == "latest" {
            s.versions.iter().max_by_key(|v| v.number)
        } else {
            let n: u64 = version.parse().map_err(|_| {
                GsecretError::Usage(format!(
                    "invalid version `{version}`: use a number or `latest`"
                ))
            })?;
            s.versions.iter().find(|v| v.number == n)
        };
        let v = v.ok_or_else(|| {
            GsecretError::NotFound(format!("Secret version [{secret}/{version}] not found"))
        })?;
        if v.state != VersionState::Enabled {
            return Err(GsecretError::Gcp(format!(
                "Secret version [{secret}/{}] is in {} state",
                v.number,
                v.state.as_str()
            )));
        }
        Ok(SecretValue::new(v.value.clone()))
    }

    async fn add_version(
        &self,
        secret: &str,
        value: &SecretValue,
    ) -> Result<VersionMeta, GsecretError> {
        let mut guard = self.lock();
        let s = find(&mut guard, secret)?;
        let number = s.versions.iter().map(|v| v.number).max().unwrap_or(0) + 1;
        let v = DemoVersion {
            number,
            state: VersionState::Enabled,
            create_time: DEMO_NOW.into(),
            value: value.expose().to_vec(),
        };
        let out = meta(&v);
        s.versions.push(v);
        Ok(out)
    }

    async fn disable_version(
        &self,
        secret: &str,
        number: u64,
    ) -> Result<VersionMeta, GsecretError> {
        let mut guard = self.lock();
        let s = find(&mut guard, secret)?;
        let v = s
            .versions
            .iter_mut()
            .find(|v| v.number == number)
            .ok_or_else(|| {
                GsecretError::NotFound(format!("Secret version [{secret}/{number}] not found"))
            })?;
        match v.state {
            VersionState::Enabled | VersionState::Disabled => v.state = VersionState::Disabled,
            other => {
                return Err(GsecretError::Gcp(format!(
                    "Secret version [{secret}/{number}] is in {} state",
                    other.as_str()
                )));
            }
        }
        Ok(meta(v))
    }
}

// The fixture. Every text value says EXAMPLE or demo, so no one mistakes a
// frame of a recording for a real credential.

const APP_ENV: &str = "\
# acme-demo web app: production settings (demo data)
APP_NAME=acme-shop
APP_ENV=production
APP_URL=https://shop.acme-demo.example
LOG_LEVEL=info
PORT=8080

# Database
DB_HOST=10.20.0.5
DB_PORT=5432
DB_NAME=shop
DB_USER=shop_app
DB_PASSWORD=EXAMPLE-not-a-real-password
DB_POOL_SIZE=20

# Cache
REDIS_URL=redis://10.20.0.9:6379/0
CACHE_TTL_SECONDS=300

# Payments
STRIPE_PUBLIC_KEY=pk_demo_EXAMPLE51Hx
STRIPE_SECRET_KEY=sk_demo_EXAMPLE51Hx
PAYMENTS_TIMEOUT_MS=4000

# Mail
SMTP_HOST=smtp.acme-demo.example
SMTP_PORT=587
SMTP_USER=noreply@acme-demo.example

# Feature flags
FEATURE_NEW_CHECKOUT=false
FEATURE_GIFT_CARDS=true
";

const SERVICE_ACCOUNT: &str = r#"{
  "type": "service_account",
  "project_id": "acme-demo",
  "private_key_id": "0000EXAMPLE0000",
  "private_key": "-----BEGIN EXAMPLE KEY-----\nTm90IGEgcmVhbCBrZXkuIERlbW8gZGF0YS4=\n-----END EXAMPLE KEY-----\n",
  "client_email": "shop-app@acme-demo.iam.gserviceaccount.com",
  "client_id": "100000000000000000000",
  "token_uri": "https://oauth2.googleapis.com/token"
}
"#;

fn version(number: u64, state: VersionState, create_time: &str, value: &[u8]) -> DemoVersion {
    DemoVersion {
        number,
        state,
        create_time: create_time.into(),
        value: value.to_vec(),
    }
}

fn secret(
    id: &str,
    created: &str,
    labels: &[(&str, &str)],
    versions: Vec<DemoVersion>,
) -> DemoSecret {
    DemoSecret {
        meta: SecretMeta {
            id: id.into(),
            create_time: created.into(),
            labels: labels
                .iter()
                .map(|(k, v)| ((*k).to_string(), (*v).to_string()))
                .collect::<BTreeMap<_, _>>(),
        },
        versions,
    }
}

fn fixture() -> Vec<DemoSecret> {
    use VersionState::{Destroyed, Disabled, Enabled};
    vec![
        secret(
            "api-key",
            "2026-03-02T09:12:44Z",
            &[("team", "platform")],
            vec![
                version(1, Destroyed, "2026-03-02T09:12:44Z", b""),
                version(
                    2,
                    Disabled,
                    "2026-06-15T14:03:10Z",
                    b"ak_demo_EXAMPLE_7f3c9a\n",
                ),
                version(
                    3,
                    Enabled,
                    "2026-11-04T08:41:27Z",
                    b"ak_demo_EXAMPLE_b81e4d\n",
                ),
            ],
        ),
        secret(
            "app-env",
            "2026-01-20T11:30:00Z",
            &[("env", "prod")],
            vec![
                version(
                    1,
                    Disabled,
                    "2026-01-20T11:30:00Z",
                    APP_ENV
                        .replace("LOG_LEVEL=info", "LOG_LEVEL=debug")
                        .as_bytes(),
                ),
                version(2, Enabled, "2026-10-08T16:22:51Z", APP_ENV.as_bytes()),
            ],
        ),
        secret(
            "db-password",
            "2026-01-20T11:31:12Z",
            &[("env", "prod")],
            vec![version(
                1,
                Enabled,
                "2026-01-20T11:31:12Z",
                b"demo-db-EXAMPLE-pass\n",
            )],
        ),
        secret(
            "service-account-json",
            "2026-02-11T10:05:39Z",
            &[],
            vec![version(
                1,
                Enabled,
                "2026-02-11T10:05:39Z",
                SERVICE_ACCOUNT.as_bytes(),
            )],
        ),
        secret(
            "smtp-password",
            "2026-04-27T13:48:02Z",
            &[],
            vec![version(
                1,
                Enabled,
                "2026-04-27T13:48:02Z",
                b"demo-smtp-EXAMPLE\n",
            )],
        ),
        secret(
            "stripe-webhook-secret",
            "2026-05-09T07:55:18Z",
            &[("team", "payments")],
            vec![
                // Mid-rotation: the old webhook secret is still live
                version(
                    1,
                    Enabled,
                    "2026-05-09T07:55:18Z",
                    b"whsec_demo_EXAMPLE_old\n",
                ),
                version(
                    2,
                    Enabled,
                    "2026-09-30T18:10:06Z",
                    b"whsec_demo_EXAMPLE_4Qf2\n",
                ),
            ],
        ),
        secret(
            "tls-keystore",
            "2026-07-01T12:00:00Z",
            &[],
            vec![version(
                1,
                Enabled,
                "2026-07-01T12:00:00Z",
                &[
                    0xFE, 0xED, 0xFE, 0xED, 0x00, 0x00, 0x00, 0x02, 0xFF, 0x80, 0x44, 0x45, 0x4D,
                    0x4F,
                ],
            )],
        ),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::commands;
    use crate::error::GsecretError;
    use crate::gcp::secrets::VersionState;
    use crate::secret::SecretValue;
    use crate::store::SecretStore;

    fn numbers_and_states(v: &[crate::gcp::secrets::VersionMeta]) -> Vec<(u64, VersionState)> {
        v.iter().map(|v| (v.number, v.state)).collect()
    }

    #[tokio::test]
    async fn lists_the_fixture_sorted() {
        let ids: Vec<String> = DemoStore::new()
            .list_secrets()
            .await
            .unwrap()
            .into_iter()
            .map(|s| s.id)
            .collect();
        assert_eq!(
            ids,
            [
                "api-key",
                "app-env",
                "db-password",
                "service-account-json",
                "smtp-password",
                "stripe-webhook-secret",
                "tls-keystore"
            ]
        );
    }

    #[tokio::test]
    async fn versions_are_newest_first() {
        let v = DemoStore::new().list_versions("api-key").await.unwrap();
        assert_eq!(
            numbers_and_states(&v),
            [
                (3, VersionState::Enabled),
                (2, VersionState::Disabled),
                (1, VersionState::Destroyed)
            ]
        );
    }

    #[tokio::test]
    async fn latest_reads_the_enabled_value() {
        let v = DemoStore::new()
            .access("db-password", "latest")
            .await
            .unwrap();
        assert!(v.as_text().unwrap().contains("demo"));
    }

    #[tokio::test]
    async fn a_disabled_version_cannot_be_read() {
        let store = DemoStore::new();
        let e = store.access("api-key", "2").await.unwrap_err();
        assert!(matches!(e, GsecretError::Gcp(_)), "{e:?}");
        assert!(e.message().contains("DISABLED"));
    }

    #[tokio::test]
    async fn unknown_secret_is_not_found() {
        let e = DemoStore::new().list_versions("nope").await.unwrap_err();
        assert!(matches!(e, GsecretError::NotFound(_)), "{e:?}");
    }

    #[tokio::test]
    async fn an_invalid_version_is_a_usage_error() {
        let e = DemoStore::new()
            .access("api-key", "newest")
            .await
            .unwrap_err();
        assert!(matches!(e, GsecretError::Usage(_)), "{e:?}");
    }

    #[tokio::test]
    async fn rotate_publishes_and_disables_the_rest() {
        let store = DemoStore::new();
        let value = SecretValue::new(b"new-EXAMPLE".to_vec());
        let out = commands::rotate(&store, "api-key", &value, false)
            .await
            .unwrap();
        assert_eq!(out.new_version, 4);
        assert_eq!(out.disabled, [3]);
        assert!(out.failed.is_empty());
        assert!(out.list_error.is_none());
        let v = store.list_versions("api-key").await.unwrap();
        assert_eq!(v[0].create_time, DEMO_NOW);
        assert_eq!(
            numbers_and_states(&v)[..2],
            [(4, VersionState::Enabled), (3, VersionState::Disabled)]
        );
        let latest = store.access("api-key", "latest").await.unwrap();
        assert_eq!(latest.expose(), b"new-EXAMPLE");
    }

    #[tokio::test]
    async fn a_destroyed_version_cannot_be_disabled() {
        let e = DemoStore::new()
            .disable_version("api-key", 1)
            .await
            .unwrap_err();
        assert!(matches!(e, GsecretError::Gcp(_)), "{e:?}");
    }

    #[tokio::test]
    async fn the_binary_secret_is_not_text() {
        let v = DemoStore::new()
            .access("tls-keystore", "latest")
            .await
            .unwrap();
        assert!(v.as_text().is_none());
        assert_eq!(&v.expose()[..4], [0xFE, 0xED, 0xFE, 0xED]);
    }

    #[tokio::test]
    async fn every_text_value_is_marked_as_fake() {
        let store = DemoStore::new();
        for s in store.list_secrets().await.unwrap() {
            let v = store.access(&s.id, "latest").await.unwrap();
            if let Some(t) = v.as_text() {
                assert!(t.contains("EXAMPLE") || t.contains("demo"), "{}", s.id);
            }
        }
    }

    #[tokio::test]
    async fn debug_shows_no_values() {
        let store = DemoStore::new();
        let shown = format!("{store:?}");
        assert!(shown.contains("api-key"));
        let v = store.access("db-password", "latest").await.unwrap();
        assert!(!shown.contains(v.as_text().unwrap().trim()));
    }

    #[test]
    fn the_project_is_the_demo_one() {
        assert_eq!(DemoStore::new().project(), DEMO_PROJECT);
        assert_eq!(DEMO_PROJECT, "acme-demo");
        assert_eq!(DEMO_ACCOUNT, "demo");
    }
}
