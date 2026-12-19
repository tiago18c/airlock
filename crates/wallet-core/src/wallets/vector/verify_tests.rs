//! The check of a signature ([`verifier_check`]) held to what each verifier
//! program answers, by the cases the verifier repositories' own tests give
//! the deployed programs (`program/tests/verify.rs` in each, at the pinned
//! revision): the same input, and the same `ProgramError` those tests
//! expect. `digest_tests` runs the core repository's published vectors
//! through it, and `flow-tests` gives it and the deployed programs the same
//! `Verify` on LiteSVM.

use super::*;
use crate::keys::KeypairSigner;
use fips204::traits::{KeyGen, SerDes, Signer as _};
use solana_program_error::ProgramError;

/// The message these advances sign.
const MESSAGE: [u8; 32] = [0x5a; 32];

/// A `Verify`'s data for a key that never changes: the signature alone.
fn keeps(signature: &[u8]) -> Vec<u8> {
    verify_data(SchemeId::Ed25519, &[], signature)
}

/// A `Verify`'s data that puts `update` in front of the signature, as a
/// key that changes would: for one that never does, bytes too many.
fn with_update(update: &[u8], signature: &[u8]) -> Vec<u8> {
    [update, signature].concat()
}

const BAD_UPDATE: Result<(), ProgramError> = Err(ProgramError::InvalidArgument);

fn check(scheme: SchemeId, identity: &[u8], data: &[u8]) -> Result<(), ProgramError> {
    verifier_check(scheme, identity, &MESSAGE, data)
}

const REFUSED: Result<(), ProgramError> = Err(ProgramError::MissingRequiredSignature);
const BAD_DATA: Result<(), ProgramError> = Err(ProgramError::InvalidInstructionData);
const BAD_IDENTITY: Result<(), ProgramError> = Err(ProgramError::InvalidAccountData);

fn ed25519(seed: u8) -> (Vec<u8>, VectorSigner) {
    let signer = KeypairSigner::from_seed(&[seed; 32]).unwrap();
    let key = crate::keys::WalletSigner::pubkey(&signer)
        .to_bytes()
        .to_vec();
    (key, VectorSigner::Ed25519(signer))
}

#[test]
fn ed25519_takes_its_keys_signature_and_nothing_else() {
    let (key, signer) = ed25519(1);
    let signature = signer.sign(&MESSAGE).unwrap();
    assert_eq!(check(SchemeId::Ed25519, &key, &keeps(&signature)), Ok(()));
    // Over another message, or by another key.
    let other = signer.sign(&[1; 32]).unwrap();
    assert_eq!(check(SchemeId::Ed25519, &key, &keeps(&other)), REFUSED);
    let (_, someone) = ed25519(2);
    let theirs = someone.sign(&MESSAGE).unwrap();
    assert_eq!(check(SchemeId::Ed25519, &key, &keeps(&theirs)), REFUSED);
    // The key never changes: bytes in front of the signature, another
    // key's or an update's, are refused.
    let named = with_update(&ed25519(2).0, &signature);
    assert_eq!(check(SchemeId::Ed25519, &key, &named), BAD_DATA);
    // A byte more or less is no signature; an identity of another length
    // no key.
    assert_eq!(
        check(SchemeId::Ed25519, &key, &keeps(&signature[..63])),
        BAD_DATA
    );
    assert_eq!(
        check(
            SchemeId::Ed25519,
            &key,
            &[&keeps(&signature)[..], &[0]].concat()
        ),
        BAD_DATA
    );
    assert_eq!(
        check(SchemeId::Ed25519, &key[..31], &keeps(&signature)),
        BAD_IDENTITY
    );
}

