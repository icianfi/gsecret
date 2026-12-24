//! The new-version notice and `gsecret update`.
//!
//! A check asks GitHub for the latest release and keeps the answer in
//! `update-check.json` beside the config. What the TUI and the commands show
//! is read from that file only, so nothing ever waits on the network to draw
//! or to print. The request carries no token, account or secret name: only
//! the version, in the User-Agent.

pub mod install;

use anyhow::{Context, Result};
use std::io::Write;
use std::path::{Path, PathBuf};

pub const REPO: &str = "icianfi/gsecret";

/// How old the cached answer may get before the next start checks again.
/// Releases are rare, and a secrets tool should call out as little as it can.
pub const INTERVAL_SECS: u64 = 86_400;

/// Set to anything but empty or `0`, no check runs and no notice is shown.
pub const OFF_VAR: &str = "GSECRET_NO_UPDATE_CHECK";

/// What a `cargo install` copy is told to run: `update` never replaces a
/// binary cargo owns.
pub const CARGO_COMMAND: &str = "cargo install --git https://github.com/icianfi/gsecret gsecret";

/// A newer release, and the command that installs it for this copy.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Notice {
    pub latest: String,
    pub command: String,
}

fn parse(version: &str) -> Option<(u64, u64, u64)> {
    let mut parts = version.split('.');
    let mut next = || -> Option<u64> {
        let p = parts.next()?;
        if p.is_empty() || !p.bytes().all(|b| b.is_ascii_digit()) {
            return None;
        }
        p.parse().ok()
    };
    let v = (next()?, next()?, next()?);
    parts.next().is_none().then_some(v)
}

/// Strict `X.Y.Z` on both sides. A version that cannot be read is never
/// newer: offering an upgrade to it would be a guess, and `update` acts on it.
pub fn is_newer(current: &str, latest: &str) -> bool {
    match (parse(current), parse(latest)) {
        (Some(c), Some(l)) => l > c,
        _ => false,
    }
}

#[derive(Debug, Clone, serde::Serialize, serde::Deserialize)]
pub struct Cache {
    pub latest_version: String,
    pub checked_at: u64,
    /// When the last check failed, if it did; a failure keeps the version the
    /// last success learned, so a notice that is still true survives it.
    #[serde(default)]
    pub failed_at: Option<u64>,
}

/// `update-check.json` in the directory that holds `config.toml`.
pub fn cache_path() -> PathBuf {
    let config = crate::config::config_path();
    config
        .parent()
        .map(Path::to_path_buf)
        .unwrap_or_default()
        .join("update-check.json")
}

/// A missing or unreadable file is no cache: a check simply becomes due.
pub fn read_cache(path: &Path) -> Option<Cache> {
    serde_json::from_str(&std::fs::read_to_string(path).ok()?).ok()
}

/// Written to a private temporary file and renamed over the target; the
/// directory is created private if it does not exist yet.
pub fn write_cache(path: &Path, cache: &Cache) -> Result<()> {
    let dir = path
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .unwrap_or(Path::new("."));
    let mut builder = std::fs::DirBuilder::new();
    builder.recursive(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder
        .create(dir)
        .with_context(|| format!("Failed to create {}", dir.display()))?;
    let tmp = dir.join(format!(".update-check.json.{}.tmp", std::process::id()));
    let _ = std::fs::remove_file(&tmp);
    let mut opts = std::fs::OpenOptions::new();
    opts.write(true).create_new(true);
    #[cfg(unix)]
    {
        use std::os::unix::fs::OpenOptionsExt;
        opts.mode(0o600);
    }
    let result = opts
        .open(&tmp)
        .and_then(|mut f| f.write_all(serde_json::to_string(cache)?.as_bytes()))
        .and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result.with_context(|| format!("Failed to write {}", path.display()))
}

pub fn now_secs() -> u64 {
    std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0)
}

