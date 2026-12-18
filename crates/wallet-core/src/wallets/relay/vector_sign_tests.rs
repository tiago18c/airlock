//! What a key of this device signs in an advance: hash-based keys last,
//! only as the account's current key, an XMSS key only with the leaf the
//! transaction names, and never a rotation to a key this device did not
//! make.

use super::*;
use crate::fixtures::{blockhash, pk, transfer};
use crate::keys::signer::KeypairSigner;
use crate::tx::builder::compile_v1;
use crate::wallets::vector::{
    address, commitment, xmss_from_seed, SchemeId, VectorError, VectorKey, VectorSigner, PROGRAM_ID,
};
use solana_instruction::Instruction;

/// A key of this device and the account it controls.
struct Holder {
    scheme: SchemeId,
    /// The key the account was created with, and signs with now.
    key: Vec<u8>,
    account: Pubkey,
    seed: [u8; 32],
}

impl Holder {
    fn ed25519() -> Self {
        let signer = KeypairSigner::new_random();
        Self::of(SchemeId::Ed25519, signer.seed_bytes())
    }

    fn of(scheme: SchemeId, seed: [u8; 32]) -> Self {
        let key = Self::signer_of(scheme, &seed).key();
        let account = address(&PROGRAM_ID, scheme, &key).unwrap();
        Self {
            scheme,
            key,
            account,
            seed,
        }
    }

    fn signer_of(scheme: SchemeId, seed: &[u8; 32]) -> VectorSigner {
        match scheme {
            SchemeId::Ed25519 => VectorSigner::Ed25519(KeypairSigner::from_seed(seed).unwrap()),
            SchemeId::Xmss => VectorSigner::Xmss(Box::new(xmss_from_seed(seed).unwrap())),
            other => panic!("no test signer for {other:?}"),
        }
    }

    /// The wrap for this account, at nonce 1. An XMSS account's carries
    /// leaf 1 as the lowest to sign next, which has it sign with leaf 0.
    fn wrap(&self) -> VectorWrap {
        let update = match self.scheme {
            SchemeId::Xmss => Some(xmss_keep(0).unwrap()),
            _ => None,
        };
        VectorWrap {
            account: self.account,
            scheme: self.scheme,
            nonce: [1; 32],
            update,
        }
    }

    /// The key, with what a hash-based one signs with recorded.
    fn signer(&self, next_key: Option<Vec<u8>>) -> VectorKey {
        VectorKey {
            account: self.account,
            signer: Self::signer_of(self.scheme, &self.seed),
            leaf: self.scheme.is_stateful().then_some(0),
            salt: None,
            reserved_for: None,
            next_key,
        }
    }

    fn context(&self, nonce: u8) -> VectorContext {
        VectorContext {
            account: self.account,
            scheme: self.scheme,
            nonce: Some([nonce; 32]),
            key: Some(self.key.clone()),
            leaf_floor: 0,
            cannot_sign: None,
        }
    }
}

/// The key a hash-based account rotates into.
fn next_key(seed: u8) -> Vec<u8> {
    xmss_from_seed(&[seed; 32])
        .unwrap()
        .verifying_key()
        .to_bytes()
        .to_vec()
}

fn wrapped(wraps: &[VectorWrap], instructions: Vec<Instruction>) -> Vec<u8> {
    let site = compile_v1(pk(1), instructions, None, Some(blockhash(1)))
        .unwrap()
        .wire;
    let site = decode_v1_transaction(&site).unwrap();
    wrap_for_vector(&site, wraps, pk(1), blockhash(2), 1_000).unwrap()
}