/// `a_small_order_key_never_verifies` and
/// `verify_refuses_small_order_non_canonical_and_off_curve_keys`: the eight
/// points of small order, second encodings (y at least p) and bytes that are
/// no point, with the forgery `R` = identity, `s` = 0 and with a real key's
/// signature.
#[test]
fn ed25519_refuses_a_key_of_small_order_a_second_encoding_or_no_point() {
    const SMALL_ORDER: [&str; 8] = [
        "0100000000000000000000000000000000000000000000000000000000000000",
        "ecffffffffffffffffffffffffffffffffffffffffffffffffffffffffffff7f",
        "0000000000000000000000000000000000000000000000000000000000000000",
        "0000000000000000000000000000000000000000000000000000000000000080",
        "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac037a",
        "c7176a703d4dd84fba3c0b760d10670f2a2053fa2c39ccc64ec7fd7792ac03fa",
        "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc05",
        "26e8958fc2b227b045c3f489f2ef98f0d5dfac05d3c63339b13802886d53fc85",
    ];
    let mut weak: Vec<[u8; 32]> = SMALL_ORDER
        .iter()
        .map(|hex| hex::decode(hex).unwrap().try_into().unwrap())
        .collect();
    for (low, high) in [(0xedu8, 0x7fu8), (0xee, 0x7f), (0xef, 0x7f)] {
        for sign in [0u8, 0x80] {
            let mut key = [0xff; 32];
            key[0] = low;
            key[31] = high | sign;
            weak.push(key);
        }
    }
    let off_curve = (2u8..)
        .map(|byte| [byte; 32])
        .find(|key| !Pubkey::new_from_array(*key).is_on_curve())
        .unwrap();
    weak.push(off_curve);

    let mut forgery = [0u8; 64];
    forgery[0] = 1;
    let (_, signer) = ed25519(1);
    let real = signer.sign(&MESSAGE).unwrap();
    for key in weak {
        for signature in [&forgery[..], &real] {
            assert_eq!(
                check(SchemeId::Ed25519, &key, &keeps(signature)),
                REFUSED,
                "{}",
                hex::encode(key)
            );
        }
    }
}

fn falcon() -> (Vec<u8>, VectorSigner) {
    let (key, secret) = new_falcon512_authority();
    let secret = falcon_rust::falcon512::SecretKey::from_bytes(&secret).unwrap();
    (
        initial_key(SchemeId::Falcon512, &key).unwrap(),
        VectorSigner::Falcon512(Box::new(secret)),
    )
}

#[test]
fn falcon512_takes_its_keys_signature_and_nothing_else() {
    let (identity, signer) = falcon();
    let signature = signer.sign(&MESSAGE).unwrap();
    assert_eq!(
        check(SchemeId::Falcon512, &identity, &keeps(&signature)),
        Ok(())
    );
    // `verify_refuses_a_signature_of_another_key`, `…_an_all_zero_signature`.
    let (_, other) = falcon();
    let theirs = other.sign(&MESSAGE).unwrap();
    assert_eq!(
        check(SchemeId::Falcon512, &identity, &keeps(&theirs)),
        REFUSED
    );
    assert_eq!(
        check(SchemeId::Falcon512, &identity, &keeps(&[0; 666])),
        REFUSED
    );
    // `…_a_signature_of_another_length`.
    let longer = [&keeps(&signature)[..], &[0]].concat();
    let shorter = &keeps(&signature)[..665];
    assert_eq!(check(SchemeId::Falcon512, &identity, &longer), BAD_DATA);
    assert_eq!(check(SchemeId::Falcon512, &identity, shorter), BAD_DATA);
    // `…_a_next_key`.
    let (next, _) = falcon();
    let named = with_update(&next, &signature);
    assert_eq!(check(SchemeId::Falcon512, &identity, &named), BAD_DATA);
    // `…_an_account_whose_key_is_not_a_key`: a coefficient out of range.
    let mut not_a_key = identity.clone();
    let last = not_a_key.len() - 2;
    not_a_key[last..].copy_from_slice(&u16::MAX.to_le_bytes());
    assert_eq!(
        check(SchemeId::Falcon512, &not_a_key, &keeps(&signature)),
        BAD_IDENTITY
    );
}

/// An ML-DSA-44 key, its account's identity, and its secret.
fn mldsa(seed: u8) -> (Vec<u8>, Vec<u8>, fips204::ml_dsa_44::PrivateKey) {
    let (public, secret) = fips204::ml_dsa_44::KG::keygen_from_seed(&[seed; 32]);
    let key = public.into_bytes().to_vec();
    let identity = stored_identity(SchemeId::MlDsa44, &key).unwrap();
    (key, identity, secret)
}

fn mldsa_sign(secret: &fips204::ml_dsa_44::PrivateKey, message: &[u8; 32]) -> Vec<u8> {
    VectorSigner::MlDsa44(Box::new(secret.clone()))
        .sign(message)
        .unwrap()
}

/// Where the parts of an ML-DSA-44 signature start: `c~` (32 bytes), `z`,
/// the hint indices, and the hints' four cumulative counts.
const Z_START: usize = 32;
const HINT_START: usize = 2336;
const HINT_COUNTS: usize = 2416;

