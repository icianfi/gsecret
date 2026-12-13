//! Editing a value in `$VISUAL` / `$EDITOR`.
//!
//! The only place a value touches the disk: a file of mode 0600 inside a
//! fresh directory of mode 0700, overwritten with zeros and removed on every
//! path out, error included.

use crate::error::GsecretError;
use crate::secret::SecretValue;
use std::fs::{DirBuilder, OpenOptions};
use std::hash::{BuildHasher, Hasher};
use std::io::Write;
use std::os::unix::fs::{DirBuilderExt, OpenOptionsExt};
use std::path::{Path, PathBuf};
use std::process::Command;
use zeroize::Zeroize;

/// `$VISUAL`, else `$EDITOR`, else `vi`.
pub fn editor_command() -> String {
    ["VISUAL", "EDITOR"]
        .iter()
        .filter_map(|k| std::env::var(k).ok())
        .find(|v| !v.trim().is_empty())
        .unwrap_or_else(|| "vi".to_string())
}

pub fn edit(original: &SecretValue) -> Result<Vec<u8>, GsecretError> {
    edit_with(&editor_command(), original)
}

/// Runs `editor` (a shell command line, so `code --wait` works) on a private
/// copy of `original` and returns what was saved.
pub fn edit_with(editor: &str, original: &SecretValue) -> Result<Vec<u8>, GsecretError> {
    let dir = PrivateDir::create()?;
    let file = dir.path.join("value");
    write_private(&file, original.expose())?;
    let mut child = Command::new("sh")
        .arg("-c")
        .arg(format!("{editor} \"$1\""))
        .arg("gsecret-editor")
        .arg(&file)
        .spawn()
        .map_err(|e| GsecretError::Io(format!("failed to start the editor `{editor}`: {e}")))?;
    // While the editor runs, a Ctrl-C, a closed terminal or a kill would end
    // gsecret before `PrivateDir` is dropped and leave the value on disk. As
    // system(3) does, the parent ignores them until the child is done; the
    // child was spawned first, so it keeps the default dispositions.
    let status = {
        let _guard = IgnoreSignals::new();
        child.wait()
    }
    .map_err(|e| GsecretError::Io(format!("failed to wait for the editor: {e}")))?;
    if !status.success() {
        return Err(GsecretError::Io(format!(
            "the editor `{editor}` exited with {status}; nothing was published"
        )));
    }
    std::fs::read(&file)
        .map_err(|e| GsecretError::Io(format!("failed to read the edited value: {e}")))
}

fn write_private(path: &Path, bytes: &[u8]) -> Result<(), GsecretError> {
    let mut f = OpenOptions::new()
        .write(true)
        .create_new(true)
        .mode(0o600)
        .open(path)
        .map_err(|e| GsecretError::Io(format!("failed to create a temporary file: {e}")))?;
    f.write_all(bytes)
        .and_then(|_| f.sync_all())
        .map_err(|e| GsecretError::Io(format!("failed to write a temporary file: {e}")))
}

const IGNORED: [libc::c_int; 4] = [libc::SIGINT, libc::SIGQUIT, libc::SIGHUP, libc::SIGTERM];

/// Ignores [`IGNORED`] while at least one guard lives. Dispositions belong to
/// the whole process, so the guards share one count: the first saves the
/// previous dispositions and only the last puts them back. Without it, a
/// guard ending while another edit is still open would restore the defaults
/// under it.
struct IgnoreSignals;

static IGNORING: std::sync::Mutex<(usize, [libc::sighandler_t; 4])> =
    std::sync::Mutex::new((0, [libc::SIG_DFL; 4]));

impl IgnoreSignals {
    fn new() -> Self {
        let mut state = IGNORING.lock().unwrap_or_else(|e| e.into_inner());
        if state.0 == 0 {
            for (slot, sig) in state.1.iter_mut().zip(IGNORED) {
                // SAFETY: SIG_IGN is a valid disposition for these signals,
                // and the previous one is kept to be put back by the last guard
                *slot = unsafe { libc::signal(sig, libc::SIG_IGN) };
            }
        }
        state.0 += 1;
        Self
    }
}

impl Drop for IgnoreSignals {
    fn drop(&mut self) {
        let mut state = IGNORING.lock().unwrap_or_else(|e| e.into_inner());
        state.0 -= 1;
        if state.0 > 0 {
            return;
        }
        for (prev, sig) in state.1.iter().zip(IGNORED) {
            if *prev != libc::SIG_ERR {
                // SAFETY: `prev` is a disposition libc::signal returned for
                // this same signal
                unsafe { libc::signal(sig, *prev) };
            }
        }
    }
}

struct PrivateDir {
    path: PathBuf,
}

impl PrivateDir {
    fn create() -> Result<Self, GsecretError> {
        let base = std::env::temp_dir();
        for _ in 0..8 {
            let mut h = std::collections::hash_map::RandomState::new().build_hasher();
            h.write_u32(std::process::id());
            let path = base.join(format!("gsecret-{:016x}", h.finish()));
            match DirBuilder::new().mode(0o700).create(&path) {
                Ok(()) => return Ok(Self { path }),
                Err(e) if e.kind() == std::io::ErrorKind::AlreadyExists => continue,
                Err(e) => {
                    return Err(GsecretError::Io(format!(
                        "failed to create a temporary directory: {e}"
                    )));
                }
            }
        }
        Err(GsecretError::Io(
            "failed to create a temporary directory".into(),
        ))
    }
}

