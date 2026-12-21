//! The digest of a transaction, an advance read back from one, and the
//! writes the runtime would demote. Held to the client crate's `prepare`
//! and to the core repository's published vectors (`fixtures/vectors.json`
//! at the pinned revision, copied here as `vectors.json`): two advances,
//! each the first signer over a nonce account, with a `Passthrough` and an
//! expiry, that every scheme the core's tests sign with signs one of. The
//! signers of schemes the app does not have (secp256k1 and EIP-191, in the
//! first) have a state length only their scheme gives, so the app reads an
//! advance without them; the
//! fixture's digest each signer would sign alone holds the app to the
//! published bytes all the same. Whether a transaction signed over the
//! digest lands is proven in `flow-tests`.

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

/// The fork's vectors: one transaction each.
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

    pub fn transactions(&self) -> Vec<Vectors> {
        self.0
            .as_array()
            .unwrap()
            .iter()
            .cloned()
            .map(Vectors)
            .collect()
    }

    /// Each signer of a scheme this app has, of every transaction, with its
    /// scheme, the identity its account stores, and the rest of its entry.
    /// The fixture gives what each account was created with: ML-DSA-44's
    /// stores its expansion too.
    pub fn known(&self) -> Vec<(SchemeId, Vec<u8>, Value)> {
        self.transactions()
            .iter()
            .flat_map(|tx| tx.known())
            .collect()
    }
}

/// One transaction of the fork's vectors.
pub(super) struct Vectors(Value);

/// A key of any verifier, as the fixture describes it, for the client
/// crate's `prepare`: what it signs is the fixture's, so it never signs.
struct AnyKey {
    verifier: Pubkey,
    identity: Vec<u8>,
    identity_len: usize,
    state_len: u16,
    signature_len: usize,
}

impl vector_signer::Key for AnyKey {
    type Update = Vec<u8>;

    fn verifier(&self) -> Pubkey {
        self.verifier
    }

    fn identity(&self) -> Vec<u8> {
        self.identity.clone()
    }

    fn identity_len(&self) -> usize {
        self.identity_len
    }

    fn state_len(&self) -> u16 {
        self.state_len
    }

    fn update(&self, update: &Vec<u8>) -> Result<Vec<u8>, vector_signer::SignError> {
        Ok(update.clone())
    }

    fn signature_len(&self) -> usize {
        self.signature_len
    }
}

