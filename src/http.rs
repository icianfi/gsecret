//! The one door every HTTP client comes through.
//!
//! reqwest is built with `rustls-no-provider` and the provider is chosen
//! here: `aws-lc-rs`, whose key exchange tries X25519MLKEM768 first, so a
//! secret value recorded in transit today cannot be decrypted later by a
//! quantum computer (decision 5). `ring`, smaller, has no post-quantum key
//! exchange. The cost of choosing is that `build()` panics
//! when no process-wide provider is installed, and under `panic = "abort"`
//! that is a dead process. Installing it here, and not in `main`, covers unit
//! tests and every future call site; `clippy.toml` forbids the other doors.
//! Redirects are off for the same reason: every client gets the setting.

use std::sync::Once;

fn provider() -> rustls::crypto::CryptoProvider {
    rustls::crypto::aws_lc_rs::default_provider()
}

pub fn client_builder() -> reqwest::ClientBuilder {
    static INSTALL: Once = Once::new();
    INSTALL.call_once(|| {
        // Err means another provider is already installed, which serves too
        let _ = provider().install_default();
    });
    // Secret Manager never redirects. Following a 307 would resend a POST's
    // body, which may hold a value, to whatever host the response named
    #[allow(clippy::disallowed_methods)]
    reqwest::Client::builder().redirect(reqwest::redirect::Policy::none())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn key_exchange_tries_post_quantum_first() {
        let first = provider().kx_groups[0].name();
        assert_eq!(first, rustls::NamedGroup::X25519MLKEM768);
    }

    #[test]
    fn a_client_builds_twice_without_a_provider_installed_by_hand() {
        client_builder().build().expect("first client");
        client_builder().build().expect("second client");
    }
}
