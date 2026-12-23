//! Which key signs for a Vector wallet, and the check of what it signed.

use super::*;
use crate::ids::WalletId;
use crate::keys::signer::{KeypairSigner, WalletSigner};
use crate::wallets::record::{Authority, WalletKind, WalletRecord};
use crate::wallets::vault::VaultData;
use crate::wallets::vector::*;
use sha2::Digest;
use wallet_vault::SecretBytes;

fn vector(key: &[u8], scheme: SchemeId, authority: Authority) -> WalletRecord {
    WalletRecord::vector("Quantum", scheme, PROGRAM_ID, key.to_vec(), authority)
}

fn held_ed25519(key: &KeypairSigner) -> Authority {
    Authority::Held {
        secret: SecretBytes(key.seed_bytes().to_vec()),
        next_leaf: 0,
    }
}

/// `signature` is `scheme`'s over `message` for the account of `key`,
/// whose `Verify` carries `update`, as its verifier checks it.
fn verifies(scheme: SchemeId, key: &[u8], message: &[u8; 32], update: &[u8], signature: &[u8]) {
    verify(
        scheme,
        &stored_identity(scheme, key).unwrap(),
        message,
        update,
        signature,
    )
    .unwrap();
}

#[test]
fn the_key_kept_in_the_record_or_a_hot_wallet_signs_and_nothing_else_does() {
    let key = KeypairSigner::new_random();
    let public = key.pubkey().to_bytes();

    let kept = vector(&public, SchemeId::Ed25519, held_ed25519(&key));
    let id = kept.id;
    let wallets = [kept];
    let signer = VectorSigner::from_record(&wallets, id).unwrap();
    assert_eq!(signer.key(), public.to_vec());
    let keys = local_vector_keys(&wallets);
    assert_eq!(keys.len(), 1);
    assert_eq!(keys[0].account, wallets[0].vector_account().unwrap());

    let hot = WalletRecord::from_keypair_seed("Hot", key.seed_bytes());
    let through = vector(
        &public,
        SchemeId::Ed25519,
        Authority::Wallet { wallet: hot.id },
    );
    let id = through.id;
    let wallets = [hot, through];
    assert!(VectorSigner::from_record(&wallets, id).is_ok());

    let elsewhere = vector(&public, SchemeId::Ed25519, Authority::Outside);
    let id = elsewhere.id;
    let wallets = [elsewhere];
    assert_eq!(
        VectorSigner::from_record(&wallets, id).err(),
        Some(VectorError::SignedElsewhere("Quantum".into()))
    );
    assert!(local_vector_keys(&wallets).is_empty());

    // A key that is not the one the account was made with.
    let other = vector(&[9; 32], SchemeId::Ed25519, held_ed25519(&key));
    let id = other.id;
    assert_eq!(
        VectorSigner::from_record(&[other], id).err(),
        Some(VectorError::NotTheKey {
            wallet: "Quantum".into()
        })
    );
    assert_eq!(
        VectorSigner::from_record(&[], WalletId::new()).err(),
        Some(VectorError::NotVector)
    );
}

#[test]
fn an_mldsa44_key_in_the_record_signs_its_digest() {
    let (public, secret) = new_mldsa44_authority();
    let kept = vector(
        &public,
        SchemeId::MlDsa44,
        Authority::Held {
            secret: SecretBytes(secret),
            next_leaf: 0,
        },
    );
    let id = kept.id;
    let wallets = [kept];
    let signer = VectorSigner::from_record(&wallets, id).unwrap();
    assert_eq!(signer.scheme(), SchemeId::MlDsa44);
    assert_eq!(signer.key(), public);
    let digest = [11u8; 32];
    let signature = signer.sign(&digest).unwrap();
    assert_eq!(signature.len(), SchemeId::MlDsa44.signature_len());
    verifies(SchemeId::MlDsa44, &public, &digest, &[], &signature);
}

#[test]
fn an_xmss_seed_stream_is_pinned_and_signs_a_leaf() {
    let seed = [7u8; 32];
    let key = xmss_from_seed(&seed).unwrap();
    let public = key.verifying_key().to_bytes().to_vec();
    // Changing the ChaCha20 construction changes this hash.
    assert_eq!(
        &hex::encode(sha2::Sha256::digest(&public))[..16],
        "87e6e6bb6eedbac5"
    );
    let kept = vector(
        &public,
        SchemeId::Xmss,
        Authority::Held {
            secret: SecretBytes(seed.to_vec()),
            next_leaf: 0,
        },
    );
    let id = kept.id;
    let wallets = [kept];
    let signer = VectorSigner::from_record(&wallets, id).unwrap();
    assert_eq!(signer.scheme(), SchemeId::Xmss);
    assert_eq!(signer.key(), public);
    let digest = [15u8; 32];
    let signature = signer.sign_leaf(0, &digest).unwrap();
    assert_eq!(signature.len(), SchemeId::Xmss.signature_len());
    // The lowest leaf moves to the one after the leaf that signed.
    let next = xmss_update(1);
    verifies(SchemeId::Xmss, &public, &digest, &next, &signature);
    // Naming the same leaf again, or a later one than the next, is refused.
    let same = xmss_update(0);
    assert!(verify(
        SchemeId::Xmss,
        &stored_identity(SchemeId::Xmss, &public).unwrap(),
        &digest,
        &same,
        &signature
    )
    .is_err());
}

