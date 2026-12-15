//! The transaction that closes a Vector account: what it holds, byte for
//! byte against the client crate's `prepare`, what it refuses, and that the
//! signing path signs it with the account's key into a signature the
//! verifier's own check accepts. That it lands is proven in `flow-tests`.

use super::vector_wrap::CLOSE_CU;
use super::*;
use crate::fixtures::{blockhash, pk, transfer};
use crate::keys::signer::KeypairSigner;
use crate::tx::builder::{compile_message, compile_v1};
use crate::tx::decode::TxBudget;
use crate::wallets::vector::{
    address, advance_message, new_held_key, parse_passthrough, read_advance, stored_identity,
    system_pda, valid_until, verify, xmss_from_seed, PassthroughSigner, SchemeId, VectorError,
    VectorKey, VectorSigner, AUTHORIZATION_SLOTS, NEVER_EXPIRES, PROGRAM_ID,
};
use solana_instruction::{AccountMeta, Instruction};

/// The nonce every account of these tests is at.
const NONCE: [u8; 32] = [4; 32];
/// The slot the cluster is at when the close is built.
const SLOT: u64 = 1_000;

/// A key held here and the account it controls.
struct Holder {
    scheme: SchemeId,
    key: Vec<u8>,
    secret: Vec<u8>,
    account: Pubkey,
    /// What its `Verify` names next: an XMSS key at leaf 1 (it signs with
    /// leaf 0), nothing for the others.
    next_key: Option<Vec<u8>>,
}

impl Holder {
    fn new(scheme: SchemeId) -> Self {
        let (key, secret) = new_held_key(scheme);
        let account = address(&PROGRAM_ID, scheme, &key).unwrap();
        let next_key = match scheme {
            SchemeId::Xmss => Some(xmss_keep(&key, 0).unwrap()),
            SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => None,
        };
        Self {
            scheme,
            key,
            secret,
            account,
            next_key,
        }
    }

    fn wrap(&self) -> VectorWrap {
        VectorWrap {
            account: self.account,
            scheme: self.scheme,
            key: self.key.clone(),
            nonce: NONCE,
            next_key: self.next_key.clone(),
        }
    }

    fn signer(&self) -> VectorSigner {
        let seed = || <[u8; 32]>::try_from(self.secret.as_slice()).unwrap();
        match self.scheme {
            SchemeId::Ed25519 => VectorSigner::Ed25519(KeypairSigner::from_seed(&seed()).unwrap()),
            SchemeId::Falcon512 => VectorSigner::Falcon512(Box::new(
                falcon_rust::falcon512::SecretKey::from_bytes(&self.secret).unwrap(),
            )),
            SchemeId::Xmss => VectorSigner::Xmss(Box::new(xmss_from_seed(&seed()).unwrap())),
            SchemeId::MlDsa44 => panic!("no test signer for ML-DSA-44"),
            SchemeId::Mayo2 => VectorSigner::Mayo2(Box::new(mayo2::keypair_from_seed(
                self.secret.as_slice().try_into().unwrap(),
            ))),
        }
    }

    fn context(&self) -> VectorContext {
        VectorContext {
            account: self.account,
            scheme: self.scheme,
            nonce: Some(NONCE),
            key: Some(self.key.clone()),
            leaf_floor: 0,
            cannot_sign: None,
        }
    }
}

/// What the client crate builds for the same close, compiled the same way:
/// `vector_signer::prepare` of the account's `Close`, which it runs as the
/// account.
fn built_by_vector_signer(holder: &Holder, receiver: &Pubkey, payer: &Pubkey) -> Vec<u8> {
    let key = holder.key.as_slice();
    let next = holder.next_key.clone().unwrap_or_default();
    let mut signer = match holder.scheme {
        SchemeId::Ed25519 => {
            vector_ed25519::signer(key.try_into().unwrap(), |_| Err("not here".into()))
        }
        SchemeId::Falcon512 => {
            vector_falcon512::signer(key.try_into().unwrap(), |_| Err("not here".into())).unwrap()
        }
        SchemeId::MlDsa44 => {
            vector_mldsa44::signer(key.try_into().unwrap(), |_| Err("not here".into()))
        }
        SchemeId::Mayo2 => {
            vector_mayo2::signer(key.try_into().unwrap(), |_| Err("not here".into()))
        }
        SchemeId::Xmss => vector_xmss::signer(
            key.try_into().unwrap(),
            next.as_slice().try_into().unwrap(),
            |_| Err("not here".into()),
        ),
    };
    let expiry = valid_until(SLOT, [holder.scheme]);
    let close = vector_signer::create_close_instruction(&holder.account, receiver);
    let prepared = vector_signer::prepare(
        &[signer.at(NONCE)],
        payer,
        &[close],
        &vector_signer::Options {
            valid_until: (expiry != NEVER_EXPIRES).then_some(expiry),
            ..vector_signer::Options::default()
        },
    )
    .unwrap();
    let message = prepared.message;
    let instructions = prepared
        .finish(&[vec![0; holder.scheme.signature_len()]])
        .unwrap();
    assert_eq!(
        advance_message(&instructions, payer, &[NONCE]).unwrap(),
        message
    );
    let limit = CLOSE_CU + holder.scheme.advance_cu() + PASSTHROUGH_CU;
    compile_message(
        payer,
        &instructions,
        blockhash(2),
        TxBudget::default().rebuilt_config(limit),
    )
    .unwrap()
    .wire
}

