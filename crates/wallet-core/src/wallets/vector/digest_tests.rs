//! The message of a transaction, an advance read back from one, and the
//! writes the runtime would demote. Held to the client crate's `prepare`
//! and to the core repository's published vectors (`fixtures/vectors.json`
//! at the pinned revision, copied here as `vectors.json`): one advance
//! signed by every scheme the core's tests sign with, Ed25519 over a nonce
//! account, with a `Passthrough` and an expiry. The signers of schemes the
//! app does not sign with (secp256k1 and EIP-191, at verifier addresses of
//! the tests' own) count in the message and are otherwise passed over. The
//! fixture's Winternitz signer names a next key, whose length only its
//! scheme gives, so the app reads the advance without it. Whether a
//! transaction signed over the message lands is proven in `flow-tests`.

use super::*;
use crate::fixtures::pk;
use crate::ids::SYSTEM_PROGRAM_ID;
use crate::keys::{KeypairSigner, WalletSigner};
use crate::tx::{compile_v1_budget, decode_v1_transaction, ComputeBudgetSpec};
use agave_reserved_account_keys::ReservedAccountKeys;
use serde_json::Value;
use solana_hash::Hash;
use solana_instruction::{AccountMeta, Instruction};
use solana_sdk_ids::{bpf_loader_upgradeable, sysvar};
use std::str::FromStr;

/// The Winternitz verifier of the core's tests. The fixture signs with it;
/// this app does not have the scheme.
const WINTERNITZ_VERIFIER: Pubkey =
    Pubkey::from_str_const("9hvXnkBzR3WgFzx5BhVR4NDhKwHRtFR2EK1UjcdJorv");

/// The fork's vectors.
pub(super) struct Fixture(pub Value);

impl Fixture {
    pub fn load() -> Self {
        Self(serde_json::from_str(include_str!("vectors.json")).unwrap())
    }

    pub fn hex(value: &Value) -> Vec<u8> {
        hex::decode(value.as_str().unwrap()).unwrap()
    }

    pub fn key(value: &Value) -> Pubkey {
        Pubkey::from_str(value.as_str().unwrap()).unwrap()
    }

    fn instruction(value: &Value) -> Instruction {
        Instruction {
            program_id: Self::key(&value["programId"]),
            accounts: value["keys"]
                .as_array()
                .unwrap()
                .iter()
                .map(|meta| AccountMeta {
                    pubkey: Self::key(&meta["pubkey"]),
                    is_signer: meta["isSigner"].as_bool().unwrap(),
                    is_writable: meta["isWritable"].as_bool().unwrap(),
                })
                .collect(),
            data: Self::hex(&value["data"]),
        }
    }

    /// The transaction: every `Verify`, the `Advance`, the `Passthrough`.
    pub fn instructions(&self) -> Vec<Instruction> {
        let mut instructions: Vec<Instruction> = self.0["verifies"]
            .as_array()
            .unwrap()
            .iter()
            .map(Self::instruction)
            .collect();
        instructions.push(Self::instruction(&self.0["advance"]));
        instructions.push(Self::instruction(&self.0["passthrough"]));
        instructions
    }

    pub fn signers(&self) -> &[Value] {
        self.0["signers"].as_array().unwrap()
    }

    pub fn message(&self) -> [u8; 32] {
        Self::hex(&self.0["message"]).try_into().unwrap()
    }

    pub fn fee_payer(&self) -> Pubkey {
        Self::key(&self.0["feePayer"])
    }

    /// What each signer signs over, in order.
    pub fn nonces(&self) -> Vec<[u8; 32]> {
        self.signers()
            .iter()
            .map(|signer| Self::hex(&signer["signedOver"]).try_into().unwrap())
            .collect()
    }

    /// The fixture without the signer of `verifier`: its `Verify`, its
    /// account in the `Advance` and its entry. Its message is no longer the
    /// one published.
    fn without(&self, verifier: &Pubkey) -> Self {
        let mut value = self.0.clone();
        let signers = value["signers"].as_array_mut().unwrap();
        let at = signers
            .iter()
            .position(|signer| Self::key(&signer["verifier"]) == *verifier)
            .unwrap();
        let vector = signers.remove(at)["vector"].clone();
        value["verifies"]
            .as_array_mut()
            .unwrap()
            .retain(|verify| Self::key(&verify["programId"]) != *verifier);
        value["advance"]["keys"]
            .as_array_mut()
            .unwrap()
            .retain(|meta| meta["pubkey"] != vector);
        Self(value)
    }

