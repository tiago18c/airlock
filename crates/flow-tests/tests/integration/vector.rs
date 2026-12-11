//! Vector accounts against the deployed programs: what `wallets/vector`
//! builds is what the Vector program and its verifiers take, and the
//! message is the one the program computes. A message that is wrong by one
//! flag fails only here, on chain.

use crate::support::node::Node;
use crate::support::{logs, Chain, Landed, SOL};
use solana_pubkey::Pubkey;
use std::sync::Mutex;
use wallet_core::vector::{
    address, advance, advance_message, close, initialize_mldsa44, multi_passthrough, new_held_key,
    rewrite_passthrough, system_pda, verify, xmss_next_key, AdvanceEntry, SchemeId, VectorAccount,
    VectorError, VectorSigner, MLDSA44_SCRATCH_LEN, NEVER_EXPIRES, PENDING_MESSAGE, PROGRAM_ID,
};
use wallet_core::{
    apply_local_signatures, compile_v1_budget, decode_v1_transaction, Authority, ComputeBudgetSpec,
    Instruction, KeypairSigner, SecretBytes, WalletRecord, WalletSigner,
};

/// The most compute units a transaction may ask for.
const MAX_CU_LIMIT: u32 = 1_400_000;

/// A key of one scheme as its holder has it.
struct Key {
    scheme: SchemeId,
    public: Vec<u8>,
    signer: VectorSigner,
}

fn new_key(scheme: SchemeId) -> Key {
    let (public, secret) = new_held_key(scheme);
    let record = WalletRecord::vector(
        "Key",
        scheme,
        PROGRAM_ID,
        public.clone(),
        Authority::Held {
            secret: SecretBytes(secret),
            next_leaf: 0,
        },
    );
    let signer = VectorSigner::from_record(std::slice::from_ref(&record), record.id).unwrap();
    Key {
        scheme,
        public,
        signer,
    }
}

impl Key {
    /// Its signature over `message`; Winternitz and XMSS with `leaf`.
    fn sign(&self, leaf: u32, message: &[u8; 32]) -> Vec<u8> {
        match self.scheme {
            SchemeId::Winternitz | SchemeId::Xmss => self.signer.sign_leaf(leaf, message),
            SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 => {
                self.signer.sign(message)
            }
        }
        .unwrap()
    }
}

/// The chain, as the app's flows reach it, and a fee payer with 100 SOL.
fn node() -> (Node, KeypairSigner) {
    let mut chain = Chain::new();
    let payer = KeypairSigner::new_random();
    chain.fund(&payer.pubkey(), 100 * SOL);
    (Node(Mutex::new(chain)), payer)
}

/// Create the account of `key` through the app's flow, paid by `payer`,
/// and fund the wallet's address, the account's system PDA, with one SOL.
/// Returns the account and what the creation cost.
fn create(node: &Node, payer: &KeypairSigner, key: &Key) -> (Pubkey, Landed) {
    let made = pollster::block_on(wallet_flows::vector::initialize(
        node,
        payer.pubkey(),
        key.scheme,
        &key.public,
    ))
    .unwrap_or_else(|err| panic!("{err}"));
    let wire = apply_local_signatures(&made.wire, &[payer as &dyn WalletSigner]).unwrap();
    let landed = node
        .chain()
        .send_wire(&wire)
        .unwrap_or_else(|failure| panic!("initialize {:?}: {}", key.scheme, logs(&failure)));
    let account = address(&PROGRAM_ID, key.scheme, &key.public).unwrap();
    node.chain().fund(&system_pda(&account), SOL);
    (account, landed)
}

fn read(chain: &Chain, account: &Pubkey) -> VectorAccount {
    VectorAccount::parse(&PROGRAM_ID, &chain.account(account).unwrap()).unwrap()
}

/// A System transfer of `lamports` out of the wallet of `account`: its
/// system PDA, which a `Passthrough` built here signs as.
fn pay(account: &Pubkey, to: &Pubkey, lamports: u64) -> Instruction {
    solana_system_interface::instruction::transfer(&system_pda(account), to, lamports)
}

fn compile(chain: &Chain, payer: &KeypairSigner, instructions: Vec<Instruction>) -> Vec<u8> {
    let compiled = compile_v1_budget(
        payer.pubkey(),
        instructions,
        None,
        Some(chain.latest_blockhash()),
        ComputeBudgetSpec {
            cu_limit: Some(MAX_CU_LIMIT),
            ..ComputeBudgetSpec::default()
        },
    )
    .unwrap();
    apply_local_signatures(&compiled.wire, &[payer as &dyn WalletSigner]).unwrap()
}