#[test]
fn a_hash_based_key_waits_until_every_other_account_has_signed() {
    let plain = Holder::ed25519();
    let xmss = Holder::of(SchemeId::Xmss, [3; 32]);
    let wire = wrapped(
        &[plain.wrap(), xmss.wrap()],
        vec![
            transfer(crate::wallets::vector::system_pda(&plain.account), pk(5), 1),
            transfer(crate::wallets::vector::system_pda(&xmss.account), pk(6), 2),
        ],
    );
    let known = [plain.context(1), xmss.context(1)];
    let ctx = AuthContext { vector: &known };

    // The Ed25519 account signs on another device, and has not yet.
    let held = sign_vector_authorizations(&wire, &[xmss.signer(None)], &ctx).unwrap();
    assert_eq!(held.signed, 0);
    assert!(digests_to_sign(&wire, &[xmss.account], &known).is_empty());

    let first = sign_vector_authorizations(&wire, &[plain.signer(None)], &ctx).unwrap();
    assert_eq!(first.signed, 1);
    assert_eq!(
        digests_to_sign(&first.wire, &[xmss.account], &known)
            .keys()
            .collect::<Vec<_>>(),
        vec![&xmss.account]
    );
    let last = sign_vector_authorizations(&first.wire, &[xmss.signer(None)], &ctx).unwrap();
    assert_eq!(last.signed, 1);

    // Both on this device: one press signs both.
    let both =
        sign_vector_authorizations(&wire, &[plain.signer(None), xmss.signer(None)], &ctx).unwrap();
    assert_eq!(both.signed, 2);
}

#[test]
fn only_accounts_that_sign_now_have_a_digest() {
    let plain = Holder::ed25519();
    let other = Holder::ed25519();
    let wire = wrapped(
        &[plain.wrap()],
        vec![transfer(
            crate::wallets::vector::system_pda(&plain.account),
            pk(5),
            1,
        )],
    );
    let known = [plain.context(1)];
    // A key for an account the transaction does not list.
    assert!(digests_to_sign(&wire, &[other.account], &known).is_empty());
    // Not a v1 transaction this app could have wrapped.
    assert!(digests_to_sign(&[1, 2, 3], &[plain.account], &known).is_empty());
    let signed = sign_vector_authorizations(
        &wire,
        &[plain.signer(None)],
        &AuthContext { vector: &known },
    )
    .unwrap();
    assert_eq!(digests_to_sign(&wire, &[plain.account], &known).len(), 1);
    // Its place is filled.
    assert!(digests_to_sign(&signed.wire, &[plain.account], &known).is_empty());
}

#[test]
fn a_hash_based_key_signs_only_as_the_key_the_account_holds_now() {
    let xmss = Holder::of(SchemeId::Xmss, [7; 32]);
    let wire = wrapped(
        &[xmss.wrap()],
        vec![transfer(
            crate::wallets::vector::system_pda(&xmss.account),
            pk(5),
            1,
        )],
    );
    // The account rotated: it holds another key than this device's.
    let mut moved = xmss.context(1);
    moved.key = Some(next_key(8));
    let known = [moved];
    assert_eq!(
        sign_vector_authorizations(&wire, &[xmss.signer(None)], &AuthContext { vector: &known })
            .unwrap_err(),
        SignError::from(VectorError::NotCurrentKey(xmss.account))
    );
}

#[test]
fn a_hash_based_key_with_nothing_recorded_does_not_sign() {
    let xmss = Holder::of(SchemeId::Xmss, [9; 32]);
    let wire = wrapped(
        &[xmss.wrap()],
        vec![transfer(
            crate::wallets::vector::system_pda(&xmss.account),
            pk(5),
            1,
        )],
    );
    let known = [xmss.context(1)];
    let mut key = xmss.signer(None);
    key.leaf = None;
    assert_eq!(
        sign_vector_authorizations(&wire, &[key], &AuthContext { vector: &known }).unwrap_err(),
        SignError::from(VectorError::NotReserved(xmss.account))
    );
}

#[test]
fn a_hash_based_key_signs_only_the_digest_it_was_recorded_for() {
    let scheme = SchemeId::Xmss;
    let holder = Holder::of(scheme, [9; 32]);
    let wire = wrapped(
        &[holder.wrap()],
        vec![transfer(
            crate::wallets::vector::system_pda(&holder.account),
            pk(5),
            1,
        )],
    );
    let known = [holder.context(1)];
    let digest = digests_to_sign(&wire, &[holder.account], &known)[&holder.account];
    let ctx = AuthContext { vector: &known };

    // Recorded for another transaction: refused.
    let mut key = holder.signer(None);
    key.reserved_for = Some([0xee; 32]);
    assert_eq!(
        sign_vector_authorizations(&wire, &[key], &ctx).unwrap_err(),
        SignError::from(VectorError::NotReserved(holder.account)),
        "{scheme:?}"
    );
    // Recorded for this one: signed.
    let mut key = holder.signer(None);
    key.reserved_for = Some(digest);
    assert_eq!(
        sign_vector_authorizations(&wire, &[key], &ctx)
            .unwrap()
            .signed,
        1,
        "{scheme:?}"
    );
}