#[test]
fn mldsa44_takes_its_keys_signature_and_nothing_else() {
    let (_, identity, secret) = mldsa(1);
    let signature = mldsa_sign(&secret, &MESSAGE);
    assert_eq!(
        check(SchemeId::MlDsa44, &identity, &keeps(&signature)),
        Ok(())
    );
    // `advance_signature_over_another_message_fails`,
    // `advance_signature_of_another_key_fails`.
    let other = mldsa_sign(&secret, &[7; 32]);
    assert_eq!(check(SchemeId::MlDsa44, &identity, &keeps(&other)), REFUSED);
    let (_, _, someone) = mldsa(2);
    let theirs = mldsa_sign(&someone, &MESSAGE);
    assert_eq!(
        check(SchemeId::MlDsa44, &identity, &keeps(&theirs)),
        REFUSED
    );
    // `a_replay_and_another_context_are_refused`: a context other than the
    // empty one.
    let context = secret
        .try_sign(&signed_message(&MESSAGE), b"airlock")
        .unwrap();
    assert_eq!(
        check(SchemeId::MlDsa44, &identity, &keeps(&context)),
        REFUSED
    );
    // `advance_signature_of_another_length_fails`.
    assert_eq!(
        check(SchemeId::MlDsa44, &identity, &keeps(&signature[..2419])),
        BAD_DATA
    );
    assert_eq!(
        check(
            SchemeId::MlDsa44,
            &identity,
            &[&keeps(&signature)[..], &[0]].concat()
        ),
        BAD_DATA
    );
    // The key never changes.
    let named = with_update(&[0, 0, 0, 1], &signature);
    assert_eq!(check(SchemeId::MlDsa44, &identity, &named), BAD_DATA);
    // `verify_refuses_an_identity_of_another_length`: anything but a whole
    // prepared key after the public key.
    for len in [identity.len() - 4, identity.len() + 4] {
        let mut other = identity.clone();
        other.resize(len, 0);
        assert_eq!(
            check(SchemeId::MlDsa44, &other, &keeps(&signature)),
            BAD_IDENTITY
        );
    }
    // The public key alone, as an account made before the program kept it
    // would read.
    assert_eq!(
        check(SchemeId::MlDsa44, &identity[1312..], &keeps(&signature)),
        BAD_IDENTITY
    );
    // `verify_refuses_the_account_of_another_key`: the account stores
    // another key's prepared key, which then is what signs.
    let (_, theirs_stored, _) = mldsa(2);
    let mut swapped = identity.clone();
    swapped[1312..].copy_from_slice(&theirs_stored[1312..]);
    assert_eq!(
        check(SchemeId::MlDsa44, &swapped, &keeps(&signature)),
        REFUSED
    );
    assert_eq!(check(SchemeId::MlDsa44, &swapped, &keeps(&theirs)), Ok(()));
}

#[test]
fn mldsa44_refuses_a_signature_changed_anywhere() {
    let (_, identity, secret) = mldsa(3);
    // `advance_flipped_bit_in_each_region_fails`.
    for at in [
        0,
        31,
        Z_START,
        1000,
        HINT_START - 1,
        HINT_START,
        HINT_COUNTS,
        2419,
    ] {
        for bit in [0, 7] {
            let mut signature = mldsa_sign(&secret, &MESSAGE);
            signature[at] ^= 1 << bit;
            assert_eq!(
                check(SchemeId::MlDsa44, &identity, &keeps(&signature)),
                REFUSED,
                "byte {at}, bit {bit}"
            );
        }
    }
    // `advance_hint_count_above_omega_fails`.
    for count in [81, 255] {
        let mut signature = mldsa_sign(&secret, &MESSAGE);
        signature[HINT_COUNTS + 3] = count;
        assert_eq!(
            check(SchemeId::MlDsa44, &identity, &keeps(&signature)),
            REFUSED
        );
    }
    // A signature whose hints leave an index slot free, as
    // `sign_with_room` finds one. Signing is hedged, so the message is kept
    // with the signature found for it.
    let (message, roomy) = (0u8..=u8::MAX)
        .map(|at| ([at; 32], mldsa_sign(&secret, &[at; 32])))
        .find(|(_, signature)| signature[HINT_COUNTS + 3] < 80)
        .unwrap();
    let at = |signature: &[u8]| {
        verifier_check(SchemeId::MlDsa44, &identity, &message, &keeps(signature))
    };
    assert_eq!(at(&roomy), Ok(()));
    // `advance_decreasing_hint_counts_fail`.
    let mut decreasing = roomy.clone();
    decreasing[HINT_COUNTS + 2] = decreasing[HINT_COUNTS + 3] + 1;
    assert_eq!(at(&decreasing), REFUSED);
    // `advance_nonzero_hint_padding_fails`.
    let mut padded = roomy.clone();
    let free = HINT_START + padded[HINT_COUNTS + 3] as usize;
    padded[free] = 1;
    assert_eq!(at(&padded), REFUSED);
    padded[free] = 0;
    padded[HINT_COUNTS - 1] = 1;
    assert_eq!(at(&padded), REFUSED);
}