impl Drop for PrivateDir {
    fn drop(&mut self) {
        // Editors may leave swap or backup files beside the value; scrub them all
        if let Ok(entries) = std::fs::read_dir(&self.path) {
            for entry in entries.flatten() {
                let p = entry.path();
                if let Ok(mut bytes) = std::fs::read(&p) {
                    let len = bytes.len();
                    bytes.zeroize();
                    if let Ok(mut f) = OpenOptions::new().write(true).open(&p) {
                        let _ = f.write_all(&vec![0u8; len]).and_then(|_| f.sync_all());
                    }
                }
            }
        }
        let _ = std::fs::remove_dir_all(&self.path);
    }
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    // An "editor" that records the file's mode and path, then replaces it
    fn fake_editor(dir: &std::path::Path, body: &str) -> String {
        let script = dir.join("ed.sh");
        std::fs::write(&script, format!("#!/bin/sh\n{body}\n")).unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        script.display().to_string()
    }

    #[test]
    fn temp_file_is_private_and_removed() {
        let dir = tempfile::tempdir().unwrap();
        let mark = dir.path().join("mark");
        let ed = fake_editor(
            dir.path(),
            &format!(
                // GNU stat takes -f too (file system status) and prints before
                // failing, so only the output of the stat that succeeds is kept
                "mode() {{ m=$(stat -c %a \"$1\" 2>/dev/null) || m=$(stat -f %Lp \"$1\"); echo \"$m\"; }}; \
                 echo \"$1\" > '{m}.path'; mode \"$1\" > '{m}.mode'; mode \"$(dirname \"$1\")\" > '{m}.dir'; \
                 grep -q viejo \"$1\" || exit 3; printf nuevo > \"$1\"",
                m = mark.display()
            ),
        );
        let got = edit_with(&ed, &SecretValue::new(b"viejo".to_vec())).unwrap();
        assert_eq!(got, b"nuevo");
        let read = |ext: &str| {
            std::fs::read_to_string(format!("{}.{ext}", mark.display()))
                .unwrap()
                .trim()
                .to_string()
        };
        assert_eq!(read("mode"), "600");
        assert_eq!(read("dir"), "700");
        let path = read("path");
        assert!(!std::path::Path::new(&path).exists());
        assert!(!std::path::Path::new(&path).parent().unwrap().exists());
    }

    #[test]
    fn temp_file_is_removed_when_editor_fails() {
        let dir = tempfile::tempdir().unwrap();
        let mark = dir.path().join("mark");
        let ed = fake_editor(
            dir.path(),
            &format!("echo \"$1\" > '{}'; exit 1", mark.display()),
        );
        let err = edit_with(&ed, &SecretValue::new(b"x".to_vec())).unwrap_err();
        assert_eq!(err.kind(), "io");
        let path = std::fs::read_to_string(&mark).unwrap();
        assert!(!std::path::Path::new(path.trim()).exists());
    }

    #[test]
    fn ctrl_c_while_editing_still_removes_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let mark = dir.path().join("mark");
        // $1 is this process's pid, $2 the file: record it, then Ctrl-C us
        let ed = fake_editor(
            dir.path(),
            &format!(
                "echo \"$2\" > '{}'; sleep 0.3; kill -INT \"$1\"; sleep 0.3; exit 130",
                mark.display()
            ),
        );
        let err = edit_with(
            &format!("{ed} {}", std::process::id()),
            &SecretValue::new(b"x".to_vec()),
        );
        assert!(err.is_err());
        let path = std::fs::read_to_string(&mark).unwrap();
        assert!(!std::path::Path::new(path.trim()).exists());
    }

    fn sigint_disposition() -> libc::sighandler_t {
        // SAFETY: a null new action only reads the current one into `old`
        unsafe {
            let mut old: libc::sigaction = std::mem::zeroed();
            libc::sigaction(libc::SIGINT, std::ptr::null(), &mut old);
            old.sa_sigaction
        }
    }

    #[test]
    fn overlapping_guards_keep_ignoring_until_the_last_one_ends() {
        let first = IgnoreSignals::new();
        let second = IgnoreSignals::new();
        drop(first);
        assert_eq!(
            sigint_disposition(),
            libc::SIG_IGN,
            "the second edit is still open"
        );
        drop(second);
    }

    #[test]
    fn editor_false_is_an_error() {
        assert!(edit_with("false", &SecretValue::new(b"x".to_vec())).is_err());
    }

    #[test]
    fn editor_with_arguments_is_supported() {
        let dir = tempfile::tempdir().unwrap();
        let ed = fake_editor(
            dir.path(),
            "[ \"$1\" = --wait ] || exit 4; printf ok > \"$2\"",
        );
        let got = edit_with(&format!("{ed} --wait"), &SecretValue::new(b"x".to_vec())).unwrap();
        assert_eq!(got, b"ok");
    }
}