#[test]
fn an_xmss_key_signs_with_the_leaf_the_transaction_names_and_no_other() {
    let xmss = Holder::of(SchemeId::Xmss, [10; 32]);
    let mut wrap = xmss.wrap();
    wrap.update = Some(xmss_keep(5).unwrap());
    let wire = wrapped(
        &[wrap],
        vec![transfer(
            crate::wallets::vector::system_pda(&xmss.account),
            pk(5),
            1,
        )],
    );
    let known = [xmss.context(1)];
    let ctx = AuthContext { vector: &known };
    let to_sign = &to_sign_now(&wire, &[xmss.account], &known)[&xmss.account];
    assert_eq!(xmss_leaf_named(&to_sign.update), Some(5));
    assert_eq!(to_sign.migrates_to, None);

    // A leaf reserved other than the one named is not signed with.
    let mut key = xmss.signer(None);
    key.leaf = Some(4);
    assert_eq!(
        sign_vector_authorizations(&wire, &[key], &ctx).unwrap_err(),
        SignError::from(VectorError::NotReserved(xmss.account))
    );
    let mut key = xmss.signer(None);
    key.leaf = Some(5);
    let signed = sign_vector_authorizations(&wire, &[key], &ctx).unwrap();
    assert_eq!(signed.signed, 1);
    let after = decode_v1_transaction(&signed.wire).unwrap();
    assert_eq!(authority_slots_in(&after, &ctx)[0].verified, Some(true));
}

/// A `Migrate` the transaction runs as an XMSS account, to another XMSS
/// key, is signed only when that key is the one this device made for it.
/// One to a key of another scheme is the person's to approve, and an
/// update that names no leaf is never signed.
#[test]
fn an_xmss_key_moves_only_to_the_xmss_key_this_device_made() {
    let xmss = Holder::of(SchemeId::Xmss, [11; 32]);
    let theirs = next_key(12);
    let known = [xmss.context(1)];
    let ctx = AuthContext { vector: &known };
    let migrating = |scheme: SchemeId, key: &[u8]| {
        wrap_migrate(&xmss.wrap(), scheme, key, pk(1), blockhash(2), 1_000).unwrap()
    };
    let wire = migrating(SchemeId::Xmss, &theirs);
    let to_sign = &to_sign_now(&wire, &[xmss.account], &known)[&xmss.account];
    assert_eq!(
        to_sign.migrates_to,
        Some((
            SchemeId::Xmss.verifier(),
            commitment(SchemeId::Xmss, &theirs).unwrap().to_vec()
        ))
    );
    let mine = next_key(13);
    assert_eq!(
        sign_vector_authorizations(&wire, &[xmss.signer(Some(mine))], &ctx).unwrap_err(),
        SignError::from(VectorError::RotatesElsewhere(xmss.account))
    );
    // No next key made here: not signed either.
    assert_eq!(
        sign_vector_authorizations(&wire, &[xmss.signer(None)], &ctx).unwrap_err(),
        SignError::from(VectorError::RotatesElsewhere(xmss.account))
    );
    let signed =
        sign_vector_authorizations(&wire, &[xmss.signer(Some(theirs.clone()))], &ctx).unwrap();
    assert_eq!(signed.signed, 1);
    let after = decode_v1_transaction(&signed.wire).unwrap();
    assert_eq!(authority_slots_in(&after, &ctx)[0].verified, Some(true));

    // To an Ed25519 key: the review says it replaces the key, and it signs.
    let ed = Holder::ed25519();
    let wire = migrating(SchemeId::Ed25519, &ed.key);
    assert_eq!(
        sign_vector_authorizations(&wire, &[xmss.signer(None)], &ctx)
            .unwrap()
            .signed,
        1
    );

    // An update of leaf 0: no leaf comes before it to sign with.
    let mut wrap = xmss.wrap();
    wrap.update = Some(0u32.to_le_bytes().to_vec());
    let wire = wrapped(
        &[wrap],
        vec![transfer(
            crate::wallets::vector::system_pda(&xmss.account),
            pk(5),
            1,
        )],
    );
    assert_eq!(
        sign_vector_authorizations(&wire, &[xmss.signer(None)], &ctx).unwrap_err(),
        SignError::from(VectorError::BadNextKey { scheme: "XMSS" })
    );
}

