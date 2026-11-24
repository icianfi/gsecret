//! Accounts: a name for a (gcloud configuration, project) pair, kept in
//! `config.toml`. No token or value is ever written here.

use crate::error::GsecretError;
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use std::io::Write;
use std::path::{Path, PathBuf};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct Account {
    pub name: String,
    pub gcloud_configuration: String,
    pub project: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct Config {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_account: Option<String>,
    #[serde(default, rename = "account")]
    pub accounts: Vec<Account>,
}

impl Config {
    /// A missing file is an empty config.
    pub fn load_from(path: &Path) -> Result<Config> {
        let text = match std::fs::read_to_string(path) {
            Ok(t) => t,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(Config::default()),
            Err(e) => return Err(e).with_context(|| format!("Failed to read {}", path.display())),
        };
        toml::from_str(&text).with_context(|| format!("Failed to parse {}", path.display()))
    }

    /// Written to a sibling temporary file with mode 0600 and renamed over
    /// the target, so a crash never leaves half a config.
    pub fn save_to(&self, path: &Path) -> Result<()> {
        let dir = path
            .parent()
            .filter(|p| !p.as_os_str().is_empty())
            .unwrap_or(Path::new("."));
        std::fs::create_dir_all(dir)
            .with_context(|| format!("Failed to create {}", dir.display()))?;
        let text = toml::to_string_pretty(self).context("Failed to serialize config")?;
        let mut tmp = tempfile_in(dir)?;
        tmp.1
            .write_all(text.as_bytes())
            .and_then(|_| tmp.1.sync_all())
            .with_context(|| format!("Failed to write {}", tmp.0.display()))?;
        drop(tmp.1);
        std::fs::rename(&tmp.0, path).with_context(|| {
            let _ = std::fs::remove_file(&tmp.0);
            format!("Failed to replace {}", path.display())
        })
    }

    /// The account a command runs as: the flag, else the default, else the
    /// only account there is.
    pub fn resolve(&self, flag: Option<&str>) -> Result<&Account, GsecretError> {
        let known = || {
            if self.accounts.is_empty() {
                "no accounts configured; run `gsecret account add`".to_string()
            } else {
                let names: Vec<&str> = self.accounts.iter().map(|a| a.name.as_str()).collect();
                format!("known accounts: {}", names.join(", "))
            }
        };
        let wanted = match flag.or(self.default_account.as_deref()) {
            Some(name) => name,
            None => {
                return match self.accounts.as_slice() {
                    [only] => Ok(only),
                    _ => Err(GsecretError::Usage(format!(
                        "no account selected; pass --account ({})",
                        known()
                    ))),
                };
            }
        };
        self.accounts
            .iter()
            .find(|a| a.name == wanted)
            .ok_or_else(|| GsecretError::Usage(format!("unknown account `{wanted}` ({})", known())))
    }
}

fn tempfile_in(dir: &Path) -> Result<(PathBuf, std::fs::File)> {
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let path = dir.join(format!(".config.toml.{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&path);
    let file = opts
        .open(&path)
        .with_context(|| format!("Failed to create {}", path.display()))?;
    Ok((path, file))
}

/// `$GSECRET_CONFIG_DIR/config.toml`, else `<config dir>/gsecret/config.toml`.
pub fn config_path() -> PathBuf {
    let dir = match std::env::var_os("GSECRET_CONFIG_DIR") {
        Some(d) if !d.is_empty() => PathBuf::from(d),
        _ => dirs::config_dir()
            .unwrap_or_else(|| PathBuf::from("."))
            .join("gsecret"),
    };
    dir.join("config.toml")
}

#[cfg(test)]
mod tests {
    use super::*;

    fn acct(name: &str) -> Account {
        Account {
            name: name.into(),
            gcloud_configuration: format!("{name}-cfg"),
            project: format!("{name}-proj"),
        }
    }

    #[test]
    fn save_then_load_round_trips() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("config.toml");
        let cfg = Config {
            default_account: Some("dev".into()),
            accounts: vec![acct("dev"), acct("prod")],
        };
        cfg.save_to(&path).unwrap();
        assert_eq!(Config::load_from(&path).unwrap(), cfg);
    }

    #[cfg(unix)]
    #[test]
    fn saved_file_is_private() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("config.toml");
        Config::default().save_to(&path).unwrap();
        let mode = std::fs::metadata(&path).unwrap().permissions().mode();
        assert_eq!(mode & 0o777, 0o600);
    }

    #[test]
    fn missing_file_is_an_empty_config() {
        let dir = tempfile::tempdir().unwrap();
        let cfg = Config::load_from(&dir.path().join("nope.toml")).unwrap();
        assert!(cfg.accounts.is_empty());
    }

    #[test]
    fn unknown_account_is_usage_naming_the_known_ones() {
        let cfg = Config {
            default_account: None,
            accounts: vec![acct("dev"), acct("prod")],
        };
        let err = cfg.resolve(Some("x")).unwrap_err();
        assert_eq!(err.kind(), "usage");
        assert!(err.message().contains("dev") && err.message().contains("prod"));
    }

    #[test]
    fn single_account_is_used_without_a_default() {
        let cfg = Config {
            default_account: None,
            accounts: vec![acct("dev")],
        };
        assert_eq!(cfg.resolve(None).unwrap().name, "dev");
    }

    #[test]
    fn two_accounts_without_default_is_usage() {
        let cfg = Config {
            default_account: None,
            accounts: vec![acct("dev"), acct("prod")],
        };
        assert_eq!(cfg.resolve(None).unwrap_err().kind(), "usage");
    }

    #[test]
    fn default_account_is_used_when_no_flag() {
        let cfg = Config {
            default_account: Some("prod".into()),
            accounts: vec![acct("dev"), acct("prod")],
        };
        assert_eq!(cfg.resolve(None).unwrap().name, "prod");
    }
}