/// A MAYO-2 key of `seed`, the identity its account stores, and its
/// signer, as the verifier's tests make one.
fn mayo(seed: u8) -> (Vec<u8>, Vec<u8>, VectorSigner) {
    let (secret, public) = mayo2::keypair_from_seed(&[seed; mayo2::SECRET_KEY_BYTES]);
    let key = public.as_bytes().to_vec();
    let identity = stored_identity(SchemeId::Mayo2, &key).unwrap();
    (
        key,
        identity,
        VectorSigner::Mayo2(Box::new((secret, public))),
    )
}

/// What the verifier's tests sign with: a fixed salt randomizer, so a
/// signature is the same each run.
fn mayo_sign(signer: &VectorSigner, bytes: &[u8]) -> Vec<u8> {
    let VectorSigner::Mayo2(key) = signer else {
        panic!("a MAYO-2 signer");
    };
    mayo2::sign_with_randomness(&key.0, bytes, &[9; mayo2::R_BYTES])
        .as_bytes()
        .to_vec()
}

#[test]
fn mayo2_takes_its_keys_signature_and_nothing_else() {
    let (_, identity, signer) = mayo(1);
    // The app's own signatures, with a salt from the OS.
    let signature = signer.sign(&MESSAGE).unwrap();
    assert_eq!(signature.len(), 239);
    assert_eq!(
        check(SchemeId::Mayo2, &identity, &keeps(&signature)),
        Ok(())
    );
    assert_ne!(signer.sign(&MESSAGE).unwrap(), signature);
    let fixed = mayo_sign(&signer, &signed_message(&MESSAGE));
    assert_eq!(check(SchemeId::Mayo2, &identity, &keeps(&fixed)), Ok(()));
    // `a_signature_of_another_message_or_key_is_refused`.
    let (_, _, someone) = mayo(2);
    for refused in [
        mayo_sign(&signer, &signed_message(&[7; 32])),
        mayo_sign(&someone, &signed_message(&MESSAGE)),
        vec![0; 239],
    ] {
        assert_eq!(check(SchemeId::Mayo2, &identity, &keeps(&refused)), REFUSED);
    }
    // `a_signature_of_the_bare_message_is_refused`: the key signs the prefix
    // and the message, never the message alone.
    let bare = mayo_sign(&signer, &MESSAGE);
    assert_eq!(check(SchemeId::Mayo2, &identity, &keeps(&bare)), REFUSED);
    // `a_signature_of_another_length_is_refused`.
    for wrong in [
        Vec::new(),
        fixed[..238].to_vec(),
        [&fixed[..], &[0]].concat(),
    ] {
        assert_eq!(check(SchemeId::Mayo2, &identity, &keeps(&wrong)), BAD_DATA);
    }
    // `a_next_key_is_refused`: the key never changes, and a next key, validly
    // signed, is refused.
    let named = with_update(&identity[..32], &fixed);
    assert_eq!(check(SchemeId::Mayo2, &identity, &named), BAD_DATA);
    // `an_identity_of_another_length_is_refused`: anything but a whole
    // prepared key after the public key.
    for len in [0, 2928, identity.len() - 8, identity.len() + 8] {
        let mut other = identity.clone();
        other.resize(len, 0);
        assert_eq!(
            check(SchemeId::Mayo2, &other, &keeps(&fixed)),
            BAD_IDENTITY,
            "{len}"
        );
    }
    // The prepared key is what verifies, read after the public key: an
    // account that stored another key's prepared key verifies that key.
    let (_, theirs_stored, _) = mayo(2);
    let mut swapped = identity.clone();
    swapped[2928..].copy_from_slice(&theirs_stored[2928..]);
    assert_eq!(check(SchemeId::Mayo2, &swapped, &keeps(&fixed)), REFUSED);
    let theirs = mayo_sign(&someone, &signed_message(&MESSAGE));
    assert_eq!(check(SchemeId::Mayo2, &swapped, &keeps(&theirs)), Ok(()));
}