/// Due with no cache, or when the newest check (a failure counts, or an
/// offline laptop would ask on every start) is a day old. A time in the
/// future is not due: a clock stepped back would otherwise check every start.
pub fn check_due(cache: Option<&Cache>, now: u64) -> bool {
    let Some(cache) = cache else {
        return true;
    };
    let last = cache.checked_at.max(cache.failed_at.unwrap_or(0));
    last <= now && now - last >= INTERVAL_SECS
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum InstallMethod {
    /// Under `$CARGO_HOME/bin`: cargo owns the file.
    Cargo,
    /// A downloaded binary, which `update` replaces in place.
    Binary,
}

pub fn install_method(exe: &Path, cargo_home: &Path) -> InstallMethod {
    if exe.starts_with(cargo_home.join("bin")) {
        InstallMethod::Cargo
    } else {
        InstallMethod::Binary
    }
}

/// `$CARGO_HOME`, else `~/.cargo`.
pub fn cargo_home() -> PathBuf {
    match std::env::var_os("CARGO_HOME") {
        Some(h) if !h.is_empty() => PathBuf::from(h),
        _ => dirs::home_dir().unwrap_or_default().join(".cargo"),
    }
}

pub fn notice_for(current: &str, latest: &str, method: InstallMethod) -> Option<Notice> {
    if !is_newer(current, latest) {
        return None;
    }
    let command = match method {
        InstallMethod::Binary => "gsecret update",
        InstallMethod::Cargo => CARGO_COMMAND,
    };
    Some(Notice {
        latest: latest.to_string(),
        command: command.to_string(),
    })
}

/// The release's name for this machine, as `install.sh` picks it.
pub fn platform_slug() -> Option<&'static str> {
    match (std::env::consts::OS, std::env::consts::ARCH) {
        ("macos", "aarch64") => Some("macos-arm64"),
        ("macos", "x86_64") => Some("macos-intel"),
        ("linux", "x86_64") => Some("linux-amd64"),
        ("linux", "aarch64") => Some("linux-arm64"),
        _ => None,
    }
}

pub fn asset_name(slug: &str, version: &str) -> String {
    format!("gsecret-{slug}-v{version}.tar.gz")
}

pub fn disabled(env: &dyn Fn(&str) -> Option<String>) -> bool {
    env(OFF_VAR).is_some_and(|v| !v.is_empty() && v != "0")
}

/// Where the check and the downloads go.
#[derive(Debug, Clone)]
pub struct Endpoints {
    pub api: String,
    pub download: String,
    /// A debug build pointed at a test server: the download may then follow
    /// a redirect to that server's host over plain http.
    pub test_server: bool,
}

#[cfg(not(debug_assertions))]
const API_URL: &str = "https://api.github.com";
#[cfg(not(debug_assertions))]
const DOWNLOAD_URL: &str = "https://github.com";

/// The overrides exist in debug builds only, like `GSECRET_SECRETMANAGER_URL`
/// (decision 4): the release binary cannot be pointed anywhere else, and CI
/// checks that neither name is in it.
#[cfg(debug_assertions)]
pub const API_VAR: &str = "GSECRET_GITHUB_API_URL";
#[cfg(debug_assertions)]
pub const DOWNLOAD_VAR: &str = "GSECRET_GITHUB_DOWNLOAD_URL";

/// A debug build has no endpoints unless `GSECRET_GITHUB_API_URL` is set, so
/// tests and `cargo run` never call GitHub.
#[cfg(debug_assertions)]
pub fn endpoints_from(env: &dyn Fn(&str) -> Option<String>) -> Option<Endpoints> {
    let api = env(API_VAR).filter(|s| !s.is_empty())?;
    let download = env(DOWNLOAD_VAR)
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| api.clone());
    Some(Endpoints {
        api,
        download,
        test_server: true,
    })
}

#[cfg(not(debug_assertions))]
pub fn endpoints_from(_env: &dyn Fn(&str) -> Option<String>) -> Option<Endpoints> {
    Some(Endpoints {
        api: API_URL.to_string(),
        download: DOWNLOAD_URL.to_string(),
        test_server: false,
    })
}