    /// The message the client crate's `prepare` makes of the fixture's
    /// signers, any verifier's, with `fee_payer` paying: the published one,
    /// for all of them.
    fn client_message(&self, fee_payer: &Pubkey) -> [u8; 32] {
        let mut signers: Vec<vector_signer::VectorSigner> = self
            .signers()
            .iter()
            .map(|signer| {
                vector_signer::VectorSigner::new(
                    Self::key(&signer["verifier"]),
                    &Self::hex(&signer["identity"]),
                    |_| Err("not here".into()),
                )
                .with_next_key(&Self::hex(&signer["nextKey"]))
            })
            .collect();
        let nonce_account = (
            Self::key(&self.0["nonceAccount"]),
            Self::hex(&self.0["nonceAccountNonce"]).try_into().unwrap(),
        );
        let approvals: Vec<_> = signers
            .iter_mut()
            .zip(self.signers())
            .enumerate()
            .map(|(at, (signer, entry))| vector_signer::Approval {
                nonce: Self::hex(&entry["nonce"]).try_into().unwrap(),
                // Ed25519, the first, signs over the nonce account.
                nonce_account: (at == 0).then_some(nonce_account),
                signer,
            })
            .collect();
        let inner = parse_passthrough(&Self::instruction(&self.0["passthrough"]))
            .unwrap()
            .instructions;
        vector_signer::prepare(
            &approvals,
            fee_payer,
            &inner,
            &vector_signer::Options {
                valid_until: Some(self.0["validUntil"].as_str().unwrap().parse().unwrap()),
                ..vector_signer::Options::default()
            },
        )
        .unwrap()
        .message
    }

    /// Each signer of a scheme this app has, with its scheme, the identity
    /// its account stores, and the rest of its entry. The fixture gives what
    /// each account was created with: ML-DSA-44's stores its expansion too.
    pub fn known(&self) -> Vec<(SchemeId, Vec<u8>, &Value)> {
        self.signers()
            .iter()
            .filter_map(|signer| {
                let scheme = SchemeId::from_verifier(&Self::key(&signer["verifier"]))?;
                let initial = Self::hex(&signer["identity"]);
                let identity = match scheme {
                    SchemeId::MlDsa44 | SchemeId::Mayo2 => {
                        stored_identity(scheme, &initial).unwrap()
                    }
                    SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::Xmss => initial,
                };
                Some((scheme, identity, signer))
            })
            .collect()
    }
}

/// The schemes the core repository's vectors sign with: every one of this
/// app's but MAYO-2.
const IN_THE_VECTORS: [SchemeId; 4] = [
    SchemeId::Ed25519,
    SchemeId::Falcon512,
    SchemeId::MlDsa44,
    SchemeId::Xmss,
];

#[test]
fn the_message_of_the_forks_vectors_is_the_one_they_publish() {
    let fixture = Fixture::load();
    // The client crate makes the published message of every signer.
    assert_eq!(
        fixture.client_message(&fixture.fee_payer()),
        fixture.message()
    );
    // This app does not: the Winternitz `Verify` names a next key whose
    // length only its scheme gives.
    assert_eq!(
        advance_message(
            &fixture.instructions(),
            &fixture.fee_payer(),
            &fixture.nonces()
        ),
        Err(VectorError::UnknownVerifier(WINTERNITZ_VERIFIER))
    );
    // Without it, the app's message is the client crate's, secp256k1 and
    // EIP-191 counted.
    let readable = fixture.without(&WINTERNITZ_VERIFIER);
    let instructions = readable.instructions();
    let fee_payer = readable.fee_payer();
    let message = advance_message(&instructions, &fee_payer, &readable.nonces()).unwrap();
    assert_eq!(message, readable.client_message(&fee_payer));
    // The fee payer is the withdrawal's receiver, so its flags are in it.
    let other = advance_message(&instructions, &pk(1), &readable.nonces()).unwrap();
    assert_eq!(other, readable.client_message(&pk(1)));
    assert_ne!(other, message);
    // The Ed25519 signer signs over its nonce account, as the fixture says.
    assert_eq!(
        signed_nonce(
            &Fixture::hex(&fixture.0["nonceAccountNonce"])
                .try_into()
                .unwrap(),
            &Fixture::hex(&fixture.signers()[0]["nonce"])
                .try_into()
                .unwrap()
        ),
        fixture.nonces()[0]
    );
}