#[test]
fn a_key_of_another_scheme_than_the_verify_does_not_sign() {
    let plain = Holder::ed25519();
    let wire = wrapped(
        &[plain.wrap()],
        vec![transfer(
            crate::wallets::vector::system_pda(&plain.account),
            pk(5),
            1,
        )],
    );
    let known = [plain.context(1)];
    let mut key = Holder::of(SchemeId::Xmss, [14; 32]).signer(None);
    key.account = plain.account;
    assert_eq!(
        sign_vector_authorizations(&wire, &[key], &AuthContext { vector: &known }).unwrap_err(),
        SignError::from(VectorError::AdvanceMismatch)
    );
}

/// An account the chain says the program's `Migrate` moved, to another
/// scheme or to another Ed25519 key, is not signed for: the wrap was built
/// for the account as it was, and nothing this key signs can land for it.
#[test]
fn an_account_the_chain_says_was_moved_is_not_signed_for() {
    let plain = Holder::ed25519();
    let wire = wrapped(
        &[plain.wrap()],
        vec![transfer(
            crate::wallets::vector::system_pda(&plain.account),
            pk(5),
            1,
        )],
    );
    let signs = |known: VectorContext| {
        let known = [known];
        sign_vector_authorizations(
            &wire,
            &[plain.signer(None)],
            &AuthContext { vector: &known },
        )
    };
    assert_eq!(signs(plain.context(1)).unwrap().signed, 1);

    // Now XMSS, at the same nonce.
    let mut now_xmss = plain.context(1);
    now_xmss.scheme = SchemeId::Xmss;
    now_xmss.key = Some(next_key(9));
    assert!(matches!(
        signs(now_xmss),
        Err(SignError::Vector(VectorError::Migrated {
            was: "Ed25519",
            article: "an",
            now: "XMSS"
        }))
    ));

    // Another Ed25519 key, which an Ed25519 account never takes but by a
    // move.
    let mut other_key = plain.context(1);
    other_key.key = Some(Holder::ed25519().key);
    assert!(matches!(
        signs(other_key),
        Err(SignError::Vector(VectorError::Migrated {
            was: "Ed25519",
            article: "an",
            now: "Ed25519"
        }))
    ));

    // A context with no key, as one rebuilt from a note: only its scheme
    // is checked.
    let mut no_key = plain.context(1);
    no_key.key = None;
    assert_eq!(signs(no_key).unwrap().signed, 1);
}

/// What the chain was read to say of an account refuses every key of it,
/// XMSS's too, before a nonce is asked for: moved to a verifier this build
/// does not know (with no nonce), or still being created.
#[test]
fn what_the_chain_takes_no_signature_for_is_refused_for_every_scheme() {
    for holder in [Holder::ed25519(), Holder::of(SchemeId::Xmss, [14; 32])] {
        let scheme = holder.signer(None).signer.scheme();
        let wire = wrapped(
            &[holder.wrap()],
            vec![transfer(
                crate::wallets::vector::system_pda(&holder.account),
                pk(5),
                1,
            )],
        );
        let signs = |why: CannotSign| {
            let mut known = holder.context(1);
            known.nonce = None;
            known.cannot_sign = Some(why);
            sign_vector_authorizations(
                &wire,
                &[holder.signer(None)],
                &AuthContext { vector: &[known] },
            )
        };
        assert_eq!(
            signs(CannotSign::Moved { now: None }).unwrap_err(),
            SignError::from(VectorError::Migrated {
                was: scheme.label(),
                article: scheme.article(),
                now: "one this build does not know",
            }),
            "{scheme:?}"
        );
        assert_eq!(
            signs(CannotSign::Unfinished).unwrap_err(),
            SignError::from(VectorError::Unfinished),
            "{scheme:?}"
        );
    }
}