/// One signer of an advance: its key, the key its account was created with
/// (which names the account), the leaf it signs with, what its `Verify`
/// names next, and the nonce it signs over.
struct Part<'a> {
    key: &'a Key,
    first: &'a [u8],
    leaf: u32,
    next_key: Vec<u8>,
    nonce: [u8; 32],
}

/// What the `Passthrough` of an advance signs as.
#[derive(Clone, Copy, PartialEq, Eq)]
enum RunsAs {
    /// The wallet's address, each account's system PDA: what the app builds.
    Wallet,
    /// The Vector account itself, which only its own `Close` and `Withdraw`
    /// take. The app never builds it.
    Account,
}

/// The advance of `parts` on `message`, then one `Passthrough` of `inner`
/// for all of them, signing as their wallets.
fn instructions(
    parts: &[Part],
    signatures: &[Vec<u8>],
    message: &[u8; 32],
    inner: &[Instruction],
    valid_until: u64,
) -> Vec<Instruction> {
    instructions_as(
        parts,
        signatures,
        message,
        inner,
        valid_until,
        RunsAs::Wallet,
    )
}

/// [`instructions`], with the `Passthrough` signing as `runs_as` says.
fn instructions_as(
    parts: &[Part],
    signatures: &[Vec<u8>],
    message: &[u8; 32],
    inner: &[Instruction],
    valid_until: u64,
    runs_as: RunsAs,
) -> Vec<Instruction> {
    let entries: Vec<AdvanceEntry> = parts
        .iter()
        .zip(signatures)
        .map(|(part, signature)| AdvanceEntry {
            scheme: part.key.scheme,
            key: part.first,
            next_key: &part.next_key,
            signature,
        })
        .collect();
    let mut built = advance(message, valid_until, &entries).unwrap();
    let signers: Vec<(SchemeId, &[u8])> = parts
        .iter()
        .map(|part| (part.key.scheme, part.first))
        .collect();
    let passthrough = match runs_as {
        RunsAs::Wallet => multi_passthrough(&signers, inner).unwrap(),
        RunsAs::Account => {
            // The flag after the signer count says what each signs as: 0
            // the account, 1 its system PDA. Written with none carried,
            // then rewritten to carry `inner`, so the accounts that now
            // sign are left for the program to sign for.
            let mut empty = multi_passthrough(&signers, &[]).unwrap();
            empty.data[2..2 + signers.len()].fill(0);
            rewrite_passthrough(&empty, inner).unwrap()
        }
    };
    built.push(passthrough);
    built
}

/// The transaction `payer` sends for `parts` to run `inner`: built with the
/// placeholder, its message computed, each key signing it, every signature
/// checked here first by the verifiers' own code against what the chain
/// holds.
fn authorized(
    chain: &Chain,
    payer: &KeypairSigner,
    parts: &[Part],
    inner: &[Instruction],
    valid_until: u64,
) -> (Vec<u8>, [u8; 32]) {
    authorized_as(chain, payer, parts, inner, valid_until, RunsAs::Wallet)
}

/// [`authorized`], with the `Passthrough` signing as `runs_as` says.
fn authorized_as(
    chain: &Chain,
    payer: &KeypairSigner,
    parts: &[Part],
    inner: &[Instruction],
    valid_until: u64,
    runs_as: RunsAs,
) -> (Vec<u8>, [u8; 32]) {
    let zeros: Vec<Vec<u8>> = parts
        .iter()
        .map(|part| vec![0; part.key.scheme.signature_len()])
        .collect();
    let pending = instructions_as(parts, &zeros, &PENDING_MESSAGE, inner, valid_until, runs_as);
    let nonces: Vec<[u8; 32]> = parts.iter().map(|part| part.nonce).collect();
    let message = advance_message(&pending, &payer.pubkey(), &nonces).unwrap();
    let signatures: Vec<Vec<u8>> = parts
        .iter()
        .map(|part| part.key.sign(part.leaf, &message))
        .collect();
    for (part, signature) in parts.iter().zip(&signatures) {
        let account = address(&PROGRAM_ID, part.key.scheme, part.first).unwrap();
        if let Some(raw) = chain.account(&account) {
            let held = VectorAccount::parse(&PROGRAM_ID, &raw).unwrap();
            if held.nonce == part.nonce {
                verify(
                    part.key.scheme,
                    held.identity(),
                    &message,
                    &part.next_key,
                    signature,
                )
                .unwrap_or_else(|err| panic!("{:?}: {err}", part.key.scheme));
            }
        }
    }
    let wire = compile(
        chain,
        payer,
        instructions_as(parts, &signatures, &message, inner, valid_until, runs_as),
    );
    (wire, message)
}