pub fn endpoints() -> Option<Endpoints> {
    endpoints_from(&|name| std::env::var(name).ok())
}

fn env_disabled() -> bool {
    disabled(&|name| std::env::var(name).ok())
}

/// What the cache says, for this copy. A file read and nothing else.
pub fn available_notice() -> Option<Notice> {
    if env_disabled() {
        return None;
    }
    let cache = read_cache(&cache_path())?;
    let exe = std::env::current_exe().ok()?;
    let method = install_method(&exe, &cargo_home());
    notice_for(env!("CARGO_PKG_VERSION"), &cache.latest_version, method)
}

fn user_agent() -> String {
    format!("gsecret/{}", env!("CARGO_PKG_VERSION"))
}

/// The latest release's version, without the leading `v`.
pub async fn fetch_latest(ep: &Endpoints) -> Result<String> {
    let url = format!("{}/repos/{REPO}/releases/latest", ep.api);
    let response = crate::http::client_builder()
        .timeout(std::time::Duration::from_secs(15))
        .build()
        .context("Failed to build the HTTP client")?
        .get(&url)
        .header("User-Agent", user_agent())
        .header("Accept", "application/vnd.github+json")
        .send()
        .await
        .context("Failed to reach GitHub")?;
    let status = response.status().as_u16();
    if status == 404 {
        anyhow::bail!("{REPO} has no published releases yet");
    }
    if status != 200 {
        anyhow::bail!("GitHub answered {status} for the latest release");
    }
    let body: serde_json::Value = response
        .json()
        .await
        .context("GitHub sent a release that is not JSON")?;
    let tag = body["tag_name"]
        .as_str()
        .context("The latest release has no tag_name")?;
    Ok(tag.strip_prefix('v').unwrap_or(tag).to_string())
}

/// Asks GitHub now and records the answer: a success replaces the cache, a
/// failure keeps the version the last success learned and notes the time.
pub async fn check_now(ep: &Endpoints) -> Result<String> {
    let path = cache_path();
    let now = now_secs();
    match fetch_latest(ep).await {
        Ok(latest) => {
            let _ = write_cache(
                &path,
                &Cache {
                    latest_version: latest.clone(),
                    checked_at: now,
                    failed_at: None,
                },
            );
            Ok(latest)
        }
        Err(e) => {
            let cache = match read_cache(&path) {
                Some(c) => Cache {
                    failed_at: Some(now),
                    ..c
                },
                None => Cache {
                    latest_version: String::new(),
                    checked_at: 0,
                    failed_at: Some(now),
                },
            };
            let _ = write_cache(&path, &cache);
            Err(e)
        }
    }
}

/// Reserves today's check before a child is started: when one is due, notes
/// it in the cache as an attempt (keeping the version already known) and
/// says yes. Commands that start while that check runs then find it not due,
/// and a cache that cannot be written never claims, so a read-only config
/// directory costs no request at all rather than one per command.
pub fn claim_check(path: &Path, now: u64) -> bool {
    let cache = read_cache(path);
    if !check_due(cache.as_ref(), now) {
        return false;
    }
    let claimed = match cache {
        Some(c) => Cache {
            failed_at: Some(now),
            ..c
        },
        None => Cache {
            latest_version: String::new(),
            checked_at: 0,
            failed_at: Some(now),
        },
    };
    write_cache(path, &claimed).is_ok()
}

/// Starts `gsecret update --check --background` detached when a check is
/// due, and never waits for it: the answer lands in the cache for the next
/// read. Returns the child so a long-lived caller (the TUI) can reap it.
pub fn spawn_check_if_due() -> Option<std::process::Child> {
    if env_disabled() || endpoints().is_none() {
        return None;
    }
    if !claim_check(&cache_path(), now_secs()) {
        return None;
    }
    let exe = std::env::current_exe().ok()?;
    std::process::Command::new(exe)
        .args(["update", "--check", "--background"])
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null())
        .spawn()
        .ok()
}

