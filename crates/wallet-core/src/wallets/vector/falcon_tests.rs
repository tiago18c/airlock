//! The keys `falcon-rust` 0.3.1 writes wrong, mended: two recovery phrases
//! whose Falcon-512 key is one, found by trying phrases in order.

use super::*;
use crate::wallets::vector::{phrase_key, phrase_seed, SchemeId};

/// Its key's bytes read back as another key.
const READS_AS_ANOTHER: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon able foil";
/// Its key's bytes are refused.
const REFUSED: &str =
    "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon amateur beef";

/// The key of `phrase` as an earlier Airlock kept it: public key, then
/// what `falcon-rust` wrote.
fn as_written(phrase: &str) -> (SecretKey, Vec<u8>, Vec<u8>) {
    let seed = phrase_seed(phrase, SchemeId::Falcon512, 0).unwrap();
    let (secret, public) = falcon512::keygen(seed.as_slice().try_into().unwrap());
    let written = secret.to_bytes();
    (secret, public.to_bytes(), written)
}

fn signs(secret: &SecretKey, public: &[u8]) {
    let public = falcon512::PublicKey::from_bytes(public).unwrap();
    for message in 0..3u8 {
        let signature = falcon512::sign(&[message; 39], secret);
        assert!(falcon512::verify(&[message; 39], &signature, &public));
    }
}

#[test]
fn a_key_written_wrong_is_mended_and_signs() {
    // Both are still written wrong: once `falcon-rust` is fixed, this says so.
    let (secret, _, written) = as_written(READS_AS_ANOTHER);
    assert!(SecretKey::from_bytes(&written).unwrap() != secret);
    let (_, _, written) = as_written(REFUSED);
    assert!(SecretKey::from_bytes(&written).is_err());

    for phrase in [READS_AS_ANOTHER, REFUSED] {
        let (_, public, written) = as_written(phrase);
        let mended = mend_falcon512(&public, &written).unwrap();
        assert_ne!(mended.as_slice(), written);
        // Read by `falcon-rust` alone, as an earlier Airlock would.
        let key = SecretKey::from_bytes(&mended).unwrap();
        assert_eq!(
            falcon512::PublicKey::from_secret_key(&key).to_bytes(),
            public
        );
        signs(&key, &public);
        // Once mended, it is a sound key, and a new one is written so.
        assert_eq!(mend_falcon512(&public, &mended), Some(mended.clone()));
        assert_eq!(
            phrase_key(phrase, SchemeId::Falcon512, 0).unwrap(),
            (public, mended)
        );
    }
}

#[test]
fn a_sound_key_is_kept_as_it_was_written() {
    for seed in 0..3u8 {
        let (secret, public) = falcon512::keygen([seed; 32]);
        let written = secret.to_bytes();
        let kept = mend_falcon512(&public.to_bytes(), &written).unwrap();
        assert_eq!(kept.as_slice(), written);
        assert!(falcon512_key(&public.to_bytes(), &written).unwrap() == secret);
    }
}

#[test]
fn what_is_no_key_of_the_public_key_is_refused() {
    let (secret, public) = falcon512::keygen([1; 32]);
    let (public, secret) = (public.to_bytes(), secret.to_bytes());
    let (_, other) = falcon512::keygen([2; 32]);
    assert!(mend_falcon512(&other.to_bytes(), &secret).is_none());
    assert!(mend_falcon512(&public, &secret[..SECRET_LEN - 1]).is_none());
    assert!(mend_falcon512(&public[1..], &secret).is_none());
    // A change of `F` that is no cut of its high bit cannot be mended.
    let mut broken = secret.clone();
    *broken.last_mut().unwrap() ^= 1;
    assert!(mend_falcon512(&public, &broken).is_none());
    let mut broken = secret;
    broken[SECRET_LEN - N..].fill(0);
    assert!(mend_falcon512(&public, &broken).is_none());
}