/// The one part of an account that keeps its key and signs over its own
/// nonce: what an Ed25519, Falcon-512 or ML-DSA-44 key signs.
fn keeping<'a>(chain: &Chain, key: &'a Key, account: &Pubkey) -> Part<'a> {
    Part {
        key,
        first: &key.public,
        leaf: 0,
        next_key: Vec::new(),
        nonce: read(chain, account).nonce,
    }
}

fn custom_error(failure: &str, code: u32) -> bool {
    failure.contains(&format!("custom program error: {code:#x}"))
}

#[test]
fn every_scheme_is_created_through_the_flow_and_read_back() {
    let (node, payer) = node();
    for scheme in SchemeId::ALL {
        let key = new_key(scheme);
        let before = node.chain().balance(&payer.pubkey());
        let (account, landed) = create(&node, &payer, &key);
        let spent = before - node.chain().balance(&payer.pubkey());
        println!(
            "{scheme:?} Initialize: {} CU, {} bytes",
            landed.compute_units, landed.size
        );

        let chain = node.chain();
        let read = read(&chain, &account);
        assert_eq!(read.scheme, scheme);
        assert_eq!(chain.data(&account).len(), scheme.account_len());
        assert!(read.created_with(&key.public));
        assert!(read.holds(&key.public));
        assert!(!read.created_with(&new_key(scheme).public));
        let expected_key = match scheme {
            SchemeId::Ed25519 | SchemeId::Winternitz | SchemeId::Xmss => {
                Some(key.public.as_slice())
            }
            SchemeId::Falcon512 | SchemeId::MlDsa44 => None,
        };
        assert_eq!(read.current_key(), expected_key);
        assert_eq!(read.identity().len(), scheme.identity_len());
        assert_eq!(
            read.next_leaf(),
            (scheme == SchemeId::Xmss).then_some(0),
            "{scheme:?}"
        );
        // The payer pays the account's rent and the fees, nothing more: the
        // ML-DSA-44 scratch account's rent comes back to it.
        let rent = chain.rent(scheme.account_len());
        assert!(
            spent >= rent && spent < rent + 100_000,
            "{scheme:?}: spent {spent}, rent {rent}"
        );
    }
}

#[test]
fn an_ml_dsa_account_is_made_with_a_scratch_account_that_signs_and_is_gone_after() {
    let (node, payer) = node();
    let key = new_key(SchemeId::MlDsa44);
    let made = pollster::block_on(wallet_flows::vector::initialize(
        &node,
        payer.pubkey(),
        SchemeId::MlDsa44,
        &key.public,
    ))
    .unwrap();
    let tx = decode_v1_transaction(&made.wire).unwrap();
    // The payer, then the scratch account, which has signed already.
    assert_eq!(tx.signers.len(), 2);
    assert_eq!(tx.fee_payer(), Some(payer.pubkey()));
    assert!(!tx.signers[0].filled);
    assert!(tx.signers[1].valid);
    let scratch = tx.signers[1].pubkey;
    assert_eq!(tx.instructions.len(), 6);

    let (account, _) = create(&node, &payer, &key);
    let chain = node.chain();
    assert!(chain.account(&scratch).is_none());
    assert_eq!(read(&chain, &account).scheme, SchemeId::MlDsa44);
}