#[test]
fn the_forks_vectors_read_back_into_their_signers() {
    let fixture = Fixture::load().without(&WINTERNITZ_VERIFIER);
    let read = read_advance(&fixture.instructions()).unwrap();
    assert_eq!(read.index, 6);
    assert_eq!(read.verifies(), 0..6);
    assert_eq!(read.valid_until, 1_234_567);
    assert_eq!(read.named_message, fixture.message());
    assert_eq!(read.signers.len(), 6);
    for (signer, published) in read.signers.iter().zip(fixture.signers()) {
        assert_eq!(signer.account, Fixture::key(&published["vector"]));
        assert_eq!(signer.verifier, Fixture::key(&published["verifier"]));
        assert_eq!(signer.scheme, SchemeId::from_verifier(&signer.verifier));
        assert_eq!(signer.signature, Fixture::hex(&published["signature"]));
        let next_key = Fixture::hex(&published["nextKey"]);
        assert_eq!(signer.next_key, (!next_key.is_empty()).then_some(next_key));
        assert!(signer.signed());
    }
    // Ed25519 signs over a nonce account, listed right after it.
    assert_eq!(
        read.signers[0].nonce_account,
        Some(Fixture::key(&fixture.0["nonceAccount"]))
    );
    assert!(read.signers[1..]
        .iter()
        .all(|signer| signer.nonce_account.is_none()));
    // secp256k1 and EIP-191 are the fork's, not this app's. The core's
    // vectors have no MAYO-2 signer: its verifier is a repository of its
    // own, and `verify_tests` and the flow tests check it.
    let known: Vec<_> = read
        .signers
        .iter()
        .filter_map(|signer| signer.scheme)
        .collect();
    assert_eq!(known, IN_THE_VECTORS.to_vec());
    assert_eq!(
        read.accounts(),
        advance_accounts(&fixture.instructions()).unwrap()
    );
}

#[test]
fn every_signature_of_the_forks_vectors_verifies_by_its_verifiers_code() {
    let fixture = Fixture::load();
    let message = fixture.message();
    let known = fixture.known();
    assert_eq!(known.len(), IN_THE_VECTORS.len());
    for (scheme, identity, signer) in known {
        let next_key = Fixture::hex(&signer["nextKey"]);
        let signature = Fixture::hex(&signer["signature"]);
        let initial = Fixture::hex(&signer["identity"]);
        assert_eq!(
            address_of_initial_key(&PROGRAM_ID, scheme, &initial).unwrap(),
            Fixture::key(&signer["vector"]),
            "{scheme:?}"
        );
        assert_eq!(
            seed(scheme, &initial).to_vec(),
            Fixture::hex(&signer["seed"])
        );
        assert_eq!(
            system_pda(&Fixture::key(&signer["vector"])),
            Fixture::key(&signer["systemPda"])
        );
        verify(scheme, &identity, &message, &next_key, &signature).unwrap();

        // Over another message, it does not.
        assert_eq!(
            verify(scheme, &identity, &[1; 32], &next_key, &signature),
            Err(VectorError::DoesNotVerify {
                scheme: scheme.label()
            }),
            "{scheme:?}"
        );
    }
}

#[test]
fn a_hash_based_verifier_holds_the_next_key_to_its_rules() {
    let fixture = Fixture::load();
    let message = fixture.message();
    for (scheme, identity, signer) in fixture.known() {
        let signature = Fixture::hex(&signer["signature"]);
        let next_key = Fixture::hex(&signer["nextKey"]);
        match scheme {
            SchemeId::Xmss => {
                // Leaf 5 signed, and the account keeps the key at leaf 6.
                let (key, floor) = split_xmss(&identity).unwrap();
                assert_eq!(floor, 0);
                assert_eq!(next_key, xmss_next_key(key, 6).unwrap());
                // An account past leaf 5 refuses it.
                let past = xmss_next_key(key, 6).unwrap();
                assert_eq!(
                    verify(scheme, &past, &message, &next_key, &signature),
                    Err(VectorError::LeafUsed)
                );
                let at_five = xmss_next_key(key, 5).unwrap();
                verify(scheme, &at_five, &message, &next_key, &signature).unwrap();
            }
            SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => {
                assert_eq!(
                    verify(scheme, &identity, &message, &[1; 41], &signature),
                    Err(VectorError::KeepsItsKey {
                        scheme: scheme.label()
                    })
                );
            }
        }
    }
}

fn transfer(from: Pubkey, to: Pubkey) -> Instruction {
    Instruction {
        program_id: SYSTEM_PROGRAM_ID,
        accounts: vec![AccountMeta::new(from, true), AccountMeta::new(to, false)],
        data: vec![2, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0, 0],
    }
}

