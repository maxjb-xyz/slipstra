//! The TLS settings every connection to the API uses.
//!
//! rustls runs on aws-lc-rs, which offers the hybrid post-quantum key exchange
//! X25519MLKEM768 first and falls back to X25519 for servers that don't support it. Someone
//! recording our traffic today can't decrypt it later with a quantum computer, as long as the
//! server agreed to the hybrid exchange (Cloudflare's edge does).

use std::sync::Arc;

use rustls::crypto::CryptoProvider;

/// The crypto provider for TLS.
pub fn provider() -> CryptoProvider {
    rustls::crypto::aws_lc_rs::default_provider()
}

/// Make [`provider`] the process default. Call it first thing in every program that connects
/// to the API: some libraries (the desktop app's updater) otherwise pick `ring`, which has no
/// post-quantum key exchange. Calling it again does nothing.
pub fn install() {
    if CryptoProvider::get_default().is_none() {
        // Fails only if another thread installed one in between, which is fine.
        let _ = provider().install_default();
    }
}

/// The provider in use, after [`install`].
pub fn installed() -> Option<Arc<CryptoProvider>> {
    CryptoProvider::get_default().cloned()
}

#[cfg(test)]
mod tests {
    use super::*;
    use rustls::NamedGroup;

    #[test]
    fn post_quantum_key_exchange_comes_first() {
        let groups: Vec<NamedGroup> = provider().kx_groups.iter().map(|g| g.name()).collect();
        assert_eq!(groups.first(), Some(&NamedGroup::X25519MLKEM768));
        assert!(groups.contains(&NamedGroup::X25519));
    }

    #[test]
    fn install_sets_the_default_once() {
        install();
        install();
        let p = installed().expect("installed");
        assert_eq!(p.kx_groups[0].name(), NamedGroup::X25519MLKEM768);
    }
}