#[test]
fn an_ml_dsa_account_whose_identity_is_not_all_written_is_unfinished() {
    let mut chain = Chain::new();
    let payer = KeypairSigner::new_random();
    chain.fund(&payer.pubkey(), 10 * SOL);
    let key = new_key(SchemeId::MlDsa44);
    let scratch = KeypairSigner::new_random();
    let lamports = chain.rent(MLDSA44_SCRATCH_LEN);
    let calls =
        initialize_mldsa44(&payer.pubkey(), &scratch.pubkey(), lamports, &key.public).unwrap();
    assert_eq!(calls.len(), 6);
    // CreateAccount, Prepare and the first Initialize only: the account
    // exists, a third of its identity written.
    chain
        .send_with(
            &[&payer, &scratch],
            calls[..3].to_vec(),
            ComputeBudgetSpec {
                cu_limit: Some(MAX_CU_LIMIT),
                ..ComputeBudgetSpec::default()
            },
        )
        .unwrap_or_else(|failure| panic!("{}", logs(&failure)));
    let account = address(&PROGRAM_ID, SchemeId::MlDsa44, &key.public).unwrap();
    let read = VectorAccount::parse(&PROGRAM_ID, &chain.account(&account).unwrap());
    assert!(
        matches!(
            read,
            Err(VectorError::Unfinished | VectorError::Incomplete { .. })
        ),
        "{read:?}"
    );
}

#[test]
fn an_advance_of_each_scheme_lands_and_moves_the_nonce_to_the_message() {
    let (node, payer) = node();
    for scheme in SchemeId::ALL {
        let key = new_key(scheme);
        let (account, _) = create(&node, &payer, &key);
        let receiver = KeypairSigner::new_random().pubkey();
        let mut chain = node.chain();
        let before = read(&chain, &account);
        // What the account holds next: a new Winternitz key, the XMSS key at
        // the leaf after the one that signs.
        let next = (scheme == SchemeId::Winternitz).then(|| new_key(scheme));
        let next_key = match scheme {
            SchemeId::Winternitz => next.as_ref().unwrap().public.clone(),
            SchemeId::Xmss => xmss_next_key(&key.public, 1).unwrap(),
            SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 => Vec::new(),
        };
        let part = Part {
            key: &key,
            first: &key.public,
            leaf: 0,
            next_key,
            nonce: before.nonce,
        };
        let inner = [pay(&account, &receiver, SOL / 4)];
        let (wire, message) = authorized(&chain, &payer, &[part], &inner, NEVER_EXPIRES);
        let landed = chain
            .send_wire(&wire)
            .unwrap_or_else(|failure| panic!("{scheme:?}: {}", logs(&failure)));
        println!(
            "{scheme:?} Verify, Advance and transfer: {} CU, {} bytes (budgeted {})",
            landed.compute_units,
            landed.size,
            scheme.advance_cu()
        );
        assert!(
            landed.compute_units <= u64::from(scheme.advance_cu()) + 10_000,
            "{scheme:?} used {} CU",
            landed.compute_units
        );
        assert_eq!(chain.balance(&receiver), SOL / 4);

        let after = read(&chain, &account);
        assert_eq!(after.nonce, message);
        match scheme {
            SchemeId::Winternitz => {
                assert!(after.holds(&next.as_ref().unwrap().public));
                assert!(!after.holds(&key.public));
            }
            SchemeId::Xmss => {
                assert!(after.holds(&key.public));
                assert_eq!(after.next_leaf(), Some(1));
            }
            SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 => {
                assert_eq!(after.identity(), before.identity());
            }
        }
        // The nonce moved, so the same bytes do not land twice.
        assert!(chain.send_wire(&wire).is_err());
        assert_eq!(chain.balance(&receiver), SOL / 4);
    }
}

#[test]
fn a_signature_over_other_instructions_or_another_nonce_does_not_land() {
    let (node, payer) = node();
    let key = new_key(SchemeId::Ed25519);
    let (account, _) = create(&node, &payer, &key);
    let receiver = KeypairSigner::new_random().pubkey();
    let mut chain = node.chain();
    let nonce = read(&chain, &account).nonce;
    let small = [pay(&account, &receiver, SOL / 100)];

    let mut stale = keeping(&chain, &key, &account);
    stale.nonce = [9; 32];
    let (wire, _) = authorized(&chain, &payer, &[stale], &small, NEVER_EXPIRES);
    assert!(chain.send_wire(&wire).is_err());

    // Signed for 0.01 SOL, sent for 0.02.
    let part = keeping(&chain, &key, &account);
    let (signed, _) = authorized(&chain, &payer, &[part], &small, NEVER_EXPIRES);
    let mut instructions = decode_v1_transaction(&signed)
        .unwrap()
        .native_instructions();
    let large = [pay(&account, &receiver, SOL / 50)];
    let last = instructions.len() - 1;
    instructions[last] = multi_passthrough(&[(key.scheme, &key.public)], &large).unwrap();
    let wire = compile(&chain, &payer, instructions);
    assert!(chain.send_wire(&wire).is_err());

    assert_eq!(chain.balance(&receiver), 0);
    assert_eq!(read(&chain, &account).nonce, nonce);

    // As signed it lands, paid by anyone: no instruction names the fee
    // payer, so the message does not take it in.
    let relayer = KeypairSigner::new_random();
    chain.fund(&relayer.pubkey(), SOL);
    let instructions = decode_v1_transaction(&signed)
        .unwrap()
        .native_instructions();
    let wire = compile(&chain, &relayer, instructions);
    chain
        .send_wire(&wire)
        .unwrap_or_else(|failure| panic!("{}", logs(&failure)));
    assert_eq!(chain.balance(&receiver), SOL / 100);
}