#[test]
fn a_falcon512_key_in_the_record_signs_with_a_0x39_header() {
    let (public, secret) = new_falcon512_authority();
    let kept = vector(
        &public,
        SchemeId::Falcon512,
        Authority::Held {
            secret: SecretBytes(secret),
            next_leaf: 0,
        },
    );
    let id = kept.id;
    let wallets = [kept];
    let signer = VectorSigner::from_record(&wallets, id).unwrap();
    assert_eq!(signer.scheme(), SchemeId::Falcon512);
    assert_eq!(signer.key(), public);
    let digest = [13u8; 32];
    let signature = signer.sign(&digest).unwrap();
    assert_eq!(signature.len(), SchemeId::Falcon512.signature_len());
    assert_eq!(signature[0], 0x39);
    verifies(SchemeId::Falcon512, &public, &digest, &[], &signature);
}

/// A wallet an earlier version made from this phrase, whose key it kept
/// written wrong: it could be funded, and signing never ended.
#[test]
fn a_falcon512_key_an_earlier_version_kept_wrong_signs_and_joins_its_account() {
    const PHRASE: &str =
        "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon able foil";
    let seed = phrase_seed(PHRASE, SchemeId::Falcon512, 0).unwrap();
    let (written, _) = falcon_rust::falcon512::keygen(seed.as_slice().try_into().unwrap());
    let mut kept =
        WalletRecord::vector_from_phrase("Quantum", SchemeId::Falcon512, PROGRAM_ID, PHRASE, false)
            .unwrap();
    let WalletKind::Programmatic {
        authority: Authority::Held { secret, .. },
        ..
    } = &mut kept.kind
    else {
        panic!("a held key");
    };
    assert_ne!(secret.0, written.to_bytes());
    secret.0 = written.to_bytes();

    let id = kept.id;
    let public = kept.kind.vector_settings().unwrap().key.to_vec();
    let mut data = VaultData {
        wallets: vec![kept],
        selected: None,
        seeds: Vec::new(),
    };
    let digest = [17u8; 32];
    let signs = |wallets: &[WalletRecord]| {
        let keys = local_vector_keys(wallets);
        assert_eq!(keys.len(), 1);
        let signature = keys[0].signer.sign(&digest).unwrap();
        verifies(SchemeId::Falcon512, &public, &digest, &[], &signature);
    };
    signs(&data.wallets);
    // The upgrade that groups wallets into accounts still knows it as the
    // key its words make.
    crate::wallets::seed_adopt::adopt_seeds(&mut data);
    assert_eq!(data.wallets[0].id, id);
    assert!(data.wallets[0].source.is_some());
    signs(&data.wallets);
}

#[test]
fn a_signature_verifies_only_over_its_digest_and_with_its_key() {
    let key = KeypairSigner::new_random();
    let public = key.pubkey().to_bytes();
    let signer = VectorSigner::Ed25519(KeypairSigner::from_seed(&key.seed_bytes()).unwrap());
    let digest = [3u8; 32];
    let signature = signer.sign(&digest).unwrap();
    assert_eq!(signature.len(), SchemeId::Ed25519.signature_len());
    verify(SchemeId::Ed25519, &public, &digest, &[], &signature).unwrap();

    let refused = Err(VectorError::DoesNotVerify { scheme: "Ed25519" });
    assert_eq!(
        verify(SchemeId::Ed25519, &public, &[4; 32], &[], &signature),
        refused
    );
    assert!(verify(SchemeId::Ed25519, &[7; 32], &digest, &[], &signature).is_err());
    assert!(matches!(
        verify(SchemeId::Ed25519, &public, &digest, &[], &signature[..63]),
        Err(VectorError::SignatureLength { .. })
    ));
}

#[test]
fn a_recovery_salt_is_pinned_and_is_the_same_whoever_makes_it() {
    let seed = [7u8; 32];
    let signer = VectorSigner::Xmss(Box::new(xmss_from_seed(&seed).unwrap()));
    let public = signer.key();
    let digest = [15u8; 32];
    let leaf = XMSS_LEAVES - 1;
    let salt = signer.recovery_salt(&seed, leaf, &digest).unwrap();
    // Changing how the salt is made changes this, and with it every
    // recovery signature: two builds would then sign one leaf twice.
    assert_eq!(
        hex::encode(salt),
        "d76d9efabaee58d27169f1649a52b3106cb3a7aa94"
    );
    // The same key made again makes the same salt, so the same signature.
    let again = VectorSigner::Xmss(Box::new(xmss_from_seed(&seed).unwrap()));
    assert_eq!(again.recovery_salt(&seed, leaf, &digest).unwrap(), salt);
    let signature = signer.sign_leaf_with_salt(leaf, &digest, &salt).unwrap();
    assert_eq!(
        again.sign_leaf_with_salt(leaf, &digest, &salt).unwrap(),
        signature
    );
    // The verifier takes the last leaf's signature; the app spends it only
    // on a move to another key.
    verifies(
        SchemeId::Xmss,
        &public,
        &digest,
        &xmss_update(XMSS_LEAVES),
        &signature,
    );
    // Another leaf, digest or key has a salt of its own.
    assert_ne!(
        signer.recovery_salt(&seed, leaf - 1, &digest).unwrap(),
        salt
    );
    assert_ne!(signer.recovery_salt(&seed, leaf, &[16; 32]).unwrap(), salt);
    assert_ne!(signer.recovery_salt(&[8; 32], leaf, &digest).unwrap(), salt);
    // A key that keeps no state has none.
    let plain = VectorSigner::Ed25519(KeypairSigner::new_random());
    assert!(plain.recovery_salt(&seed, 0, &digest).is_err());
}
