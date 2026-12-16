//! Which schemes this build offers, and which it can keep a key of.
//!
//! Every build reads every scheme. This answers only what the app builds: a
//! Vector wallet already in the vault is listed either way, and a
//! transaction for one is explained either way.

use super::SchemeId;

/// Whether a wallet of `scheme` may be added at all, with its key here or
/// elsewhere. Every scheme is.
pub fn scheme_offered(scheme: SchemeId) -> bool {
    match scheme {
        SchemeId::Ed25519
        | SchemeId::MlDsa44
        | SchemeId::Falcon512
        | SchemeId::Xmss
        | SchemeId::Mayo2 => true,
    }
}

/// Whether this build may keep a key of `scheme` and sign with it.
///
/// A key that signs once per leaf has to remember what it signed.
/// A browser can clear its storage or sync an older copy back, so the web
/// build keeps no such key. Falcon-512 is not on the web build either (D3): the
/// crate is unaudited and uses floating point. MAYO-2 signs where ML-DSA-44
/// does: `mayo2` is integer-only and builds for every target, and is
/// labelled experimental where it is offered. A scheme that is not
/// [`scheme_offered`] signs nowhere.
pub fn signs_here(scheme: SchemeId) -> bool {
    match scheme {
        SchemeId::Falcon512 | SchemeId::Xmss => !cfg!(target_arch = "wasm32"),
        SchemeId::Ed25519 | SchemeId::MlDsa44 | SchemeId::Mayo2 => true,
    }
}