#[test]
fn an_authorization_lands_until_its_slot_and_then_fails_with_expired() {
    let (node, payer) = node();
    let key = new_key(SchemeId::Ed25519);
    let (account, _) = create(&node, &payer, &key);
    let receiver = KeypairSigner::new_random().pubkey();
    let mut chain = node.chain();
    chain.warp(1_000);
    let inner = [pay(&account, &receiver, SOL / 4)];
    let part = keeping(&chain, &key, &account);
    let nonce = part.nonce;
    let (wire, _) = authorized(&chain, &payer, &[part], &inner, 1_010);

    // Past its slot the program refuses it: Expired, error 5.
    chain.warp(1_011);
    let expired = logs(&chain.send_wire(&wire).unwrap_err());
    assert!(custom_error(&expired, 5), "{expired}");

    // The relay cannot move the slot on: the message covers it.
    let mut instructions = decode_v1_transaction(&wire).unwrap().native_instructions();
    let at = wallet_core::vector::read_advance(&instructions)
        .unwrap()
        .index;
    instructions[at].data[1..9].copy_from_slice(&2_000u64.to_le_bytes());
    let wire = compile(&chain, &payer, instructions);
    assert!(chain.send_wire(&wire).is_err());
    assert_eq!(read(&chain, &account).nonce, nonce);

    // Signed again with a later slot, it lands.
    let part = keeping(&chain, &key, &account);
    let (again, _) = authorized(&chain, &payer, &[part], &inner, 2_000);
    chain
        .send_wire(&again)
        .unwrap_or_else(|failure| panic!("transfer: {}", logs(&failure)));
    assert_eq!(chain.balance(&receiver), SOL / 4);
}

