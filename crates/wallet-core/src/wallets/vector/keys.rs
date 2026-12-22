//! New keys for Held Vector authorities, and the hash-based keys rebuilt
//! from the 32-byte seeds the vault keeps. Each is the key as its holder
//! has it; the identity its account stores is derived from it
//! ([`identity`](super::identity)).
//!
//! Seeds made here come from the OS (`OsRng`) on each call.
//!
//! An XMSS key is rebuilt from its seed through a ChaCha20
//! stream (Construction 3 Gen via `hazmat`). Changing that stream changes
//! every key: the known-answer test in `sign_tests` pins it.

use super::falcon;
use super::scheme::SchemeId;
use super::VectorError;
use crate::keys::signer::{KeypairSigner, WalletSigner};
use chacha20::cipher::{KeyIvInit, StreamCipher};
use chacha20::ChaCha20;
use fips204::ml_dsa_44;
use fips204::traits::SerDes;
use rand::RngCore;
use solana_pubkey::Pubkey;
use solana_xmss::hazmat::SecretKey as XmssSecret;
use std::str::FromStr;

/// A new ML-DSA-44 key for a Held Vector authority: public key, then the
/// private key bytes kept in the record.
pub fn new_mldsa44_authority() -> (Vec<u8>, Vec<u8>) {
    let (public, secret) = ml_dsa_44::try_keygen().expect("OS RNG for ML-DSA-44");
    (public.into_bytes().to_vec(), secret.into_bytes().to_vec())
}

/// A new Falcon-512 key for a Held Vector authority: public key, then the
/// secret key bytes kept in the record.
pub fn new_falcon512_authority() -> (Vec<u8>, Vec<u8>) {
    loop {
        let mut seed = zeroize::Zeroizing::new([0u8; 32]);
        rand::rngs::OsRng.fill_bytes(&mut *seed);
        if let Some((public, secret)) = falcon::from_seed(*seed) {
            return (public, secret.to_vec());
        }
    }
}

/// A new XMSS key for a Held Vector authority: public key (root ‖ P), then
/// the 32-byte seed the ChaCha20 stream expands into the hazmat secret.
pub fn new_xmss_authority() -> (Vec<u8>, Vec<u8>) {
    let mut seed = [0u8; 32];
    rand::rngs::OsRng.fill_bytes(&mut seed);
    let key = xmss_from_seed(&seed).expect("OS RNG for XMSS seed stream");
    (key.verifying_key().to_bytes().to_vec(), seed.to_vec())
}

/// A new MAYO-2 key for a Held Vector authority: public key, then the
/// 24-byte compact secret key the record keeps, from the OS.
pub fn new_mayo2_authority() -> (Vec<u8>, Vec<u8>) {
    let (secret, public) = mayo2::keypair(rand::rngs::OsRng);
    (public.as_bytes().to_vec(), secret.as_bytes().to_vec())
}

/// Rebuild the XMSS hazmat key from the vault's 32-byte seed.
pub fn xmss_from_seed(seed: &[u8; 32]) -> Result<XmssSecret, VectorError> {
    XmssSecret::generate(hash_seed_fill(seed)).map_err(|_| VectorError::SigningFailed {
        scheme: SchemeId::Xmss.label(),
    })
}

/// ChaCha20 keystream from `seed` with a zero nonce. Fills every Gen buffer
/// the same way every time, so a known seed yields a known public key.
fn hash_seed_fill(
    seed: &[u8; 32],
) -> impl FnMut(&mut [u8]) -> Result<(), solana_xmss::SigningError> + '_ {
    let mut cipher = ChaCha20::new(seed.into(), &[0u8; 12].into());
    move |buf| {
        buf.fill(0);
        cipher.apply_keystream(buf);
        Ok(())
    }
}

/// A new key for an account of `scheme` to rotate into: public key, then
/// the seed kept until the rotation lands. `None` for a scheme that keeps
/// its key.
pub fn new_rotating_key(scheme: SchemeId) -> Option<(Vec<u8>, Vec<u8>)> {
    match scheme {
        SchemeId::Xmss => Some(new_xmss_authority()),
        SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => None,
    }
}

/// A new key of `scheme` to keep in a Vector wallet's record: what the
/// account is created with, then the secret the record keeps.
pub fn new_held_key(scheme: SchemeId) -> (Vec<u8>, Vec<u8>) {
    match scheme {
        SchemeId::Ed25519 => {
            let key = KeypairSigner::new_random();
            (key.pubkey().to_bytes().to_vec(), key.seed_bytes().to_vec())
        }
        SchemeId::MlDsa44 => new_mldsa44_authority(),
        SchemeId::Falcon512 => new_falcon512_authority(),
        SchemeId::Xmss => new_xmss_authority(),
        SchemeId::Mayo2 => new_mayo2_authority(),
    }
}

/// A key of `scheme` as a person pastes it: an Ed25519 key in base58, any
/// other in hex, with or without `0x`. A key no account could sign for (an
/// Ed25519 key of small order or in a second encoding, a Falcon-512 key that
/// does not prepare) is refused: the program would make an account of it all
/// the same, and nothing could ever move what it holds.
pub fn parse_public_key(scheme: SchemeId, text: &str) -> Result<Vec<u8>, VectorError> {
    let text = text.trim();
    let bad = || VectorError::BadKeyText {
        scheme: scheme.label(),
    };
    let key = match scheme {
        SchemeId::Ed25519 => Pubkey::from_str(text)
            .map_err(|_| bad())?
            .to_bytes()
            .to_vec(),
        SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Xmss | SchemeId::Mayo2 => {
            let hex = text
                .strip_prefix("0x")
                .or_else(|| text.strip_prefix("0X"))
                .unwrap_or(text);
            hex::decode(hex).map_err(|_| bad())?
        }
    };
    scheme.check_creatable(&key)?;
    Ok(key)
}
