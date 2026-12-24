//! `gsecret update`: downloads the latest release, checks it the way
//! `install.sh` does, and puts it in place of the running binary.
//!
//! Every check happens before the rename, in a private directory beside the
//! binary, so a failure at any step leaves the installed file as it was.

use super::{asset_name, install_method, Endpoints, InstallMethod, CARGO_COMMAND, REPO};
use anyhow::{bail, Context, Result};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};

/// Hosts a release download may redirect to. GitHub answers an asset URL with
/// a 302 to its asset storage.
const DOWNLOAD_HOSTS: &[&str] = &["github.com", "release-assets.githubusercontent.com"];
const MAX_REDIRECTS: usize = 3;

/// Whether the build attestation was checked, or skipped for want of `gh`.
pub enum Attestation {
    Verified,
    Skipped,
}

/// The command that checks an archive's attestation by hand.
pub fn attestation_command(asset: &str) -> String {
    format!("gh attestation verify {asset} --repo {REPO}")
}

/// Removes the staging directory however `install` ends.
struct Staging(PathBuf);

impl Drop for Staging {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

fn canonical(p: &Path) -> PathBuf {
    p.canonicalize().unwrap_or_else(|_| p.to_path_buf())
}

/// Installs `latest` over the running binary. Returns whether the build
/// attestation was verified.
pub async fn install(ep: &Endpoints, latest: &str) -> Result<Attestation> {
    let exe = canonical(&std::env::current_exe().context("Cannot find the running binary")?);
    if install_method(&exe, &canonical(&super::cargo_home())) == InstallMethod::Cargo {
        bail!(
            "this copy was installed by cargo, which owns {}; update it with:\n  {CARGO_COMMAND}",
            exe.display()
        );
    }
    let slug = super::platform_slug().with_context(|| {
        format!(
            "no release is built for {}/{}",
            std::env::consts::OS,
            std::env::consts::ARCH
        )
    })?;
    let dir = exe.parent().context("The binary has no parent directory")?;
    let staging = stage_in(dir)?;
    let asset = asset_name(slug, latest);

    let client = download_client(ep)?;
    let base = format!("{}/{REPO}/releases/download/v{latest}", ep.download);
    let archive = download(&client, &format!("{base}/{asset}")).await?;
    let sums = download(&client, &format!("{base}/{asset}.sha256")).await?;
    check_sha256(&archive, &sums)?;

    let archive_path = staging.0.join(&asset);
    std::fs::write(&archive_path, &archive)
        .with_context(|| format!("Failed to write {}", archive_path.display()))?;
    let attestation = check_attestation(&archive_path)?;

    let new = extract(&archive_path, &staging.0)?;
    check_version(&new, latest)?;
    set_executable(&new)?;
    std::fs::rename(&new, &exe).with_context(|| format!("Failed to replace {}", exe.display()))?;
    Ok(attestation)
}

/// A private directory beside the binary, so the final rename stays on one
/// filesystem and is atomic.
fn stage_in(dir: &Path) -> Result<Staging> {
    let path = dir.join(format!(".gsecret-update-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&path);
    let mut builder = std::fs::DirBuilder::new();
    #[cfg(unix)]
    {
        use std::os::unix::fs::DirBuilderExt;
        builder.mode(0o700);
    }
    builder.create(&path).with_context(|| {
        format!(
            "cannot write to {}; reinstall with `sh install.sh --dir <a directory you own>`, \
             or run `gsecret update` with sudo",
            dir.display()
        )
    })?;
    Ok(Staging(path))
}

/// Follows a redirect only on https to GitHub's download hosts, at most three
/// times. A debug build pointed at a test server may also follow one to that
/// server.
fn download_client(ep: &Endpoints) -> Result<reqwest::Client> {
    let test_host = ep
        .test_server
        .then(|| reqwest::Url::parse(&ep.download).ok())
        .flatten()
        .and_then(|u| u.host_str().map(str::to_string));
    let policy = reqwest::redirect::Policy::custom(move |attempt| {
        if attempt.previous().len() >= MAX_REDIRECTS {
            return attempt.error("too many redirects");
        }
        let url = attempt.url();
        let host = url.host_str().unwrap_or_default();
        let github = url.scheme() == "https" && DOWNLOAD_HOSTS.contains(&host);
        let test = test_host.as_deref() == Some(host);
        if github || test {
            attempt.follow()
        } else {
            let to = url.to_string();
            attempt.error(format!("refused a redirect to {to}"))
        }
    });
    crate::http::client_builder()
        .redirect(policy)
        .timeout(std::time::Duration::from_secs(300))
        .build()
        .context("Failed to build the HTTP client")
}

async fn download(client: &reqwest::Client, url: &str) -> Result<Vec<u8>> {
    let response = client
        .get(url)
        .header(
            "User-Agent",
            format!("gsecret/{}", env!("CARGO_PKG_VERSION")),
        )
        .send()
        .await
        .with_context(|| format!("Failed to download {url}"))?;
    let status = response.status().as_u16();
    if status != 200 {
        bail!("Downloading {url} answered {status}");
    }
    Ok(response
        .bytes()
        .await
        .with_context(|| format!("Failed to download {url}"))?
        .to_vec())
}

fn hex(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

/// The archive's sha256 against the first field of its `.sha256` file, as
/// `shasum` and `sha256sum` write it.
fn check_sha256(archive: &[u8], sums: &[u8]) -> Result<()> {
    let expected = std::str::from_utf8(sums)
        .ok()
        .and_then(|s| s.split_whitespace().next())
        .context("The .sha256 file has no checksum")?
        .to_ascii_lowercase();
    let actual = hex(aws_lc_rs::digest::digest(&aws_lc_rs::digest::SHA256, archive).as_ref());
    if actual != expected {
        bail!("the archive's sha256 does not match its .sha256; nothing was installed");
    }
    Ok(())
}

/// With an authenticated `gh`, the build attestation must verify; without
/// one it is skipped, as `install.sh` does, and the caller says so.
fn check_attestation(archive: &Path) -> Result<Attestation> {
    let gh_ready = Command::new("gh")
        .args(["auth", "status"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .is_ok_and(|s| s.success());
    if !gh_ready {
        return Ok(Attestation::Skipped);
    }
    let verified = Command::new("gh")
        .args(["attestation", "verify"])
        .arg(archive)
        .args(["--repo", REPO])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .status()
        .context("Failed to run gh")?;
    if !verified.success() {
        bail!("the build attestation does not verify; nothing was installed");
    }
    Ok(Attestation::Verified)
}

/// The archive must hold exactly one regular file, `gsecret`.
fn extract(archive: &Path, into: &Path) -> Result<PathBuf> {
    let list = Command::new("tar")
        .arg("-tzf")
        .arg(archive)
        .stdin(Stdio::null())
        .output()
        .context("Failed to run tar")?;
    if !list.status.success() {
        bail!("the archive cannot be read");
    }
    let names = String::from_utf8_lossy(&list.stdout);
    let names: Vec<&str> = names.lines().collect();
    if names != ["gsecret"] {
        bail!("the archive holds {names:?}, not just gsecret; nothing was installed");
    }
    let status = Command::new("tar")
        .arg("-xzf")
        .arg(archive)
        .arg("-C")
        .arg(into)
        .arg("gsecret")
        .stdin(Stdio::null())
        .status()
        .context("Failed to run tar")?;
    if !status.success() {
        bail!("the archive cannot be extracted");
    }
    let new = into.join("gsecret");
    let meta = std::fs::symlink_metadata(&new).context("tar extracted no gsecret")?;
    if !meta.file_type().is_file() {
        bail!("the archive's gsecret is not a regular file; nothing was installed");
    }
    Ok(new)
}

fn set_executable(path: &Path) -> Result<()> {
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        std::fs::set_permissions(path, std::fs::Permissions::from_mode(0o755))
            .with_context(|| format!("Failed to make {} executable", path.display()))?;
    }
    Ok(())
}

/// The new binary must say it is the version the release names.
fn check_version(new: &Path, latest: &str) -> Result<()> {
    set_executable(new)?;
    let out = Command::new(new)
        .arg("--version")
        .stdin(Stdio::null())
        .output()
        .context("Failed to run the downloaded gsecret")?;
    let said = String::from_utf8_lossy(&out.stdout).trim().to_string();
    if !out.status.success() || said != format!("gsecret {latest}") {
        bail!("the downloaded binary says `{said}`, not `gsecret {latest}`; nothing was installed");
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn sha256_matches_the_first_field() {
        // sha256 of "abc"
        let sum = b"ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad  x.tar.gz\n";
        assert!(check_sha256(b"abc", sum).is_ok());
        assert!(check_sha256(b"abd", sum).is_err());
        assert!(check_sha256(b"abc", b"").is_err());
    }
}