const SCHEMES: [SchemeId; 3] = [SchemeId::Ed25519, SchemeId::Falcon512, SchemeId::Xmss];

#[test]
fn a_close_is_what_the_client_crate_builds_signing_as_the_account() {
    for scheme in SCHEMES {
        let holder = Holder::new(scheme);
        let receiver = pk(9);
        let wire = wrap_close(&holder.wrap(), receiver, pk(1), blockhash(2), SLOT).unwrap();
        assert_eq!(
            wire,
            built_by_vector_signer(&holder, &receiver, &pk(1)),
            "{scheme:?}"
        );

        let tx = decode_v1_transaction(&wire).unwrap();
        let native = tx.native_instructions();
        assert_eq!(native.len(), 3, "{scheme:?}");
        assert_eq!(native[0].program_id, scheme.verifier());
        // Only the payer signs the transaction itself.
        assert_eq!(tx.signers.len(), 1);
        assert_eq!(tx.fee_payer(), Some(pk(1)));
        assert_eq!(vector_accounts(&tx), vec![holder.account]);
        // The Verify names the message at the account's nonce, and what the
        // account holds next.
        let read = read_advance(&native).unwrap();
        assert_eq!(
            read.named_message,
            advance_message(&native, &pk(1), &[NONCE]).unwrap()
        );
        assert_eq!(read.signers[0].next_key, holder.next_key, "{scheme:?}");
        // An Ed25519 or Falcon signature expires; a hash-based one never.
        let expected = if scheme.is_stateful() {
            NEVER_EXPIRES
        } else {
            SLOT + AUTHORIZATION_SLOTS
        };
        assert_eq!(read.valid_until, expected, "{scheme:?}");

        // The Passthrough runs as the account itself, and carries the
        // Close of that account to the receiver.
        let passthrough = parse_passthrough(&native[2]).unwrap();
        assert_eq!(
            passthrough.signers,
            vec![PassthroughSigner {
                account: holder.account,
                system: false,
            }]
        );
        assert_eq!(
            passthrough.instructions,
            vec![Instruction {
                program_id: PROGRAM_ID,
                accounts: vec![
                    AccountMeta::new(holder.account, true),
                    AccountMeta::new(receiver, false),
                ],
                data: vec![crate::wallets::vector::CLOSE_DISCRIMINATOR],
            }]
        );
        assert_eq!(
            tx.budget.compute_unit_limit,
            Some(CLOSE_CU + scheme.advance_cu() + PASSTHROUGH_CU)
        );
    }
}

#[test]
fn a_close_signed_here_verifies_with_the_accounts_key() {
    for scheme in SCHEMES {
        let holder = Holder::new(scheme);
        let wire = wrap_close(&holder.wrap(), pk(9), pk(1), blockhash(2), SLOT).unwrap();
        let known = [holder.context()];
        let ctx = AuthContext { vector: &known };

        // The account signs it now, over this digest.
        let digest = digests_to_sign(&wire, &[holder.account], &known)[&holder.account];
        let key = VectorKey {
            account: holder.account,
            signer: holder.signer(),
            leaf: scheme.is_stateful().then_some(0),
            salt: None,
            reserved_for: scheme.is_stateful().then_some(digest),
            next_key: None,
        };
        let signed = sign_vector_authorizations(&wire, &[key], &ctx).unwrap();
        assert_eq!(signed.signed, 1, "{scheme:?}");

        let after = decode_v1_transaction(&signed.wire).unwrap();
        let slot = authority_slots_in(&after, &ctx)[0];
        assert_eq!(
            (slot.signed, slot.verified),
            (true, Some(true)),
            "{scheme:?}"
        );

        // Checked again by the verifier's own code, off chain.
        let native = after.native_instructions();
        let read = read_advance(&native).unwrap();
        let message = advance_message(&native, &pk(1), &[NONCE]).unwrap();
        assert_eq!(read.named_message, message);
        let signer = &read.signers[0];
        verify(
            scheme,
            &stored_identity(scheme, &holder.key).unwrap(),
            &message,
            signer.next_key.as_deref().unwrap_or_default(),
            &signer.signature,
        )
        .unwrap_or_else(|err| panic!("{scheme:?}: {err}"));
    }
}

