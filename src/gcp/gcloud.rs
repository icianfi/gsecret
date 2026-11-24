//! Access tokens come from `gcloud auth print-access-token`, never from disk.

use crate::config::Account;
use crate::error::GsecretError;
use std::process::Stdio;
use std::time::Duration;
use tokio::process::Command;

const GCLOUD_TIMEOUT: Duration = Duration::from_secs(60);

pub fn token_argv(acct: &Account) -> Vec<String> {
    vec![
        "auth".into(),
        "print-access-token".into(),
        "--configuration".into(),
        acct.gcloud_configuration.clone(),
    ]
}

pub fn login_hint(acct: &Account) -> String {
    format!(
        "run `gcloud auth login --configuration {}`",
        acct.gcloud_configuration
    )
}

pub async fn access_token(acct: &Account) -> Result<String, GsecretError> {
    let mut cmd = Command::new("gcloud");
    cmd.args(token_argv(acct))
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    let out = match tokio::time::timeout(GCLOUD_TIMEOUT, cmd.output()).await {
        Err(_) => {
            return Err(GsecretError::Auth(format!(
                "gcloud auth print-access-token timed out; {}",
                login_hint(acct)
            )));
        }
        Ok(Err(e)) if e.kind() == std::io::ErrorKind::NotFound => {
            return Err(GsecretError::Io(
                "gcloud was not found on PATH; install the Google Cloud SDK".into(),
            ));
        }
        Ok(Err(e)) => return Err(GsecretError::Io(format!("failed to run gcloud: {e}"))),
        Ok(Ok(out)) => out,
    };
    let token = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || token.is_empty() {
        let stderr = String::from_utf8_lossy(&out.stderr);
        let detail = stderr.trim();
        return Err(GsecretError::Auth(format!(
            "gcloud could not issue a token for configuration `{}`{}; {}",
            acct.gcloud_configuration,
            if detail.is_empty() {
                String::new()
            } else {
                format!(" ({detail})")
            },
            login_hint(acct)
        )));
    }
    Ok(token)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn token_argv_names_the_configuration() {
        let acct = Account {
            name: "a".into(),
            gcloud_configuration: "dev".into(),
            project: "p".into(),
        };
        let argv = token_argv(&acct);
        let i = argv.iter().position(|a| a == "--configuration").unwrap();
        assert_eq!(argv[i + 1], "dev");
        assert_eq!(argv[..2], ["auth", "print-access-token"]);
    }
}
