//! The error every core returns. `kind()` is the stable machine-readable name
//! that `--json` prints. No variant ever carries a secret value.

use std::fmt;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GsecretError {
    Usage(String),
    Auth(String),
    NotFound(String),
    Gcp(String),
    Io(String),
}

impl GsecretError {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::Usage(_) => "usage",
            Self::Auth(_) => "auth",
            Self::NotFound(_) => "not_found",
            Self::Gcp(_) => "gcp",
            Self::Io(_) => "io",
        }
    }

    pub fn message(&self) -> &str {
        match self {
            Self::Usage(m) | Self::Auth(m) | Self::NotFound(m) | Self::Gcp(m) | Self::Io(m) => m,
        }
    }
}

impl fmt::Display for GsecretError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.message())
    }
}

impl std::error::Error for GsecretError {}

impl From<std::io::Error> for GsecretError {
    fn from(e: std::io::Error) -> Self {
        Self::Io(e.to_string())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn kinds_are_stable_names() {
        assert_eq!(GsecretError::NotFound("x".into()).kind(), "not_found");
        assert_eq!(GsecretError::Auth("x".into()).kind(), "auth");
        assert_eq!(GsecretError::Usage("m".into()).to_string(), "m");
    }
}