/// `a_flipped_bit_anywhere_is_refused`: every byte of a signature counts.
#[test]
fn mayo2_refuses_a_signature_changed_anywhere() {
    let (_, identity, signer) = mayo(3);
    let signature = mayo_sign(&signer, &signed_message(&MESSAGE));
    for at in 0..signature.len() {
        for bit in [0, 7] {
            let mut changed = signature.clone();
            changed[at] ^= 1 << bit;
            assert_eq!(
                check(SchemeId::Mayo2, &identity, &keeps(&changed)),
                REFUSED,
                "byte {at}, bit {bit}"
            );
        }
    }
}

/// `mayo2::verify`, which checks against the public key alone, answers as the
/// check here does, which reads the prepared key: the signer and the
/// verifier's library agree on the key, the signature and what is signed.
#[test]
fn mayo2_verify_against_the_key_alone_agrees() {
    for seed in [4, 5, 6] {
        let (key, identity, signer) = mayo(seed);
        let public = mayo2::PublicKey::try_from(key.as_slice()).unwrap();
        for message in [MESSAGE, [seed; 32]] {
            let signature = signer.sign(&message).unwrap();
            let parsed = mayo2::Signature::try_from(signature.as_slice()).unwrap();
            assert!(mayo2::verify(&public, &signed_message(&message), &parsed));
            assert_eq!(
                verifier_check(SchemeId::Mayo2, &identity, &message, &keeps(&signature)),
                Ok(())
            );
            let mut changed = signature.clone();
            changed[seed as usize] ^= 1;
            let parsed = mayo2::Signature::try_from(changed.as_slice()).unwrap();
            assert!(!mayo2::verify(&public, &signed_message(&message), &parsed));
            assert_eq!(
                verifier_check(SchemeId::Mayo2, &identity, &message, &keeps(&changed)),
                REFUSED
            );
        }
    }
}

fn xmss(seed: u8) -> (Vec<u8>, VectorSigner) {
    let secret = xmss_from_seed(&[seed; 32]).unwrap();
    let signer = VectorSigner::Xmss(Box::new(secret));
    (signer.key(), signer)
}

/// XMSS's `Verify` of a signature with `leaf`, carrying the update
/// `next_leaf`, for the account that holds `key` with `floor` the lowest
/// leaf that may sign.
fn xmss_check(
    key: &[u8],
    signer: &VectorSigner,
    floor: u32,
    leaf: u32,
    next_leaf: u32,
) -> Result<(), ProgramError> {
    let signature = signer.sign_leaf(leaf, &MESSAGE).unwrap();
    check(
        SchemeId::Xmss,
        &xmss_next_key(key, floor).unwrap(),
        &verify_data(SchemeId::Xmss, &xmss_update(next_leaf), &signature),
    )
}

/// `skipped_leaves_may_sign_but_never_a_lower_one`,
/// `after_the_last_leaf_nothing_signs` and
/// `verify_refuses_another_key_another_next_or_length`.
#[test]
fn xmss_holds_every_leaf_to_its_rules() {
    let (key, signer) = xmss(1);
    let leaf_used = Err(vector_xmss::XmssError::LeafUsed.into());
    // A leaf below the lowest has signed already.
    assert_eq!(xmss_check(&key, &signer, 5, 4, 5), leaf_used);
    // The update moves the lowest to the leaf after the signature's, and
    // nowhere else.
    for next_leaf in [5, 7] {
        assert_eq!(xmss_check(&key, &signer, 5, 5, next_leaf), BAD_UPDATE);
    }
    assert_eq!(xmss_check(&key, &signer, 5, 5, 6), Ok(()));
    // Skipped leaves may sign, never a lower one.
    assert_eq!(xmss_check(&key, &signer, 5, 9, 10), Ok(()));
    // The last leaf signs, and after it nothing does.
    let last = XMSS_LEAVES - 1;
    assert_eq!(xmss_check(&key, &signer, last, last, last + 1), Ok(()));
    assert_eq!(
        xmss_check(&key, &signer, XMSS_LEAVES, last, last + 1),
        leaf_used
    );
}