#[test]
fn an_xmss_account_keeps_its_key_across_advances_at_the_leaf_named_then_rotates() {
    let (node, payer) = node();
    let key = new_key(SchemeId::Xmss);
    let (account, _) = create(&node, &payer, &key);
    let receiver = KeypairSigner::new_random().pubkey();
    let mut chain = node.chain();
    let inner = [pay(&account, &receiver, SOL / 100)];

    // Leaf 0 signs and names leaf 1.
    let part = Part {
        key: &key,
        first: &key.public,
        leaf: 0,
        next_key: xmss_next_key(&key.public, 1).unwrap(),
        nonce: read(&chain, &account).nonce,
    };
    let (wire, _) = authorized(&chain, &payer, &[part], &inner, NEVER_EXPIRES);
    chain
        .send_wire(&wire)
        .unwrap_or_else(|failure| panic!("{}", logs(&failure)));
    assert_eq!(read(&chain, &account).next_leaf(), Some(1));

    // A leaf below the chain's is refused by the verifier: LeafUsed, 0.
    let reused = Part {
        key: &key,
        first: &key.public,
        leaf: 0,
        next_key: xmss_next_key(&key.public, 1).unwrap(),
        nonce: read(&chain, &account).nonce,
    };
    let zeros = vec![vec![0; SchemeId::Xmss.signature_len()]];
    let pending = instructions(
        std::slice::from_ref(&reused),
        &zeros,
        &PENDING_MESSAGE,
        &inner,
        NEVER_EXPIRES,
    );
    let message = advance_message(&pending, &payer.pubkey(), &[reused.nonce]).unwrap();
    let signature = key.sign(0, &message);
    assert_eq!(
        verify(
            SchemeId::Xmss,
            read(&chain, &account).identity(),
            &message,
            &reused.next_key,
            &signature
        ),
        Err(VectorError::LeafUsed)
    );
    let refused = compile(
        &chain,
        &payer,
        instructions(
            std::slice::from_ref(&reused),
            &[signature],
            &message,
            &inner,
            NEVER_EXPIRES,
        ),
    );
    let failure = logs(&chain.send_wire(&refused).unwrap_err());
    assert!(custom_error(&failure, 0), "{failure}");

    // A leaf may be skipped: leaf 5 signs and names 6.
    let part = Part {
        key: &key,
        first: &key.public,
        leaf: 5,
        next_key: xmss_next_key(&key.public, 6).unwrap(),
        nonce: read(&chain, &account).nonce,
    };
    let (wire, _) = authorized(&chain, &payer, &[part], &inner, NEVER_EXPIRES);
    chain
        .send_wire(&wire)
        .unwrap_or_else(|failure| panic!("{}", logs(&failure)));
    let held = read(&chain, &account);
    assert_eq!(held.next_leaf(), Some(6));
    assert!(held.holds(&key.public));

    // Moving to another key: leaf 6 signs, the next key starts at leaf 0.
    let next = new_key(SchemeId::Xmss);
    let part = Part {
        key: &key,
        first: &key.public,
        leaf: 6,
        next_key: xmss_next_key(&next.public, 0).unwrap(),
        nonce: held.nonce,
    };
    let (wire, _) = authorized(&chain, &payer, &[part], &inner, NEVER_EXPIRES);
    chain
        .send_wire(&wire)
        .unwrap_or_else(|failure| panic!("{}", logs(&failure)));
    let moved = read(&chain, &account);
    assert!(moved.holds(&next.public));
    assert_eq!(moved.next_leaf(), Some(0));
    assert!(moved.created_with(&key.public));

    // The account is still named by its first key; the new key signs.
    let part = Part {
        key: &next,
        first: &key.public,
        leaf: 0,
        next_key: xmss_next_key(&next.public, 1).unwrap(),
        nonce: moved.nonce,
    };
    let (wire, _) = authorized(&chain, &payer, &[part], &inner, NEVER_EXPIRES);
    chain
        .send_wire(&wire)
        .unwrap_or_else(|failure| panic!("{}", logs(&failure)));
    assert_eq!(read(&chain, &account).next_leaf(), Some(1));
    assert_eq!(chain.balance(&receiver), 4 * (SOL / 100));
}

#[test]
fn a_winternitz_account_moves_to_a_new_key_on_every_advance_and_refuses_the_one_that_signed() {
    let (node, payer) = node();
    let first = new_key(SchemeId::Winternitz);
    let (account, _) = create(&node, &payer, &first);
    let receiver = KeypairSigner::new_random().pubkey();
    let mut chain = node.chain();
    let inner = [pay(&account, &receiver, SOL / 100)];

    // Naming the key that signs as the next one: KeyReused, 0.
    let reused = Part {
        key: &first,
        first: &first.public,
        leaf: 0,
        next_key: first.public.clone(),
        nonce: read(&chain, &account).nonce,
    };
    let zeros = vec![vec![0; SchemeId::Winternitz.signature_len()]];
    let pending = instructions(
        std::slice::from_ref(&reused),
        &zeros,
        &PENDING_MESSAGE,
        &inner,
        NEVER_EXPIRES,
    );
    let message = advance_message(&pending, &payer.pubkey(), &[reused.nonce]).unwrap();
    let signature = first.sign(0, &message);
    let refused = compile(
        &chain,
        &payer,
        instructions(
            std::slice::from_ref(&reused),
            &[signature],
            &message,
            &inner,
            NEVER_EXPIRES,
        ),
    );
    let failure = logs(&chain.send_wire(&refused).unwrap_err());
    assert!(custom_error(&failure, 0), "{failure}");

    // Two advances, each to a new key.
    let second = new_key(SchemeId::Winternitz);
    let third = new_key(SchemeId::Winternitz);
    for (signs, next) in [(&first, &second), (&second, &third)] {
        let part = Part {
            key: signs,
            first: &first.public,
            leaf: 0,
            next_key: next.public.clone(),
            nonce: read(&chain, &account).nonce,
        };
        let (wire, _) = authorized(&chain, &payer, &[part], &inner, NEVER_EXPIRES);
        chain
            .send_wire(&wire)
            .unwrap_or_else(|failure| panic!("{}", logs(&failure)));
        assert!(read(&chain, &account).holds(&next.public));
    }
    assert!(read(&chain, &account).created_with(&first.public));
    assert_eq!(chain.balance(&receiver), 2 * (SOL / 100));
}

