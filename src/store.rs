//! Where secrets come from. The TUI, the commands and `rotate` talk to a
//! [`SecretStore`]; [`GcpStore`] is Secret Manager, and `demo::DemoStore`
//! is the synthetic data `gsecret demo` shows.

use crate::config::Account;
use crate::error::GsecretError;
use crate::gcp::client::GcpClient;
use crate::gcp::secrets::{self, SecretMeta, VersionMeta};
use crate::secret::SecretValue;

/// The five calls gsecret makes, for one project.
// Used through generics on a single task and never spawned, so the futures
// need no `Send` bound
#[allow(async_fn_in_trait)]
pub trait SecretStore {
    fn project(&self) -> &str;
    async fn list_secrets(&self) -> Result<Vec<SecretMeta>, GsecretError>;
    /// Newest first.
    async fn list_versions(&self, secret: &str) -> Result<Vec<VersionMeta>, GsecretError>;
    /// `version` is a number or `latest`.
    async fn access(&self, secret: &str, version: &str) -> Result<SecretValue, GsecretError>;
    async fn add_version(
        &self,
        secret: &str,
        value: &SecretValue,
    ) -> Result<VersionMeta, GsecretError>;
    async fn disable_version(&self, secret: &str, number: u64)
        -> Result<VersionMeta, GsecretError>;
}

/// Secret Manager, through the account's gcloud credentials.
#[derive(Debug)]
pub struct GcpStore {
    client: GcpClient,
    project: String,
}

impl GcpStore {
    pub fn new(client: GcpClient, project: String) -> Self {
        Self { client, project }
    }

    pub fn for_account(acct: &Account) -> Self {
        Self::new(GcpClient::for_account(acct), acct.project.clone())
    }
}

impl SecretStore for GcpStore {
    fn project(&self) -> &str {
        &self.project
    }

    async fn list_secrets(&self) -> Result<Vec<SecretMeta>, GsecretError> {
        secrets::list_secrets(&self.client, &self.project).await
    }

    async fn list_versions(&self, secret: &str) -> Result<Vec<VersionMeta>, GsecretError> {
        secrets::list_versions(&self.client, &self.project, secret).await
    }

    async fn access(&self, secret: &str, version: &str) -> Result<SecretValue, GsecretError> {
        secrets::access(&self.client, &self.project, secret, version).await
    }

    async fn add_version(
        &self,
        secret: &str,
        value: &SecretValue,
    ) -> Result<VersionMeta, GsecretError> {
        secrets::add_version(&self.client, &self.project, secret, value).await
    }

    async fn disable_version(
        &self,
        secret: &str,
        number: u64,
    ) -> Result<VersionMeta, GsecretError> {
        secrets::disable_version(&self.client, &self.project, secret, number).await
    }
}