/// `verify_refuses_another_key_another_next_or_length`, and a `Verify`
/// without its update.
#[test]
fn xmss_refuses_a_verify_without_its_update_or_of_other_lengths() {
    let (key, signer) = xmss(3);
    let identity = xmss_next_key(&key, 0).unwrap();
    let next = xmss_update(1);
    let signature = signer.sign_leaf(0, &MESSAGE).unwrap();
    let valid = verify_data(SchemeId::Xmss, &next, &signature);
    assert_eq!(check(SchemeId::Xmss, &identity, &valid), Ok(()));
    // One update, at offset 0 of the 4-byte state, 4 bytes long.
    assert_eq!(valid[..5], [1, 0, 0, 4, 0]);
    assert_eq!(
        check(SchemeId::Xmss, &identity, &keeps(&signature)),
        BAD_DATA
    );
    let update_end = 5 + next.len();
    for edit in 0..4 {
        let mut invalid = valid.clone();
        match edit {
            0 => drop(invalid.remove(update_end - 1)),
            1 => invalid.insert(update_end, 0),
            2 => drop(invalid.pop()),
            _ => invalid.push(0),
        }
        assert_eq!(
            check(SchemeId::Xmss, &identity, &invalid),
            BAD_DATA,
            "{edit}"
        );
    }
    for len in [44, 46] {
        let identity = vec![0; len];
        let data = verify_data(SchemeId::Xmss, &next, &[0; 1037]);
        assert_eq!(check(SchemeId::Xmss, &identity, &data), BAD_IDENTITY);
    }
    let other = signer.sign_leaf(0, &[1; 32]).unwrap();
    assert_eq!(
        check(
            SchemeId::Xmss,
            &identity,
            &verify_data(SchemeId::Xmss, &next, &other)
        ),
        REFUSED
    );
    let (_, someone) = xmss(4);
    let theirs = someone.sign_leaf(0, &MESSAGE).unwrap();
    assert_eq!(
        check(
            SchemeId::Xmss,
            &identity,
            &verify_data(SchemeId::Xmss, &next, &theirs)
        ),
        REFUSED
    );
}

#[test]
fn what_a_verifier_refuses_reads_as_the_apps_reason() {
    let (key, signer) = xmss(5);
    let signature = signer.sign_leaf(3, &MESSAGE).unwrap();
    let identity = |leaf| xmss_next_key(&key, leaf).unwrap();
    assert_eq!(
        verify(
            SchemeId::Xmss,
            &identity(4),
            &MESSAGE,
            &xmss_update(4),
            &signature
        ),
        Err(VectorError::LeafUsed)
    );
    assert_eq!(
        verify(
            SchemeId::Xmss,
            &identity(0),
            &MESSAGE,
            &xmss_update(5),
            &signature
        ),
        Err(VectorError::BadNextKey { scheme: "XMSS" })
    );
    verify(
        SchemeId::Xmss,
        &identity(0),
        &MESSAGE,
        &xmss_update(4),
        &signature,
    )
    .unwrap();
    let (_, stored, secret) = mldsa(4);
    assert_eq!(
        verify(
            SchemeId::MlDsa44,
            &stored,
            &[1; 32],
            &[],
            &mldsa_sign(&secret, &MESSAGE)
        ),
        Err(VectorError::DoesNotVerify {
            scheme: "ML-DSA-44"
        })
    );
    let (key, stored, signer) = mayo(7);
    let signature = signer.sign(&MESSAGE).unwrap();
    assert_eq!(
        verify(SchemeId::Mayo2, &stored, &[1; 32], &[], &signature),
        Err(VectorError::DoesNotVerify { scheme: "MAYO-2" })
    );
    // An update is the app's own refusal, before the verifier's.
    assert_eq!(
        verify(SchemeId::Mayo2, &stored, &MESSAGE, &key, &signature),
        Err(VectorError::KeepsItsKey { scheme: "MAYO-2" })
    );
    // The key alone is no identity: the prepared key has to follow it.
    assert!(matches!(
        verify(SchemeId::Mayo2, &key, &MESSAGE, &[], &signature),
        Err(VectorError::KeyLength { .. })
    ));
    assert_eq!(
        verify(SchemeId::Mayo2, &stored, &MESSAGE, &[], &signature),
        Ok(())
    );
}