/// The command that installs a newer version for this copy.
pub fn command_for_this_copy() -> &'static str {
    let method = std::env::current_exe()
        .map(|exe| install_method(&exe, &cargo_home()))
        .unwrap_or(InstallMethod::Binary);
    match method {
        InstallMethod::Binary => "gsecret update",
        InstallMethod::Cargo => CARGO_COMMAND,
    }
}

/// The line a command prints after its output when a newer release exists.
pub fn hint_line(current: &str, notice: &Notice) -> String {
    format!(
        "gsecret v{} is available (current v{current}). Run '{}'.",
        notice.latest, notice.command
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn claiming_a_check_makes_the_next_one_wait() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("update-check.json");
        assert!(claim_check(&path, 1_000_000));
        assert!(
            !claim_check(&path, 1_000_000),
            "a second claim the same day"
        );
        assert!(!claim_check(&path, 1_000_000 + 3_600));
    }

    #[test]
    fn claiming_keeps_the_known_version() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("update-check.json");
        let old = Cache {
            latest_version: "0.3.0".into(),
            checked_at: 1,
            failed_at: None,
        };
        write_cache(&path, &old).unwrap();
        assert!(claim_check(&path, 1_000_000));
        let c = read_cache(&path).unwrap();
        assert_eq!(c.latest_version, "0.3.0");
        assert_eq!(c.checked_at, 1);
    }

    #[test]
    fn an_unwritable_cache_never_claims() {
        use std::os::unix::fs::PermissionsExt;
        let dir = tempfile::tempdir().unwrap();
        let ro = dir.path().join("ro");
        std::fs::create_dir(&ro).unwrap();
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o500)).unwrap();
        let path = ro.join("update-check.json");
        let claimed = claim_check(&path, 1_000_000);
        std::fs::set_permissions(&ro, std::fs::Permissions::from_mode(0o700)).unwrap();
        assert!(
            !claimed,
            "a check whose answer cannot be kept would repeat on every run"
        );
    }

    #[test]
    fn the_hint_line() {
        let n = Notice {
            latest: "0.3.0".into(),
            command: "gsecret update".into(),
        };
        assert_eq!(
            hint_line("0.2.1", &n),
            "gsecret v0.3.0 is available (current v0.2.1). Run 'gsecret update'."
        );
    }

    #[test]
    fn newer_compares_numbers_not_text() {
        assert!(is_newer("0.2.1", "0.2.2"));
        assert!(is_newer("0.9.3", "0.10.0"));
        assert!(!is_newer("0.2.1", "0.2.1"));
        assert!(!is_newer("0.2.2", "0.2.1"));
    }

    #[test]
    fn an_unreadable_version_is_never_newer() {
        assert!(!is_newer("0.2.1", "1.0.0-rc1"));
        assert!(!is_newer("0.2.1", ""));
        assert!(!is_newer("0.2.1", "v0.3.0"));
        assert!(!is_newer("0.2.1", "1.0"));
        assert!(!is_newer("garbage", "0.3.0"));
    }

    fn cache(checked_at: u64, failed_at: Option<u64>) -> Cache {
        Cache {
            latest_version: "0.3.0".into(),
            checked_at,
            failed_at,
        }
    }

    const NOW: u64 = 1_800_000_000;
    const HOUR: u64 = 3600;

    #[test]
    fn a_check_is_due_without_a_cache() {
        assert!(check_due(None, NOW));
    }

    #[test]
    fn a_check_is_due_after_a_day() {
        assert!(!check_due(Some(&cache(NOW - HOUR, None)), NOW));
        assert!(check_due(Some(&cache(NOW - 25 * HOUR, None)), NOW));
    }

    #[test]
    fn a_recent_failure_counts_as_a_check() {
        assert!(!check_due(
            Some(&cache(NOW - 30 * HOUR, Some(NOW - HOUR))),
            NOW
        ));
    }

    #[test]
    fn a_cache_from_the_future_is_not_due() {
        assert!(!check_due(Some(&cache(NOW + 10 * HOUR, None)), NOW));
    }

    #[test]
    fn cache_round_trips_and_is_private() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("sub").join("update-check.json");
        write_cache(&path, &cache(NOW, Some(NOW - 1))).unwrap();
        let back = read_cache(&path).unwrap();
        assert_eq!(back.latest_version, "0.3.0");
        assert_eq!(back.checked_at, NOW);
        assert_eq!(back.failed_at, Some(NOW - 1));
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            let mode = std::fs::metadata(&path).unwrap().permissions().mode();
            assert_eq!(mode & 0o777, 0o600);
        }
    }

    #[test]
    fn a_corrupt_cache_reads_as_none() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("update-check.json");
        std::fs::write(&path, "{\"latest_version\": 3").unwrap();
        assert!(read_cache(&path).is_none());
        assert!(read_cache(&dir.path().join("missing.json")).is_none());
    }

    #[test]
    fn a_cache_without_failed_at_still_reads() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("update-check.json");
        std::fs::write(&path, r#"{"latest_version":"0.3.0","checked_at":5}"#).unwrap();
        assert_eq!(read_cache(&path).unwrap().failed_at, None);
    }

    #[test]
    fn cargo_installs_are_told_apart() {
        let home = Path::new("/h/.cargo");
        assert_eq!(
            install_method(Path::new("/h/.cargo/bin/gsecret"), home),
            InstallMethod::Cargo
        );
        assert_eq!(
            install_method(Path::new("/h/.local/bin/gsecret"), home),
            InstallMethod::Binary
        );
        assert_eq!(
            install_method(Path::new("/h/.cargo-other/bin/gsecret"), home),
            InstallMethod::Binary
        );
    }

    #[test]
    fn the_notice_names_the_command_for_the_install() {
        let n = notice_for("0.2.1", "0.3.0", InstallMethod::Binary).unwrap();
        assert_eq!(n.latest, "0.3.0");
        assert_eq!(n.command, "gsecret update");
        let n = notice_for("0.2.1", "0.3.0", InstallMethod::Cargo).unwrap();
        assert_eq!(n.command, CARGO_COMMAND);
        assert!(notice_for("0.3.0", "0.3.0", InstallMethod::Binary).is_none());
    }

    #[test]
    fn asset_names_match_the_release() {
        assert_eq!(
            asset_name("macos-arm64", "0.2.2"),
            "gsecret-macos-arm64-v0.2.2.tar.gz"
        );
    }

    #[test]
    fn this_platform_has_a_slug() {
        assert!(platform_slug().is_some());
    }

    fn env_of(pairs: &'static [(&'static str, &'static str)]) -> impl Fn(&str) -> Option<String> {
        move |name| {
            pairs
                .iter()
                .find(|(k, _)| *k == name)
                .map(|(_, v)| v.to_string())
        }
    }

    #[test]
    fn the_off_switch() {
        assert!(!disabled(&env_of(&[])));
        assert!(!disabled(&env_of(&[(OFF_VAR, "")])));
        assert!(!disabled(&env_of(&[(OFF_VAR, "0")])));
        assert!(disabled(&env_of(&[(OFF_VAR, "1")])));
        assert!(disabled(&env_of(&[(OFF_VAR, "yes")])));
    }

    #[cfg(debug_assertions)]
    #[test]
    fn a_debug_build_has_no_endpoints_unless_told() {
        assert!(endpoints_from(&env_of(&[])).is_none());
        let ep = endpoints_from(&env_of(&[(API_VAR, "http://127.0.0.1:9")])).unwrap();
        assert_eq!(ep.api, "http://127.0.0.1:9");
        assert_eq!(ep.download, "http://127.0.0.1:9");
        assert!(ep.test_server);
        let ep = endpoints_from(&env_of(&[
            (API_VAR, "http://a"),
            (DOWNLOAD_VAR, "http://b"),
        ]))
        .unwrap();
        assert_eq!(ep.download, "http://b");
    }
}