/// The `valid_until` of the advances these tests build.
const VALID_UNTIL: u64 = 777_000;

/// A transfer out of the account of `key`, wrapped for it, with a zeroed
/// signature on the pending message: what the app would hand its
/// authority to sign.
fn wrapped(key: &[u8], payer: Pubkey) -> Vec<Instruction> {
    let scheme = SchemeId::Ed25519;
    let account = address(&PROGRAM_ID, scheme, key).unwrap();
    let mut instructions = vec![transfer(payer, pk(8))];
    instructions.extend(
        advance(
            &PENDING_MESSAGE,
            VALID_UNTIL,
            &[AdvanceEntry {
                scheme,
                account: crate::wallets::vector::address(
                    &crate::wallets::vector::PROGRAM_ID,
                    scheme,
                    key,
                )
                .unwrap(),
                next_key: &[],
                signature: &[0; 64],
            }],
        )
        .unwrap(),
    );
    instructions
        .push(passthrough(scheme, key, &[withdraw(scheme, key, &pk(9), 5).unwrap()]).unwrap());
    instructions.push(transfer(payer, account));
    instructions
}

#[test]
fn a_signature_over_the_message_of_a_decoded_transaction_verifies() {
    let authority = KeypairSigner::new_random();
    let key = authority.pubkey().to_bytes();
    let payer = pk(1);
    let nonce = [6u8; 32];
    let mut instructions = wrapped(&key, payer);
    let message = advance_message(&instructions, &payer, &[nonce]).unwrap();
    name_message(&mut instructions, &message).unwrap();

    // What another device has: the transaction's bytes.
    let compiled = compile_v1_budget(
        payer,
        instructions.clone(),
        None,
        Some(Hash::new_from_array([3; 32])),
        ComputeBudgetSpec::default(),
    )
    .unwrap();
    let decoded = decode_v1_transaction(&compiled.wire).unwrap();
    let native = decoded.native_instructions();
    assert_eq!(advance_message(&native, &payer, &[nonce]).unwrap(), message);
    assert_eq!(read_advance(&native).unwrap().named_message, message);

    let signature = authority
        .try_sign_message(&signed_message(&message))
        .unwrap();
    // Our check agrees, and a bare message is no signature.
    verify(SchemeId::Ed25519, &key, &message, &[], signature.as_ref()).unwrap();
    let bare = authority.try_sign_message(&message).unwrap();
    assert!(verify(SchemeId::Ed25519, &key, &message, &[], bare.as_ref()).is_err());
}

#[test]
fn the_message_changes_with_any_instruction_nonce_or_next_key_and_not_with_the_signatures() {
    let key = [7u8; 32];
    let payer = pk(1);
    let nonce = [6u8; 32];
    let instructions = wrapped(&key, payer);
    let message = advance_message(&instructions, &payer, &[nonce]).unwrap();

    // Not the signature, nor the message the Verify names.
    let mut signed = instructions.clone();
    signed[1].data[1..].fill(9);
    name_message(&mut signed, &[4; 32]).unwrap();
    assert_eq!(advance_message(&signed, &payer, &[nonce]).unwrap(), message);

    // Every signature covers the expiry.
    let mut later = instructions.clone();
    later[2].data[1] ^= 1;
    assert_ne!(advance_message(&later, &payer, &[nonce]).unwrap(), message);

    let mut changed = instructions.clone();
    changed[4].data[4] = 2;
    assert_ne!(
        advance_message(&changed, &payer, &[nonce]).unwrap(),
        message
    );
    assert_ne!(
        advance_message(&instructions, &payer, &[[5; 32]]).unwrap(),
        message
    );
    // A payer no instruction names is not in the message. One that an
    // instruction names is, as a signer.
    assert_eq!(
        advance_message(&instructions, &pk(2), &[nonce]).unwrap(),
        message
    );
    assert_ne!(
        advance_message(&instructions, &pk(9), &[nonce]).unwrap(),
        message
    );
}