impl Vectors {
    fn instruction(value: &Value) -> Instruction {
        Instruction {
            program_id: Fixture::key(&value["programId"]),
            accounts: value["keys"]
                .as_array()
                .unwrap()
                .iter()
                .map(|meta| AccountMeta {
                    pubkey: Fixture::key(&meta["pubkey"]),
                    is_signer: meta["isSigner"].as_bool().unwrap(),
                    is_writable: meta["isWritable"].as_bool().unwrap(),
                })
                .collect(),
            data: Fixture::hex(&value["data"]),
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
        instructions.push(self.passthrough());
        instructions
    }

    fn passthrough(&self) -> Instruction {
        Self::instruction(&self.0["passthrough"])
    }

    pub fn signers(&self) -> &[Value] {
        self.0["signers"].as_array().unwrap()
    }

    pub fn digest(&self) -> [u8; 32] {
        Fixture::hex(&self.0["digest"]).try_into().unwrap()
    }

    pub fn fee_payer(&self) -> Pubkey {
        Fixture::key(&self.0["feePayer"])
    }

    fn valid_until(&self) -> u64 {
        self.0["validUntil"].as_str().unwrap().parse().unwrap()
    }

    /// What each signer signs over, in order.
    pub fn nonces(&self) -> Vec<[u8; 32]> {
        self.signers()
            .iter()
            .map(|signer| Fixture::hex(&signer["signedOver"]).try_into().unwrap())
            .collect()
    }

    /// The transaction without the signers of schemes this app does not
    /// have: their `Verify`s, their accounts in the `Advance` and their
    /// entries. Its digest is no longer the one published.
    fn readable(&self) -> Self {
        let mut value = self.0.clone();
        let unknown: Vec<Value> = self
            .signers()
            .iter()
            .filter(|signer| SchemeId::from_verifier(&Fixture::key(&signer["verifier"])).is_none())
            .cloned()
            .collect();
        for signer in &unknown {
            let verifier = Fixture::key(&signer["verifier"]);
            value["signers"]
                .as_array_mut()
                .unwrap()
                .retain(|kept| kept["vector"] != signer["vector"]);
            value["verifies"]
                .as_array_mut()
                .unwrap()
                .retain(|verify| Fixture::key(&verify["programId"]) != verifier);
            value["advance"]["keys"]
                .as_array_mut()
                .unwrap()
                .retain(|meta| meta["pubkey"] != signer["vector"]);
        }
        Self(value)
    }

    /// The fixture's signer as the client crate's key, with its update.
    fn approval(signer: &Value) -> vector_signer::Approval {
        let verifier = Fixture::key(&signer["verifier"]);
        let identity = Fixture::hex(&signer["identity"]);
        let identity_len = match SchemeId::from_verifier(&verifier) {
            Some(scheme) => scheme.identity_len(),
            None => identity.len(),
        };
        let key = AnyKey {
            verifier,
            identity,
            identity_len,
            state_len: signer["stateLength"].as_u64().unwrap().try_into().unwrap(),
            signature_len: Fixture::hex(&signer["signature"]).len(),
        };
        vector_signer::Account::new(key).at(
            Fixture::hex(&signer["nonce"]).try_into().unwrap(),
            Fixture::hex(&signer["update"]),
        )
    }

    /// The digest the client crate's `prepare` makes of the transaction's
    /// signers, any verifier's, with `fee_payer` paying: the published one,
    /// for all of them.
    fn client_digest(&self, fee_payer: &Pubkey) -> [u8; 32] {
        let nonce_account = (
            Fixture::key(&self.0["nonceAccount"]),
            Fixture::hex(&self.0["nonceAccountNonce"])
                .try_into()
                .unwrap(),
        );
        let approvals: Vec<_> = self
            .signers()
            .iter()
            .enumerate()
            .map(|(at, signer)| {
                let mut approval = Self::approval(signer);
                // The first signs over the nonce account.
                approval.nonce_account = (at == 0).then_some(nonce_account);
                approval
            })
            .collect();
        let inner = parse_passthrough(&self.passthrough()).unwrap().instructions;
        vector_signer::prepare(
            &approvals,
            fee_payer,
            &inner,
            &vector_signer::Options {
                before: &[],
                after: &[],
                valid_until: self.valid_until(),
            },
        )
        .unwrap()
        .digest
    }

    fn known(&self) -> Vec<(SchemeId, Vec<u8>, Value)> {
        self.signers()
            .iter()
            .filter_map(|signer| {
                let scheme = SchemeId::from_verifier(&Fixture::key(&signer["verifier"]))?;
                let initial = Fixture::hex(&signer["identity"]);
                let identity = match scheme {
                    SchemeId::MlDsa44 | SchemeId::Mayo2 => {
                        stored_identity(scheme, &initial).unwrap()
                    }
                    SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::Xmss => initial,
                };
                Some((scheme, identity, signer.clone()))
            })
            .collect()
    }
}

/// The schemes the core repository's vectors sign with, in their order:
/// every one of this app's but MAYO-2.
const IN_THE_VECTORS: [SchemeId; 4] = [
    SchemeId::Ed25519,
    SchemeId::MlDsa44,
    SchemeId::Falcon512,
    SchemeId::Xmss,
];

#[test]
fn the_digest_of_the_forks_vectors_is_the_one_they_publish() {
    for tx in Fixture::load().transactions() {
        // The client crate makes the published digest of every signer.
        assert_eq!(tx.client_digest(&tx.fee_payer()), tx.digest());
        // This app does not when a signer is of a scheme it does not have:
        // its state has a length only that scheme gives.
        let unknown = tx
            .signers()
            .iter()
            .map(|signer| Fixture::key(&signer["verifier"]))
            .find(|verifier| SchemeId::from_verifier(verifier).is_none());
        let whole = advance_message(&tx.instructions(), &tx.fee_payer(), &tx.nonces());
        match unknown {
            Some(unknown) => assert_eq!(whole, Err(VectorError::UnknownVerifier(unknown))),
            // Every signer's scheme is the app's: its digest is the one
            // published.
            None => assert_eq!(whole.unwrap(), tx.digest()),
        }
        // Without them, the app's digest is the client crate's.
        let readable = tx.readable();
        let instructions = readable.instructions();
        let fee_payer = readable.fee_payer();
        let digest = advance_message(&instructions, &fee_payer, &readable.nonces()).unwrap();
        assert_eq!(digest, readable.client_digest(&fee_payer));
        // The fee payer is the withdrawal's receiver, so its flags are in it.
        let other = advance_message(&instructions, &pk(1), &readable.nonces()).unwrap();
        assert_eq!(other, readable.client_digest(&pk(1)));
        assert_ne!(other, digest);
        // The first signer signs over its nonce account, as the fixture says.
        assert_eq!(
            signed_nonce(
                &Fixture::hex(&tx.0["nonceAccountNonce"]).try_into().unwrap(),
                &Fixture::hex(&tx.signers()[0]["nonce"]).try_into().unwrap()
            ),
            tx.nonces()[0]
        );
    }
}

/// Each signer of a scheme this app has, alone over its own nonce, before
/// the fixture's `Passthrough` and never expiring: the app's advance makes
/// the digest the fixture publishes for it.
#[test]
fn each_signer_alone_makes_the_digest_the_fork_publishes() {
    let mut seen = vec![];
    for tx in Fixture::load().transactions() {
        for (scheme, _, signer) in tx.known() {
            let update = Fixture::hex(&signer["update"]);
            let zeros = vec![0; scheme.signature_len()];
            let mut ours = advance(
                &PENDING_MESSAGE,
                NEVER_EXPIRES,
                &[AdvanceEntry {
                    scheme,
                    account: Fixture::key(&signer["vector"]),
                    update: &update,
                    signature: &zeros,
                }],
            )
            .unwrap();
            ours.push(tx.passthrough());
            let nonce: [u8; 32] = Fixture::hex(&signer["nonce"]).try_into().unwrap();
            assert_eq!(
                advance_message(&ours, &tx.fee_payer(), &[nonce])
                    .unwrap()
                    .to_vec(),
                Fixture::hex(&signer["aloneDigest"]),
                "{scheme:?}"
            );
            seen.push(scheme);
        }
    }
    assert_eq!(seen, IN_THE_VECTORS);
}

#[test]
fn the_forks_vectors_read_back_into_their_signers() {
    let mut known = vec![];
    for tx in Fixture::load().transactions() {
        let tx = tx.readable();
        let count = tx.signers().len();
        let read = read_advance(&tx.instructions()).unwrap();
        assert_eq!(read.index, count);
        assert_eq!(read.verifies(), 0..count);
        assert_eq!(read.valid_until, 1_234_567);
        // The `Verify`s name the digest of the whole, every signer's.
        assert_eq!(read.named_message, tx.digest());
        assert_eq!(read.signers.len(), count);
        for (signer, published) in read.signers.iter().zip(tx.signers()) {
            assert_eq!(signer.account, Fixture::key(&published["vector"]));
            assert_eq!(signer.verifier, Fixture::key(&published["verifier"]));
            assert_eq!(signer.scheme, SchemeId::from_verifier(&signer.verifier));
            assert_eq!(signer.signature, Fixture::hex(&published["signature"]));
            let update = Fixture::hex(&published["update"]);
            assert_eq!(signer.update, (!update.is_empty()).then_some(update));
            assert!(signer.signed());
        }
        // The first signs over a nonce account, listed right after it.
        assert_eq!(
            read.signers[0].nonce_account,
            Some(Fixture::key(&tx.0["nonceAccount"]))
        );
        assert!(read.signers[1..]
            .iter()
            .all(|signer| signer.nonce_account.is_none()));
        known.extend(read.signers.iter().filter_map(|signer| signer.scheme));
        assert_eq!(
            read.accounts(),
            advance_accounts(&tx.instructions()).unwrap()
        );
    }
    // The core's vectors have no MAYO-2 signer: its verifier is a
    // repository of its own, and `verify_tests` and the flow tests check
    // it.
    assert_eq!(known, IN_THE_VECTORS.to_vec());
}

#[test]
fn every_signature_of_the_forks_vectors_verifies_by_its_verifiers_code() {
    let mut count = 0;
    for tx in Fixture::load().transactions() {
        let digest = tx.digest();
        for (scheme, identity, signer) in tx.known() {
            let update = Fixture::hex(&signer["update"]);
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
            assert_eq!(
                u64::from(scheme.state_len()),
                signer["stateLength"].as_u64().unwrap()
            );
            verify(scheme, &identity, &digest, &update, &signature).unwrap();

            // Over another digest, it does not.
            assert_eq!(
                verify(scheme, &identity, &[1; 32], &update, &signature),
                Err(VectorError::DoesNotVerify {
                    scheme: scheme.label()
                }),
                "{scheme:?}"
            );
            count += 1;
        }
    }
    assert_eq!(count, IN_THE_VECTORS.len());
}

#[test]
fn a_hash_based_verifier_holds_the_update_to_its_rules() {
    for tx in Fixture::load().transactions() {
        let digest = tx.digest();
        for (scheme, identity, signer) in tx.known() {
            let signature = Fixture::hex(&signer["signature"]);
            let update = Fixture::hex(&signer["update"]);
            match scheme {
                SchemeId::Xmss => {
                    // Leaf 5 signed, and the account's lowest leaf moves to 6.
                    let (key, floor) = split_xmss(&identity).unwrap();
                    assert_eq!(floor, 0);
                    assert_eq!(update, xmss_update(6));
                    // An account past leaf 5 refuses it.
                    let past = xmss_next_key(key, 6).unwrap();
                    assert_eq!(
                        verify(scheme, &past, &digest, &update, &signature),
                        Err(VectorError::LeafUsed)
                    );
                    let at_five = xmss_next_key(key, 5).unwrap();
                    verify(scheme, &at_five, &digest, &update, &signature).unwrap();
                    // An update other than the leaf after the signature's.
                    assert_eq!(
                        verify(scheme, &identity, &digest, &xmss_update(7), &signature),
                        Err(VectorError::BadNextKey {
                            scheme: scheme.label()
                        })
                    );
                }
                SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => {
                    assert_eq!(
                        verify(scheme, &identity, &digest, &[1; 4], &signature),
                        Err(VectorError::KeepsItsKey {
                            scheme: scheme.label()
                        })
                    );
                }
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
                update: &[],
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
    let next = vec![4u8; vector_xmss::PUBLIC_KEY_LEN];
    let nonce = [6u8; 32];
    let leaf = 254;
    let update = xmss_update(leaf + 1);
    let zeros = vec![0; scheme.signature_len()];
    let account = address(&PROGRAM_ID, scheme, &key).unwrap();
    let message = rotation_message(account, &update, &next, &nonce).unwrap();
    let instructions = rotation(account, &update, &next, &PENDING_MESSAGE, &zeros).unwrap();
    assert_eq!(instructions.len(), 3);
    for payer in [pk(1), pk(2)] {
        assert_eq!(
            advance_message(&instructions, &payer, &[nonce]).unwrap(),
            message
        );
    }
    // The client crate's, for an advance that runs the account's
    // `Migrate` and nothing else, with the account as the `Migrate`'s payer.
    let ours =
        vector_signer::Account::new(vector_xmss::Xmss::new(key.as_slice().try_into().unwrap()));
    let next_key = vector_xmss::Xmss::new(next.as_slice().try_into().unwrap());
    let moved = ours.migrate(&account, &next_key).unwrap();
    let prepared = vector_signer::prepare(
        &[ours.at(nonce, vector_xmss::Leaf(leaf))],
        &pk(1),
        &moved[..1],
        &vector_signer::Options {
            before: &[],
            after: &[],
            valid_until: u64::MAX,
        },
    )
    .unwrap();
    assert_eq!(message, prepared.digest);
    // Its instructions are the client crate's too.
    let zeros_at_leaf = {
        // An XMSS signature names its leaf in its first four bytes, big
        // endian.
        let mut zeros = zeros.clone();
        zeros[..4].copy_from_slice(&leaf.to_be_bytes());
        zeros
    };
    let theirs = prepared
        .finish(std::slice::from_ref(&zeros_at_leaf))
        .unwrap();
    let built = rotation(account, &update, &next, &message, &zeros_at_leaf).unwrap();
    assert_eq!(built, theirs);
    assert_ne!(
        message,
        rotation_message(account, &update, &next, &[7; 32]).unwrap()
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
