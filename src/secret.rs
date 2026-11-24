//! The one container a secret's bytes ever live in.
//!
//! No `Display`, `Serialize` or `Clone`: the only way to the bytes is
//! [`SecretValue::expose`], so every place a value leaves the process is a
//! call site that can be found with grep. `Debug` prints the length only, and
//! the buffer is zeroed when it is dropped.

use std::fmt;
use zeroize::Zeroize;

#[derive(PartialEq, Eq)]
pub struct SecretValue(Vec<u8>);

impl SecretValue {
    pub fn new(bytes: Vec<u8>) -> Self {
        Self(bytes)
    }

    pub fn expose(&self) -> &[u8] {
        &self.0
    }

    /// The value as text, or `None` when it is not UTF-8.
    pub fn as_text(&self) -> Option<&str> {
        std::str::from_utf8(&self.0).ok()
    }

    pub fn len(&self) -> usize {
        self.0.len()
    }

    pub fn is_empty(&self) -> bool {
        self.0.is_empty()
    }
}

impl fmt::Debug for SecretValue {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "SecretValue(<redacted, {} bytes>)", self.0.len())
    }
}

impl Drop for SecretValue {
    fn drop(&mut self) {
        self.0.zeroize();
    }
}

/// What an editor saved, made faithful to the original: editors append a
/// newline on save, so when the original did not end in one, one trailing
/// `\n` is dropped from the edit.
pub fn normalize_edited(original: &SecretValue, mut edited: Vec<u8>) -> SecretValue {
    if !original.expose().ends_with(b"\n") && edited.ends_with(b"\n") {
        edited.pop();
    }
    SecretValue::new(edited)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn debug_never_shows_the_value() {
        assert_eq!(
            format!("{:?}", SecretValue::new(b"hunter2".to_vec())),
            "SecretValue(<redacted, 7 bytes>)"
        );
    }
    #[test]
    fn editor_newline_is_dropped_when_original_had_none() {
        let o = SecretValue::new(b"abc".to_vec());
        assert_eq!(normalize_edited(&o, b"xyz\n".to_vec()).expose(), b"xyz");
    }
    #[test]
    fn editor_newline_is_kept_when_original_had_one() {
        let o = SecretValue::new(b"abc\n".to_vec());
        assert_eq!(normalize_edited(&o, b"xyz\n".to_vec()).expose(), b"xyz\n");
    }
    #[test]
    fn only_one_trailing_newline_is_dropped() {
        let o = SecretValue::new(b"abc".to_vec());
        assert_eq!(normalize_edited(&o, b"xyz\n\n".to_vec()).expose(), b"xyz\n");
    }
    #[test]
    fn binary_has_no_text_view() {
        assert!(SecretValue::new(vec![0xff, 0xfe]).as_text().is_none());
    }
}
