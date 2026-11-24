//! Copying a value to the system clipboard through the platform's own tool,
//! fed on stdin so the value never appears in an argument list.

use crate::error::GsecretError;
use crate::secret::SecretValue;
use std::io::Write;
use std::process::{Command, Stdio};

/// The clipboard commands to try, in order, for this platform and session.
pub fn candidates() -> Vec<(&'static str, &'static [&'static str])> {
    if cfg!(target_os = "macos") {
        return vec![("pbcopy", &[])];
    }
    let mut out: Vec<(&'static str, &'static [&'static str])> = Vec::new();
    if std::env::var_os("WAYLAND_DISPLAY").is_some() {
        out.push(("wl-copy", &[]));
    }
    out.push(("xclip", &["-selection", "clipboard"]));
    out.push(("xsel", &["--clipboard", "--input"]));
    out
}

pub fn copy(value: &SecretValue) -> Result<(), GsecretError> {
    let mut tried = Vec::new();
    for (prog, args) in candidates() {
        let child = Command::new(prog)
            .args(args)
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .spawn();
        let mut child = match child {
            Ok(c) => c,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {
                tried.push(prog);
                continue;
            }
            Err(e) => return Err(GsecretError::Io(format!("failed to run {prog}: {e}"))),
        };
        if let Some(mut stdin) = child.stdin.take() {
            stdin
                .write_all(value.expose())
                .map_err(|e| GsecretError::Io(format!("failed to write to {prog}: {e}")))?;
        }
        let status = child
            .wait()
            .map_err(|e| GsecretError::Io(format!("failed to wait for {prog}: {e}")))?;
        if status.success() {
            return Ok(());
        }
        return Err(GsecretError::Io(format!("{prog} exited with {status}")));
    }
    Err(GsecretError::Io(format!(
        "no clipboard tool found (tried {})",
        tried.join(", ")
    )))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn there_is_always_a_candidate() {
        assert!(!candidates().is_empty());
    }
}