#[test]
fn a_winternitz_or_xmss_account_closes_but_not_in_the_slot_it_was_created() {
    let (node, payer) = node();
    for scheme in [SchemeId::Winternitz, SchemeId::Xmss] {
        let key = new_key(scheme);
        let (account, _) = create(&node, &payer, &key);
        let receiver = KeypairSigner::new_random().pubkey();
        let mut chain = node.chain();
        // The account holds its rent; the wallet's SOL is at its address.
        let held = chain.balance(&account);
        let inner = [close(scheme, &key.public, &receiver).unwrap()];
        let next_key = |leaf| match scheme {
            SchemeId::Winternitz => new_key(scheme).public,
            _ => xmss_next_key(&key.public, leaf).unwrap(),
        };

        // In the slot it was created: FreshVector, 4.
        let part = Part {
            key: &key,
            first: &key.public,
            leaf: 0,
            next_key: next_key(1),
            nonce: read(&chain, &account).nonce,
        };
        let (wire, _) = authorized_as(
            &chain,
            &payer,
            &[part],
            &inner,
            NEVER_EXPIRES,
            RunsAs::Account,
        );
        let fresh = logs(&chain.send_wire(&wire).unwrap_err());
        assert!(custom_error(&fresh, 4), "{scheme:?}: {fresh}");

        // A slot later it closes, and everything the account held goes to
        // the receiver; the wallet's address keeps its SOL. (A test may sign the one Winternitz key twice; the app
        // never does.)
        let slot = read(&chain, &account).created + 1;
        chain.warp(slot);
        let part = Part {
            key: &key,
            first: &key.public,
            leaf: u32::from(scheme == SchemeId::Xmss),
            next_key: next_key(2),
            nonce: read(&chain, &account).nonce,
        };
        let (wire, _) = authorized_as(
            &chain,
            &payer,
            &[part],
            &inner,
            NEVER_EXPIRES,
            RunsAs::Account,
        );
        chain
            .send_wire(&wire)
            .unwrap_or_else(|failure| panic!("{scheme:?}: {}", logs(&failure)));
        assert!(chain.account(&account).is_none(), "{scheme:?}");
        assert_eq!(chain.balance(&receiver), held);
        assert_eq!(chain.balance(&system_pda(&account)), SOL);
    }
}

#[test]
fn two_accounts_of_different_schemes_sign_one_advance() {
    let (node, payer) = node();
    let ed25519 = new_key(SchemeId::Ed25519);
    let xmss = new_key(SchemeId::Xmss);
    let falcon = new_key(SchemeId::Falcon512);
    let (first, _) = create(&node, &payer, &ed25519);
    let (second, _) = create(&node, &payer, &xmss);
    let (third, _) = create(&node, &payer, &falcon);
    let receiver = KeypairSigner::new_random().pubkey();
    let mut chain = node.chain();
    let inner = [
        pay(&first, &receiver, SOL / 100),
        pay(&second, &receiver, SOL / 50),
        pay(&third, &receiver, SOL / 25),
    ];
    let parts = [
        keeping(&chain, &ed25519, &first),
        Part {
            key: &xmss,
            first: &xmss.public,
            leaf: 0,
            next_key: xmss_next_key(&xmss.public, 1).unwrap(),
            nonce: read(&chain, &second).nonce,
        },
        keeping(&chain, &falcon, &third),
    ];
    let (wire, message) = authorized(&chain, &payer, &parts, &inner, NEVER_EXPIRES);
    let landed = chain
        .send_wire(&wire)
        .unwrap_or_else(|failure| panic!("{}", logs(&failure)));
    println!(
        "Ed25519, XMSS and Falcon-512 in one Advance: {} CU, {} bytes",
        landed.compute_units, landed.size
    );
    assert_eq!(chain.balance(&receiver), SOL / 100 + SOL / 50 + SOL / 25);
    // Every signer's nonce is now the one message.
    for account in [first, second, third] {
        assert_eq!(read(&chain, &account).nonce, message);
    }
    assert_eq!(read(&chain, &second).next_leaf(), Some(1));
}