#[test]
fn a_message_is_made_only_for_the_advance_the_transaction_holds() {
    let key = [7u8; 32];
    let payer = pk(1);
    let nonce = [[6u8; 32]];
    let instructions = wrapped(&key, payer);

    assert_eq!(
        advance_message(&instructions[3..], &payer, &nonce).unwrap_err(),
        VectorError::NoAdvance
    );
    let mut two = instructions.clone();
    two.push(instructions[2].clone());
    assert_eq!(
        advance_message(&two, &payer, &nonce).unwrap_err(),
        VectorError::TwoAdvances
    );
    let mut bare = instructions.clone();
    bare[2].accounts.truncate(1);
    assert_eq!(
        advance_message(&bare, &payer, &nonce).unwrap_err(),
        VectorError::MalformedAdvance
    );
    let mut long = instructions.clone();
    long[2].data.push(0);
    assert_eq!(
        advance_message(&long, &payer, &nonce).unwrap_err(),
        VectorError::MalformedAdvance
    );
    // Its Verify is not right before it.
    let mut moved = instructions.clone();
    moved.swap(0, 1);
    assert_eq!(
        advance_message(&moved, &payer, &nonce).unwrap_err(),
        VectorError::MissingVerify
    );
    let mut writable = instructions.clone();
    writable[1].accounts[1].is_writable = true;
    assert!(matches!(
        advance_message(&writable, &payer, &nonce),
        Err(VectorError::MalformedVerify(_))
    ));
    assert_eq!(
        advance_message(&instructions, &payer, &[]).unwrap_err(),
        VectorError::AdvanceMismatch
    );
    assert_eq!(
        advance_accounts(&instructions).unwrap(),
        vec![address(&PROGRAM_ID, SchemeId::Ed25519, &key).unwrap()]
    );
}

#[test]
fn a_rotation_message_needs_no_fee_payer() {
    let scheme = SchemeId::Xmss;
    let key = vec![3u8; scheme.key_len()];
    let next = xmss_next_key(&[4u8; vector_xmss::PUBLIC_KEY_LEN], 0).unwrap();
    let nonce = [6u8; 32];
    let zeros = vec![0; scheme.signature_len()];
    let account = address(&PROGRAM_ID, scheme, &key).unwrap();
    let message = rotation_message(scheme, account, &next, &nonce).unwrap();
    let instructions = rotation(scheme, account, &next, &PENDING_MESSAGE, &zeros).unwrap();
    assert_eq!(instructions.len(), 2);
    for payer in [pk(1), pk(2)] {
        assert_eq!(
            advance_message(&instructions, &payer, &[nonce]).unwrap(),
            message
        );
    }
    // The client crate's, for an advance that runs nothing.
    let mut signer = vector_xmss::signer(
        key.as_slice().try_into().unwrap(),
        next.as_slice().try_into().unwrap(),
        |_| Err("not here".into()),
    );
    let theirs = vector_signer::prepare(
        &[signer.at(nonce)],
        &pk(1),
        &[],
        &vector_signer::Options::default(),
    )
    .unwrap()
    .message;
    assert_eq!(message, theirs);
    assert_ne!(
        message,
        rotation_message(scheme, account, &next, &[7; 32]).unwrap()
    );
}

#[test]
fn a_write_the_runtime_would_refuse_is_found() {
    let payer = pk(1);
    let plain = wrapped(&[7; 32], payer);
    assert_eq!(demoted_writable(&plain, &payer), None);

    let mut sysvar_written = plain.clone();
    sysvar_written[0]
        .accounts
        .push(AccountMeta::new(sysvar::clock::ID, false));
    assert_eq!(
        demoted_writable(&sysvar_written, &payer),
        Some(sysvar::clock::ID)
    );

    // A program the transaction calls, marked writable by another instruction.
    let mut program_written = plain.clone();
    program_written[0]
        .accounts
        .push(AccountMeta::new(PROGRAM_ID, false));
    assert_eq!(demoted_writable(&program_written, &payer), Some(PROGRAM_ID));

    // Unless the upgradeable loader is in the transaction: then it stays
    // writable, and the loader itself is read-only.
    program_written[0]
        .accounts
        .push(AccountMeta::new_readonly(bpf_loader_upgradeable::ID, false));
    assert_eq!(demoted_writable(&program_written, &payer), None);

    // Written only inside a Passthrough, the flag is in the message all the
    // same.
    let mut inner = plain.clone();
    inner[3]
        .accounts
        .push(AccountMeta::new(sysvar::rent::ID, false));
    assert_eq!(demoted_writable(&inner, &payer), Some(sysvar::rent::ID));
}

#[test]
fn the_reserved_keys_are_the_runtimes() {
    let ours: std::collections::HashSet<_> = super::digest::RESERVED.iter().copied().collect();
    let runtime: std::collections::HashSet<_> =
        ReservedAccountKeys::all_keys_iter().copied().collect();
    assert_eq!(ours, runtime);
}