#[test]
fn a_close_refuses_a_payer_or_receiver_that_is_the_account() {
    let holder = Holder::new(SchemeId::Ed25519);
    let wrap = holder.wrap();
    let wallet = system_pda(&holder.account);
    let close = |receiver, payer| wrap_close(&wrap, receiver, payer, blockhash(2), SLOT);

    // Neither the account nor its address has a key to pay with.
    assert_eq!(
        close(pk(9), holder.account).unwrap_err(),
        WrapError::PayerCannotSign(holder.account)
    );
    assert_eq!(
        close(pk(9), wallet).unwrap_err(),
        WrapError::PayerCannotSign(wallet)
    );
    // The program refuses to close to the account, and its rent sent to the
    // wallet's address could not be moved again.
    assert_eq!(
        close(holder.account, pk(1)).unwrap_err(),
        WrapError::CloseToItself(holder.account)
    );
    assert_eq!(
        close(wallet, pk(1)).unwrap_err(),
        WrapError::CloseToItself(wallet)
    );

    // A hash-based account has to name what it holds next, as for any wrap.
    let xmss = Holder::new(SchemeId::Xmss);
    let mut bare = xmss.wrap();
    bare.next_key = None;
    assert!(matches!(
        wrap_close(&bare, pk(9), pk(1), blockhash(2), SLOT).unwrap_err(),
        WrapError::Vector(_)
    ));
    let mut key = holder.wrap();
    key.key.pop();
    assert!(matches!(
        wrap_close(&key, pk(9), pk(1), blockhash(2), SLOT).unwrap_err(),
        WrapError::Vector(VectorError::KeyLength { .. })
    ));
}

/// Only the app's own close runs as the account. A transaction from a site,
/// or pasted, that names the account itself as a signer is wrapped for the
/// wallet's address alone: a `Close` there stays outside any `Passthrough`
/// and needs a signature no key gives.
#[test]
fn a_close_from_elsewhere_is_never_wrapped_as_the_account() {
    let holder = Holder::new(SchemeId::Ed25519);
    let wallet = system_pda(&holder.account);
    let mut close = crate::wallets::vector::close(holder.scheme, &holder.key, &pk(9)).unwrap();
    close.accounts[0].is_signer = true;
    let decoded = |instructions: Vec<Instruction>| {
        let wire = compile_v1(pk(1), instructions, None, Some(blockhash(1)))
            .unwrap()
            .wire;
        decode_v1_transaction(&wire).unwrap()
    };
    let wraps = [holder.wrap()];

    // On its own: nothing names the wallet's address, so nothing is wrapped.
    let alone = decoded(vec![close.clone()]);
    assert_eq!(
        wrap_for_vector(&alone, &wraps, pk(1), blockhash(2), SLOT).unwrap_err(),
        WrapError::NothingToWrap
    );

    // Beside a transfer from the wallet's address: the transfer runs as the
    // address, and the Close stays at the top level, signed for by the
    // account, which no key can do.
    let beside = decoded(vec![transfer(wallet, pk(5), 1), close.clone()]);
    let wire = wrap_for_vector(&beside, &wraps, pk(1), blockhash(2), SLOT).unwrap();
    let tx = decode_v1_transaction(&wire).unwrap();
    let native = tx.native_instructions();
    for instruction in &native {
        if let Ok(passthrough) = parse_passthrough(instruction) {
            assert!(passthrough.signers.iter().all(|signer| signer.system));
            assert!(!passthrough.instructions.contains(&close));
        }
    }
    assert_eq!(native.last().unwrap().program_id, PROGRAM_ID);
    assert!(tx.signers.iter().any(|slot| slot.pubkey == holder.account));

    // Any other instruction naming the account as signer is the same.
    let mut withdraw =
        crate::wallets::vector::withdraw(holder.scheme, &holder.key, &pk(9), 1).unwrap();
    withdraw.accounts[0].is_signer = true;
    assert_eq!(
        wrap_for_vector(&decoded(vec![withdraw]), &wraps, pk(1), blockhash(2), SLOT).unwrap_err(),
        WrapError::NothingToWrap
    );
}
