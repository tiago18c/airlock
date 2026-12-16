//! Vector accounts against the deployed programs: what `wallets/vector`
//! builds is what the Vector program and its verifiers take, and the
//! message is the one the program computes. A message that is wrong by one
//! flag fails only here, on chain.

use crate::support::node::Node;
use crate::support::vector::{note, Desk};
use crate::support::{logs, Chain, Landed, SOL};
use solana_instruction::AccountMeta;
use solana_pubkey::Pubkey;
use std::sync::Mutex;
use wallet_core::relay::{sign_vector_authorizations, wrap_for_vector, AuthContext, VectorWrap};
use wallet_core::vector::{
    account_passthrough, address, advance, advance_message, close, initial_key,
    initialize as build_initialize, multi_passthrough, new_held_key, stored_identity, system_pda,
    verifier_check, verify, verify_data, withdraw, xmss_next_key, AdvanceEntry, SchemeId,
    VectorAccount, VectorError, VectorKey, VectorSigner, WalletAccount, HEADER_LEN, NEVER_EXPIRES,
    PENDING_MESSAGE, PROGRAM_ID, XMSS_LEAVES,
};
use wallet_core::{
    apply_local_signatures, compile_v1_budget, decode_v1_transaction, Authority, ComputeBudgetSpec,
    Instruction, KeypairSigner, SecretBytes, SignError, WalletRecord, WalletSigner,
};
use wallet_flows::vector::{moved_signer, InitializeState};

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
    /// Its signature over `message`; XMSS with `leaf`.
    fn sign(&self, leaf: u32, message: &[u8; 32]) -> Vec<u8> {
        match self.scheme {
            SchemeId::Xmss => self.signer.sign_leaf(leaf, message),
            SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => {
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
/// Returns the account and what the last of its transactions cost.
fn create(node: &Node, payer: &KeypairSigner, key: &Key) -> (Pubkey, Landed) {
    let (account, mut landed) = create_steps(node, payer, key, usize::MAX);
    node.chain().fund(&system_pda(&account), SOL);
    (account, landed.pop().expect("one transaction at least"))
}

/// Send up to `most` of the transactions that create the account of
/// `key`, each as the app makes it, read from the chain as it stands after
/// the one before: what Initialize and Submit's Next step do. Returns the
/// account and what each transaction cost, in order.
fn create_steps(
    node: &Node,
    payer: &KeypairSigner,
    key: &Key,
    most: usize,
) -> (Pubkey, Vec<Landed>) {
    let mut landed = Vec::new();
    while landed.len() < most {
        let Some(step) = pollster::block_on(wallet_flows::vector::initialize_step(
            node,
            payer.pubkey(),
            &wallet_core::vector::WalletKeys::new(key.scheme, &key.public).unwrap(),
            None,
        ))
        .unwrap_or_else(|err| panic!("{err}")) else {
            break;
        };
        let tx = decode_v1_transaction(&step.prepared.wire).unwrap();
        assert_eq!(tx.signers.len(), 1, "only the fee payer signs");
        assert_eq!(tx.fee_payer(), Some(payer.pubkey()));
        let wire =
            apply_local_signatures(&step.prepared.wire, &[payer as &dyn WalletSigner]).unwrap();
        landed.push(node.chain().send_wire(&wire).unwrap_or_else(|failure| {
            panic!(
                "initialize {:?}, step {} of {}: {}",
                key.scheme,
                step.step,
                step.of,
                logs(&failure)
            )
        }));
    }
    (
        address(&PROGRAM_ID, key.scheme, &key.public).unwrap(),
        landed,
    )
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
    /// take. The app builds it only around a `Close`.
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
            account: address(&PROGRAM_ID, part.key.scheme, part.first).unwrap(),
            next_key: &part.next_key,
            signature,
        })
        .collect();
    let mut built = advance(message, valid_until, &entries).unwrap();
    let signers: Vec<Pubkey> = parts
        .iter()
        .map(|part| address(&PROGRAM_ID, part.key.scheme, part.first).unwrap())
        .collect();
    let passthrough = match runs_as {
        RunsAs::Wallet => multi_passthrough(&signers, inner).unwrap(),
        // What `wrap_close` builds around a `Close`.
        RunsAs::Account => {
            let [account] = signers.as_slice() else {
                panic!("one account signs as itself at a time");
            };
            account_passthrough(*account, inner).unwrap()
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
                    held.identity().unwrap(),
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
            SchemeId::Ed25519 | SchemeId::Xmss | SchemeId::MlDsa44 | SchemeId::Mayo2 => {
                Some(key.public.as_slice())
            }
            SchemeId::Falcon512 => None,
        };
        assert_eq!(read.current_key(), expected_key);
        assert_eq!(read.identity().unwrap().len(), scheme.identity_len());
        assert_eq!(
            read.next_leaf(),
            (scheme == SchemeId::Xmss).then_some(0),
            "{scheme:?}"
        );
        // The payer pays the account's rent and the fees, nothing more.
        let rent = chain.rent(scheme.account_len());
        assert!(
            spent >= rent && spent < rent + 100_000,
            "{scheme:?}: spent {spent}, rent {rent}"
        );
    }
}

#[test]
fn an_ml_dsa_account_is_made_in_one_transaction_of_three_initializes_the_payer_signs() {
    let (node, payer) = node();
    let key = new_key(SchemeId::MlDsa44);
    let made = pollster::block_on(wallet_flows::vector::initialize(
        &node,
        payer.pubkey(),
        &wallet_core::vector::WalletKeys::new(SchemeId::MlDsa44, &key.public).unwrap(),
    ))
    .unwrap();
    let tx = decode_v1_transaction(&made.wire).unwrap();
    assert_eq!(tx.signers.len(), 1);
    assert_eq!(tx.fee_payer(), Some(payer.pubkey()));
    assert_eq!(tx.instructions.len(), 3);
    assert_eq!(
        tx.budget.compute_unit_limit,
        SchemeId::MlDsa44.initialize_cu()
    );

    let (account, landed) = create(&node, &payer, &key);
    println!(
        "ML-DSA-44 Initialize ×3: {} CU, {} bytes",
        landed.compute_units, landed.size
    );
    assert!(landed.compute_units < u64::from(MAX_CU_LIMIT));
    let chain = node.chain();
    let held = read(&chain, &account);
    assert_eq!(held.scheme, SchemeId::MlDsa44);
    assert_eq!(
        held.identity().unwrap(),
        stored_identity(SchemeId::MlDsa44, &key.public).unwrap()
    );
    assert_eq!(held.current_key(), Some(key.public.as_slice()));
}

/// Someone sent the first `Initialize` of an ML-DSA-44 account alone: the
/// account is there, its verifier and the key set, the nonce zero, a part
/// of the prepared key written. The app's creation finishes it.
#[test]
fn an_ml_dsa_account_whose_initializes_did_not_all_land_is_finished_by_the_app() {
    // After its first `Initialize`, and after two of its three.
    for (landed, len) in [(1, 9_616), (2, 19_856)] {
        finished_after(landed, len);
    }
}

/// The first `landed` `Initialize`s of an ML-DSA-44 account land, leaving
/// it `len` bytes long, and the app's own creation finishes it.
fn finished_after(landed: usize, len: usize) {
    let (node, payer) = node();
    let key = new_key(SchemeId::MlDsa44);
    let account = address(&PROGRAM_ID, SchemeId::MlDsa44, &key.public).unwrap();
    let [calls]: [Vec<Instruction>; 1] =
        build_initialize(&payer.pubkey(), SchemeId::MlDsa44, &key.public)
            .unwrap()
            .try_into()
            .unwrap();
    assert_eq!(calls.len(), 3);
    node.chain()
        .send_with(
            &[&payer],
            calls[..landed].to_vec(),
            ComputeBudgetSpec {
                cu_limit: Some(MAX_CU_LIMIT),
                ..ComputeBudgetSpec::default()
            },
        )
        .unwrap_or_else(|failure| panic!("{}", logs(&failure)));
    let raw = node.chain().account(&account).unwrap();
    assert_eq!(raw.data.len(), len, "after {landed}");
    assert_eq!(
        VectorAccount::parse(&PROGRAM_ID, &raw).unwrap_err(),
        VectorError::Unfinished
    );
    assert!(VectorAccount::finishes_with(
        &PROGRAM_ID,
        &raw,
        SchemeId::MlDsa44,
        &key.public
    ));
    assert!(!VectorAccount::finishes_with(
        &PROGRAM_ID,
        &raw,
        SchemeId::MlDsa44,
        &new_key(SchemeId::MlDsa44).public
    ));
    let state = pollster::block_on(wallet_flows::vector::initialize_state(
        &node,
        &wallet_core::vector::WalletKeys::new(SchemeId::MlDsa44, &key.public).unwrap(),
    ))
    .unwrap();
    assert_eq!(state, InitializeState::Unfinished { left: 1 });

    // The same transaction the app makes for a new account finishes it.
    create(&node, &payer, &key);
    let chain = node.chain();
    let held = read(&chain, &account);
    assert_ne!(held.nonce, [0; 32]);
    assert_eq!(chain.data(&account).len(), SchemeId::MlDsa44.account_len());
    drop(chain);
    let state = pollster::block_on(wallet_flows::vector::initialize_state(
        &node,
        &wallet_core::vector::WalletKeys::new(SchemeId::MlDsa44, &key.public).unwrap(),
    ))
    .unwrap();
    assert_eq!(state, InitializeState::Created);
}

/// A MAYO-2 account is created by six transactions the fee payer alone
/// signs, each read from the chain as the one before left it. Until the
/// last lands the account is unfinished, and says how many are left.
#[test]
fn a_mayo2_account_is_created_by_six_transactions_the_payer_alone_signs() {
    let scheme = SchemeId::Mayo2;
    let (node, payer) = node();
    let key = new_key(scheme);
    let account = address(&PROGRAM_ID, scheme, &key.public).unwrap();
    let before = node.chain().balance(&payer.pubkey());
    let mut landed = Vec::new();
    for step in 1..=6 {
        let (_, mut one) = create_steps(&node, &payer, &key, 1);
        let one = one.pop().unwrap_or_else(|| panic!("step {step}"));
        println!(
            "MAYO-2 Initialize, transaction {step} of 6: {} CU, {} bytes, account {} bytes",
            one.compute_units,
            one.size,
            node.chain().data(&account).len()
        );
        assert!(one.compute_units < u64::from(MAX_CU_LIMIT), "step {step}");
        landed.push(one);
        let state = initialize_state(&node, &key);
        if step < 6 {
            assert_eq!(
                state,
                InitializeState::Unfinished { left: 6 - step },
                "after {step}"
            );
            assert!(matches!(
                wallet_account(&node, &key),
                WalletAccount::Unfinished { .. }
            ));
        } else {
            assert_eq!(state, InitializeState::Created);
        }
    }
    // Nothing is left to send.
    assert!(pollster::block_on(wallet_flows::vector::initialize_step(
        &node,
        payer.pubkey(),
        &wallet_core::vector::WalletKeys::new(scheme, &key.public).unwrap(),
        None
    ))
    .unwrap()
    .is_none());
    let spent = before - node.chain().balance(&payer.pubkey());
    let chain = node.chain();
    let held = read(&chain, &account);
    assert_eq!(held.scheme, scheme);
    assert_ne!(held.nonce, [0; 32]);
    assert_eq!(chain.data(&account).len(), scheme.account_len());
    assert_eq!(
        held.identity().unwrap(),
        stored_identity(scheme, &key.public).unwrap()
    );
    assert_eq!(held.current_key(), Some(key.public.as_slice()));
    let rent = chain.rent(scheme.account_len());
    println!(
        "MAYO-2 account: {} bytes, rent {rent} lamports, paid {spent} in all",
        scheme.account_len()
    );
    assert!(
        spent >= rent && spent < rent + 6 * 10_000,
        "spent {spent}, rent {rent}"
    );
}

/// A creation that stopped after some of its transactions, sent by this
/// device or by anyone else for this key, is finished from where the chain
/// has it, by the transactions still to come and no more.
#[test]
fn a_mayo2_creation_that_stopped_goes_on_from_the_chain() {
    let scheme = SchemeId::Mayo2;
    for stopped in [1, 2, 5] {
        let (node, payer) = node();
        let key = new_key(scheme);
        // Someone else began it: the first transactions as the app makes
        // them, paid by another payer.
        let other = KeypairSigner::new_random();
        node.chain().fund(&other.pubkey(), 10 * SOL);
        let (account, landed) = create_steps(&node, &other, &key, stopped);
        assert_eq!(landed.len(), stopped);
        assert_eq!(
            initialize_state(&node, &key),
            InitializeState::Unfinished { left: 6 - stopped }
        );
        // A run that begins here counts from here, and finishes it.
        let first = pollster::block_on(wallet_flows::vector::initialize_step(
            &node,
            payer.pubkey(),
            &wallet_core::vector::WalletKeys::new(scheme, &key.public).unwrap(),
            None,
        ))
        .unwrap()
        .unwrap();
        assert_eq!(
            (first.step, first.of, first.finishes),
            (1, 6 - stopped, true)
        );
        let (_, rest) = create_steps(&node, &payer, &key, usize::MAX);
        assert_eq!(rest.len(), 6 - stopped, "after {stopped}");
        assert_eq!(initialize_state(&node, &key), InitializeState::Created);
        let chain = node.chain();
        assert_eq!(
            read(&chain, &account).identity().unwrap(),
            stored_identity(scheme, &key.public).unwrap()
        );
    }
}

/// What the verifier of `scheme` answers, on chain, a `Verify` of `data`
/// for an account that holds `identity`: the error of its instruction, as
/// the runtime names it.
fn verified_on_chain(
    chain: &mut Chain,
    payer: &KeypairSigner,
    scheme: SchemeId,
    identity: &[u8],
    message: &[u8; 32],
    data: &[u8],
) -> Result<(), String> {
    let account = KeypairSigner::new_random().pubkey();
    let mut bytes = vec![0u8; HEADER_LEN];
    bytes.extend_from_slice(identity);
    chain.plant(account, PROGRAM_ID, bytes);
    let verify = Instruction {
        program_id: scheme.verifier(),
        accounts: vec![
            AccountMeta::new_readonly(account, false),
            AccountMeta::new_readonly(Pubkey::new_from_array(*message), false),
        ],
        data: data.to_vec(),
    };
    let sent = chain.send_with(
        &[payer],
        vec![verify],
        ComputeBudgetSpec {
            cu_limit: Some(MAX_CU_LIMIT),
            ..ComputeBudgetSpec::default()
        },
    );
    chain.remove(&account);
    sent.map(|_| ())
        .map_err(|failure| format!("{:?}", failure.err))
}

/// Airlock's check of a signature ([`verifier_check`]) and the deployed
/// verifier, given the same account and the same `Verify`, give the same
/// answer: each scheme's signature accepted, and every rule the program
/// holds it to refused with the program's own error.
#[test]
fn the_check_here_and_each_deployed_verifier_answer_the_same() {
    let mut chain = Chain::new();
    let payer = KeypairSigner::new_random();
    chain.fund(&payer.pubkey(), 10 * SOL);
    let message = [0x5a; 32];
    let other = [0x11; 32];
    let keeps = |signature: &[u8]| verify_data(&[], signature);
    // The scheme, the identity the account holds, the `Verify`'s data, and
    // the error the program answers, if any.
    type Case = (SchemeId, Vec<u8>, Vec<u8>, Option<&'static str>);
    let mut cases: Vec<Case> = Vec::new();

    let ed = new_key(SchemeId::Ed25519);
    let signature = ed.sign(0, &message);
    let mut small_order = vec![0u8; 32];
    small_order[0] = 1;
    let mut forgery = vec![0u8; 64];
    forgery[0] = 1;
    cases.extend([
        (
            SchemeId::Ed25519,
            ed.public.clone(),
            keeps(&signature),
            None,
        ),
        (
            SchemeId::Ed25519,
            ed.public.clone(),
            keeps(&ed.sign(0, &other)),
            Some("MissingRequiredSignature"),
        ),
        (
            SchemeId::Ed25519,
            small_order,
            keeps(&forgery),
            Some("MissingRequiredSignature"),
        ),
        (
            SchemeId::Ed25519,
            ed.public.clone(),
            verify_data(&new_key(SchemeId::Ed25519).public, &signature),
            Some("InvalidInstructionData"),
        ),
        (
            SchemeId::Ed25519,
            ed.public[..31].to_vec(),
            keeps(&signature),
            Some("InvalidAccountData"),
        ),
        // A signature a byte short or long.
        (
            SchemeId::Ed25519,
            ed.public.clone(),
            keeps(&signature[..63]),
            Some("InvalidInstructionData"),
        ),
        (
            SchemeId::Ed25519,
            ed.public.clone(),
            keeps(&[&signature[..], &[0]].concat()),
            Some("InvalidInstructionData"),
        ),
        // A flag other than keep (0) or next key (1), and no data at all.
        (
            SchemeId::Ed25519,
            ed.public.clone(),
            [&[2u8][..], &signature].concat(),
            Some("InvalidInstructionData"),
        ),
        (
            SchemeId::Ed25519,
            ed.public.clone(),
            Vec::new(),
            Some("InvalidInstructionData"),
        ),
        // A second encoding of the identity point, y = p + 1, and negative
        // zero: no key either can sign for.
        (
            SchemeId::Ed25519,
            [&[0xee][..], &[0xff; 30], &[0x7f]].concat(),
            keeps(&forgery),
            Some("MissingRequiredSignature"),
        ),
        (
            SchemeId::Ed25519,
            [&[1][..], &[0; 30], &[0x80]].concat(),
            keeps(&forgery),
            Some("MissingRequiredSignature"),
        ),
    ]);

    let falcon = new_key(SchemeId::Falcon512);
    let identity = initial_key(SchemeId::Falcon512, &falcon.public).unwrap();
    let signature = falcon.sign(0, &message);
    let mut not_a_key = identity.clone();
    let last = not_a_key.len() - 2;
    not_a_key[last..].copy_from_slice(&u16::MAX.to_le_bytes());
    cases.extend([
        (
            SchemeId::Falcon512,
            identity.clone(),
            keeps(&signature),
            None,
        ),
        (
            SchemeId::Falcon512,
            identity.clone(),
            keeps(&falcon.sign(0, &other)),
            Some("MissingRequiredSignature"),
        ),
        (
            SchemeId::Falcon512,
            identity.clone(),
            keeps(&signature[..signature.len() - 1]),
            Some("InvalidInstructionData"),
        ),
        (
            SchemeId::Falcon512,
            not_a_key,
            keeps(&signature),
            Some("InvalidAccountData"),
        ),
        // A Falcon-512 account keeps its key: a Verify that names a next
        // one is refused.
        (
            SchemeId::Falcon512,
            identity.clone(),
            verify_data(&identity, &signature),
            Some("InvalidInstructionData"),
        ),
    ]);

    let mldsa = new_key(SchemeId::MlDsa44);
    let identity = stored_identity(SchemeId::MlDsa44, &mldsa.public).unwrap();
    let signature = mldsa.sign(0, &message);
    let mut flipped = signature.clone();
    flipped[1000] ^= 1;
    let mut hints = signature.clone();
    hints[2419] = 81;
    cases.extend([
        (SchemeId::MlDsa44, identity.clone(), keeps(&signature), None),
        (
            SchemeId::MlDsa44,
            identity.clone(),
            keeps(&flipped),
            Some("MissingRequiredSignature"),
        ),
        (
            SchemeId::MlDsa44,
            identity.clone(),
            keeps(&hints),
            Some("MissingRequiredSignature"),
        ),
        // A next key as long as the account's identity would not fit a
        // transaction: one of another length is refused the same way.
        (
            SchemeId::MlDsa44,
            identity.clone(),
            [&[1u8][..], &[7; 32], &signature].concat(),
            Some("InvalidInstructionData"),
        ),
        (
            SchemeId::MlDsa44,
            identity[..identity.len() - 4].to_vec(),
            keeps(&signature),
            Some("InvalidAccountData"),
        ),
        // The public key alone, as the old program kept it.
        (
            SchemeId::MlDsa44,
            mldsa.public.clone(),
            keeps(&signature),
            Some("InvalidAccountData"),
        ),
        // A signature a byte short.
        (
            SchemeId::MlDsa44,
            identity.clone(),
            keeps(&signature[..signature.len() - 1]),
            Some("InvalidInstructionData"),
        ),
    ]);

    let mayo = new_key(SchemeId::Mayo2);
    let identity = stored_identity(SchemeId::Mayo2, &mayo.public).unwrap();
    let signature = mayo.sign(0, &message);
    let mut flipped = signature.clone();
    flipped[100] ^= 1;
    let mut salt = signature.clone();
    salt[238] ^= 0x80;
    // Another key's prepared key after this key: what the program computes
    // on chain cannot be this, but the check is the program's own.
    let swapped = [
        &mayo.public[..],
        &stored_identity(SchemeId::Mayo2, &new_key(SchemeId::Mayo2).public).unwrap()
            [SchemeId::Mayo2.key_len()..],
    ]
    .concat();
    cases.extend([
        (SchemeId::Mayo2, identity.clone(), keeps(&signature), None),
        (
            SchemeId::Mayo2,
            identity.clone(),
            keeps(&mayo.sign(0, &other)),
            Some("MissingRequiredSignature"),
        ),
        (
            SchemeId::Mayo2,
            identity.clone(),
            keeps(&flipped),
            Some("MissingRequiredSignature"),
        ),
        (
            SchemeId::Mayo2,
            identity.clone(),
            keeps(&salt),
            Some("MissingRequiredSignature"),
        ),
        (
            SchemeId::Mayo2,
            swapped,
            keeps(&signature),
            Some("MissingRequiredSignature"),
        ),
        // A MAYO-2 account keeps its key: a next key is refused.
        (
            SchemeId::Mayo2,
            identity.clone(),
            verify_data(&mayo.public, &signature),
            Some("InvalidInstructionData"),
        ),
        // The identity short by a word, or the public key alone.
        (
            SchemeId::Mayo2,
            identity[..identity.len() - 8].to_vec(),
            keeps(&signature),
            Some("InvalidAccountData"),
        ),
        (
            SchemeId::Mayo2,
            mayo.public.clone(),
            keeps(&signature),
            Some("InvalidAccountData"),
        ),
        // The identity long by a word.
        (
            SchemeId::Mayo2,
            [&identity[..], &[0; 8]].concat(),
            keeps(&signature),
            Some("InvalidAccountData"),
        ),
        // A tag that is neither "keeps its key" (0) nor "a next key" (1).
        (
            SchemeId::Mayo2,
            identity.clone(),
            [&[2u8][..], &signature].concat(),
            Some("InvalidInstructionData"),
        ),
        // A signature a byte short or long, and no data at all.
        (
            SchemeId::Mayo2,
            identity.clone(),
            keeps(&signature[..signature.len() - 1]),
            Some("InvalidInstructionData"),
        ),
        (
            SchemeId::Mayo2,
            identity.clone(),
            keeps(&[&signature[..], &[0]].concat()),
            Some("InvalidInstructionData"),
        ),
        (
            SchemeId::Mayo2,
            identity.clone(),
            Vec::new(),
            Some("InvalidInstructionData"),
        ),
    ]);

    let xmss = new_key(SchemeId::Xmss);
    let at = |leaf| xmss_next_key(&xmss.public, leaf).unwrap();
    let next = new_key(SchemeId::Xmss);
    let rotated = |leaf| xmss_next_key(&next.public, leaf).unwrap();
    let last = XMSS_LEAVES - 1;
    cases.extend([
        (
            SchemeId::Xmss,
            at(5),
            verify_data(&at(6), &xmss.sign(5, &message)),
            None,
        ),
        (
            SchemeId::Xmss,
            at(5),
            verify_data(&at(5), &xmss.sign(4, &message)),
            Some("Custom(0)"),
        ),
        (
            SchemeId::Xmss,
            at(5),
            verify_data(&at(7), &xmss.sign(5, &message)),
            Some("InvalidInstructionData"),
        ),
        (
            SchemeId::Xmss,
            at(5),
            keeps(&xmss.sign(5, &message)),
            Some("InvalidInstructionData"),
        ),
        (
            SchemeId::Xmss,
            at(last),
            verify_data(&at(last + 1), &xmss.sign(last, &message)),
            Some("Custom(1)"),
        ),
        (
            SchemeId::Xmss,
            at(5),
            verify_data(&at(6), &xmss.sign(5, &other)),
            Some("MissingRequiredSignature"),
        ),
        // A rotation: another key, at its leaf 0, and at any other leaf.
        (
            SchemeId::Xmss,
            at(5),
            verify_data(&rotated(0), &xmss.sign(5, &message)),
            None,
        ),
        (
            SchemeId::Xmss,
            at(5),
            verify_data(&rotated(3), &xmss.sign(5, &message)),
            Some("InvalidInstructionData"),
        ),
        // An identity or a signature a byte short, and a next key too short
        // to be one.
        // A `Verify`'s next key is read at the identity's length, so with
        // an identity a byte short the signature after it is a byte long.
        (
            SchemeId::Xmss,
            at(5)[..44].to_vec(),
            verify_data(&at(6), &xmss.sign(5, &message)),
            Some("InvalidInstructionData"),
        ),
        (
            SchemeId::Xmss,
            at(5),
            verify_data(&at(6), &xmss.sign(5, &message)[..1036]),
            Some("InvalidInstructionData"),
        ),
        (
            SchemeId::Xmss,
            at(5),
            verify_data(&at(6)[..44], &xmss.sign(5, &message)),
            Some("InvalidInstructionData"),
        ),
    ]);

    for (index, (scheme, identity, data, expected)) in cases.iter().enumerate() {
        let here = verifier_check(*scheme, identity, &message, data)
            .map_err(|error| format!("InstructionError(0, {error:?})"));
        let there = verified_on_chain(&mut chain, &payer, *scheme, identity, &message, data);
        assert_eq!(here, there, "{scheme:?}, case {index}");
        assert_eq!(
            here.err(),
            expected.map(|error| format!("InstructionError(0, {error})")),
            "{scheme:?}, case {index}"
        );
    }
}

/// The program's `Migrate`, signed by the account's key inside a
/// `Passthrough`, gives the account a key of another scheme. The app does
/// not sign for it after: the account says what happened.
#[test]
fn an_account_migrated_to_another_scheme_is_named_so_and_not_signed_for() {
    let (node, payer) = node();
    let ed = new_key(SchemeId::Ed25519);
    let (account, _) = create(&node, &payer, &ed);
    let xmss = new_key(SchemeId::Xmss);
    migrate(&node, &payer, &ed, &account, &xmss);
    let chain = node.chain();
    let held = read(&chain, &account);
    assert_eq!(held.scheme, SchemeId::Xmss);
    assert!(held.holds(&xmss.public));
    assert_eq!(
        held.check_for(SchemeId::Ed25519, &ed.public),
        Err(VectorError::Migrated {
            was: "Ed25519",
            article: "an",
            now: "XMSS"
        })
    );
    drop(chain);
    let state = pollster::block_on(wallet_flows::vector::initialize_state(
        &node,
        &wallet_core::vector::WalletKeys::new(SchemeId::Ed25519, &ed.public).unwrap(),
    ))
    .unwrap();
    assert!(
        matches!(&state, InitializeState::Unusable(why) if why.contains("now uses another scheme")),
        "{state:?}"
    );

    // An advance the old key signs, as the app would have built it, is
    // refused by the program: the account's verifier is another.
    let mut chain = node.chain();
    let receiver = KeypairSigner::new_random().pubkey();
    let part = Part {
        key: &ed,
        first: &ed.public,
        leaf: 0,
        next_key: Vec::new(),
        nonce: held.nonce,
    };
    let zeros = vec![vec![0; 64]];
    let pending = instructions(
        &[part],
        &zeros,
        &PENDING_MESSAGE,
        &[pay(&account, &receiver, SOL / 4)],
        NEVER_EXPIRES,
    );
    let message = advance_message(&pending, &payer.pubkey(), &[held.nonce]).unwrap();
    let part = Part {
        key: &ed,
        first: &ed.public,
        leaf: 0,
        next_key: Vec::new(),
        nonce: held.nonce,
    };
    let built = instructions(
        &[part],
        &[ed.sign(0, &message)],
        &message,
        &[pay(&account, &receiver, SOL / 4)],
        NEVER_EXPIRES,
    );
    let wire = compile(&chain, &payer, built);
    assert!(chain.send_wire(&wire).is_err());
    assert_eq!(chain.balance(&receiver), 0);
}

/// Send the program's `Migrate` of `account`, which `key` holds now, to
/// `to`'s key and verifier: `VectorSigner::migrate` of the client crate,
/// `Initialize`'s accounts with the account a signer and the new key's
/// initial key, inside a `Passthrough` signing as the account. An XMSS key
/// signs with the leaf the chain has next.
fn migrate(node: &Node, payer: &KeypairSigner, key: &Key, account: &Pubkey, to: &Key) {
    let mut chain = node.chain();
    let slot = read(&chain, account).created + 1;
    chain.warp(slot);
    let migrate = Instruction {
        program_id: PROGRAM_ID,
        accounts: vec![
            AccountMeta::new(payer.pubkey(), true),
            AccountMeta::new(*account, true),
            AccountMeta::new_readonly(solana_system_interface::program::ID, false),
            AccountMeta::new_readonly(to.scheme.verifier(), false),
        ],
        data: [&[7u8][..], &initial_key(to.scheme, &to.public).unwrap()].concat(),
    };
    let part = match key.scheme {
        SchemeId::Xmss => {
            let leaf = read(&chain, account).next_leaf().unwrap();
            Part {
                key,
                first: &key.public,
                leaf,
                next_key: xmss_next_key(&key.public, leaf + 1).unwrap(),
                nonce: read(&chain, account).nonce,
            }
        }
        SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => {
            keeping(&chain, key, account)
        }
    };
    let (wire, _) = authorized_as(
        &chain,
        payer,
        &[part],
        &[migrate],
        NEVER_EXPIRES,
        RunsAs::Account,
    );
    chain
        .send_wire(&wire)
        .unwrap_or_else(|failure| panic!("migrate: {}", logs(&failure)));
}

/// What the app reads at the address of the wallet of `key`.
fn wallet_account(node: &Node, key: &Key) -> WalletAccount {
    let account = address(&PROGRAM_ID, key.scheme, &key.public).unwrap();
    let raw = node.chain().account(&account);
    WalletAccount::read(&PROGRAM_ID, raw.as_ref(), key.scheme, &key.public)
}

fn initialize_state(node: &Node, key: &Key) -> InitializeState {
    pollster::block_on(wallet_flows::vector::initialize_state(
        node,
        &wallet_core::vector::WalletKeys::new(key.scheme, &key.public).unwrap(),
    ))
    .unwrap()
}

/// SOL anyone sent to an account's address before it exists is no account:
/// the app offers Initialize, and the program creates the account around
/// it, funding only what the rent still lacks.
#[test]
fn an_address_that_holds_sol_before_its_account_exists_is_created_all_the_same() {
    for (scheme, sent) in [
        (SchemeId::Ed25519, SOL / 100),
        (SchemeId::MlDsa44, SOL / 100),
        (SchemeId::Mayo2, SOL / 100),
        // More than its rent: the account is made around it all the same.
        (SchemeId::Mayo2, SOL),
    ] {
        let (node, payer) = node();
        let key = new_key(scheme);
        let account = address(&PROGRAM_ID, scheme, &key.public).unwrap();
        node.chain().fund(&account, sent);
        assert_eq!(
            wallet_account(&node, &key),
            WalletAccount::Absent,
            "{scheme:?}"
        );
        assert_eq!(
            initialize_state(&node, &key),
            InitializeState::Absent,
            "{scheme:?}"
        );

        create(&node, &payer, &key);
        let chain = node.chain();
        let rent = chain.rent(scheme.account_len());
        assert_eq!(chain.balance(&account), rent.max(sent), "{scheme:?}");
        assert_eq!(
            chain.data(&account).len(),
            scheme.account_len(),
            "{scheme:?}"
        );
        drop(chain);
        assert!(
            matches!(wallet_account(&node, &key), WalletAccount::Ready(_)),
            "{scheme:?}"
        );
        assert_eq!(
            initialize_state(&node, &key),
            InitializeState::Created,
            "{scheme:?}"
        );
    }
}

/// The program's `Migrate`, run on chain, to another key of the same
/// verifier and to another verifier's key that takes more than one call:
/// what the app reads after, and what it refuses. The address and its seed
/// stay the wallet's, so only the verifier and the key the account holds
/// tell a moved account from the wallet's own.
#[test]
fn an_account_moved_on_chain_finished_or_not_is_read_as_moved_and_not_acted_for() {
    // An Ed25519 account given another Ed25519 key: complete at once.
    let (node, payer) = node();
    let ed = new_key(SchemeId::Ed25519);
    let (account, _) = create(&node, &payer, &ed);
    let other = new_key(SchemeId::Ed25519);
    migrate(&node, &payer, &ed, &account, &other);
    let held = read(&node.chain(), &account);
    assert_eq!(held.scheme, SchemeId::Ed25519);
    assert!(held.holds(&other.public));
    assert_eq!(
        wallet_account(&node, &ed),
        WalletAccount::Moved {
            now: Some(SchemeId::Ed25519)
        }
    );
    assert_eq!(
        held.check_for(SchemeId::Ed25519, &ed.public),
        Err(VectorError::Migrated {
            was: "Ed25519",
            article: "an",
            now: "Ed25519"
        })
    );
    assert!(matches!(
        initialize_state(&node, &ed),
        InitializeState::Unusable(why) if why.contains("moved to another Ed25519 key")
    ));
    // A transfer wrapped for the account as the wallet knew it: the
    // context the app reads from the chain names the other key, and the
    // old key signs nothing for it.
    let receiver = KeypairSigner::new_random().pubkey();
    let site = {
        let chain = node.chain();
        let compiled = compile_v1_budget(
            payer.pubkey(),
            vec![pay(&account, &receiver, SOL / 4)],
            None,
            Some(chain.latest_blockhash()),
            ComputeBudgetSpec::default(),
        )
        .unwrap();
        decode_v1_transaction(&compiled.wire).unwrap()
    };
    let wire = wrap_for_vector(
        &site,
        &[VectorWrap {
            account,
            scheme: SchemeId::Ed25519,
            nonce: held.nonce,
            next_key: None,
        }],
        payer.pubkey(),
        node.chain().latest_blockhash(),
        held.created + 10,
    )
    .unwrap();
    let wrapped = decode_v1_transaction(&wire).unwrap();
    let known =
        pollster::block_on(wallet_flows::vector::read_context(&node, &wrapped, &[])).unwrap();
    let old_key = VectorKey {
        account,
        signer: new_key_from(&ed),
        leaf: None,
        salt: None,
        reserved_for: None,
        next_key: None,
    };
    assert!(matches!(
        sign_vector_authorizations(&wire, &[old_key], &AuthContext { vector: &known }),
        Err(SignError::Vector(VectorError::Migrated {
            was: "Ed25519",
            article: "an",
            now: "Ed25519"
        }))
    ));

    // An Ed25519 account given an ML-DSA-44 key: `Migrate` stores the key
    // and grows the account as far as one call can, and leaves its nonce
    // cleared until `Initialize`s continue it.
    let ed = new_key(SchemeId::Ed25519);
    let (account, _) = create(&node, &payer, &ed);
    let ml = new_key(SchemeId::MlDsa44);
    migrate(&node, &payer, &ed, &account, &ml);
    let raw = node.chain().account(&account).unwrap();
    assert_eq!(&raw.data[..32], &[0; 32]);
    assert!(raw.data.len() < SchemeId::MlDsa44.account_len());
    assert_eq!(&raw.data[64..96], SchemeId::MlDsa44.verifier().as_ref());
    assert_eq!(
        wallet_account(&node, &ed),
        WalletAccount::Moved {
            now: Some(SchemeId::MlDsa44)
        }
    );
    assert!(!VectorAccount::finishes_with(
        &PROGRAM_ID,
        &raw,
        SchemeId::Ed25519,
        &ed.public
    ));
    assert!(matches!(
        initialize_state(&node, &ed),
        InitializeState::Unusable(why) if why.contains("now uses another scheme, ML-DSA-44")
    ));
}

/// The key of the Vector wallet `wallet` of `desk`, as [`Key`].
fn desk_key(desk: &Desk, wallet: wallet_core::WalletId) -> Key {
    let record = desk.wallets.iter().find(|it| it.id == wallet).unwrap();
    let settings = record.kind.vector_settings().unwrap();
    Key {
        scheme: settings.scheme,
        public: settings.key.to_vec(),
        signer: VectorSigner::from_record(&desk.wallets, wallet).unwrap(),
    }
}

/// An account moved by `Migrate` after the app built a transaction for it
/// and before its key signs: the context of the build still names the
/// wallet's scheme, key and nonce, and the chain does not. Signing reads the
/// chain and refuses, before an XMSS key records a leaf; the device that
/// sends refuses too, for a device that signed with no node and could not
/// tell, and with no build context or a note with no keys: the account's own
/// seed says it moved. Moves to another scheme left part way, to another key
/// of the same scheme (Ed25519, ML-DSA-44 and MAYO-2 left part way, and
/// Falcon-512, whose account keeps only a prepared key), from XMSS to
/// Falcon-512, and from MAYO-2 to Ed25519.
#[test]
fn an_account_moved_between_build_and_sign_is_refused_and_no_leaf_is_spent() {
    let mut desk = Desk::new();
    let ed = desk.add_vector("Ed25519", true);
    let ed_again = desk.add_vector("Ed25519 again", true);
    let mldsa = desk.add_mldsa("ML-DSA-44");
    let falcon = desk.add_falcon("Falcon-512");
    let xmss = desk.add_xmss("XMSS");
    let mayo2 = desk.add_mayo2("MAYO-2");
    let mayo2_again = desk.add_mayo2("MAYO-2 again");
    let receiver = KeypairSigner::new_random().pubkey();
    let built = |desk: &Desk, address: Pubkey| {
        desk.rebuild(
            address,
            vec![solana_system_interface::instruction::transfer(
                &address,
                &receiver,
                SOL / 10,
            )],
        )
    };
    let cases = [
        (
            ed.wallet,
            ed.account,
            ed.address,
            SchemeId::MlDsa44,
            "now uses another scheme, ML-DSA-44",
        ),
        (
            ed_again.wallet,
            ed_again.account,
            ed_again.address,
            SchemeId::Ed25519,
            "moved to another Ed25519 key",
        ),
        (
            mldsa.wallet,
            mldsa.account,
            mldsa.address,
            SchemeId::MlDsa44,
            "moved to another ML-DSA-44 key",
        ),
        (
            falcon.wallet,
            falcon.account,
            falcon.address,
            SchemeId::Falcon512,
            "moved to another Falcon-512 key",
        ),
        (
            xmss.wallet,
            xmss.account,
            xmss.address,
            SchemeId::Falcon512,
            "now uses another scheme, Falcon-512",
        ),
        (
            mayo2.wallet,
            mayo2.account,
            mayo2.address,
            SchemeId::Mayo2,
            "moved to another MAYO-2 key",
        ),
        (
            mayo2_again.wallet,
            mayo2_again.account,
            mayo2_again.address,
            SchemeId::Ed25519,
            "made as a MAYO-2 account and now uses another scheme, Ed25519",
        ),
    ];
    for (wallet, account, address, to, said) in cases {
        let key = desk_key(&desk, wallet);
        let adapted = built(&desk, address);
        let tx = decode_v1_transaction(&adapted.wire).unwrap();
        // Not moved yet: nothing to refuse at sending.
        let now = pollster::block_on(wallet_flows::vector::read_context(
            &desk.node,
            &tx,
            &adapted.context,
        ))
        .unwrap();
        assert_eq!(moved_signer(&tx, &adapted.context, &now), None, "{to:?}");

        let leaf_before = desk.leaf_marks.next_leaf(&account, &key.public);
        let to_key = new_key(to);
        if key.scheme == SchemeId::MlDsa44 || to == SchemeId::Mayo2 {
            // Its signature and the new key make one transaction too large
            // for `migrate` here (a MAYO-2 key alone is 2,928 bytes): what
            // `Migrate` leaves part way, written in.
            let initial = initial_key(to, &to_key.public).unwrap();
            desk.chain().patch_data(&account, |data| {
                data[..32].fill(0);
                data[HEADER_LEN..HEADER_LEN + initial.len()].copy_from_slice(&initial);
            });
        } else {
            migrate(&desk.node, &desk.payer, &key, &account, &to_key);
        }
        let raw = desk.chain().account(&account).unwrap();
        let unfinished = raw.data[..32] == [0; 32];
        assert_eq!(
            unfinished,
            matches!(to, SchemeId::MlDsa44 | SchemeId::Mayo2),
            "{to:?}"
        );

        let refused = desk.sign(&adapted.wire, &adapted.context).unwrap_err();
        assert!(refused.contains(said), "{to:?}: {refused}");
        assert_eq!(
            desk.leaf_marks.next_leaf(&account, &key.public),
            leaf_before,
            "{to:?}: a leaf was recorded"
        );
        // What the device that sends reads before it sends.
        let now = pollster::block_on(wallet_flows::vector::read_context(
            &desk.node,
            &tx,
            &adapted.context,
        ))
        .unwrap();
        let moved = moved_signer(&tx, &adapted.context, &now).expect("moved");
        assert!(moved.to_string().contains(said), "{to:?}: {moved}");
        assert!(
            pollster::block_on(wallet_flows::vector::refuse_moved_signers(
                &desk.node,
                &tx,
                &adapted.context,
            ))
            .is_err(),
            "{to:?}"
        );
        // With nothing from the build, as after a signed transaction is read
        // back from another device, and with a note, which has no keys.
        for told in [Vec::new(), note(&adapted.context)] {
            let refused = pollster::block_on(wallet_flows::vector::refuse_moved_signers(
                &desk.node, &tx, &told,
            ))
            .expect_err("moved");
            assert!(refused.contains(said), "{to:?}: {refused}");
        }
    }
    assert_eq!(desk.chain().balance(&receiver), 0);
}

/// `key`'s signer again, as a second device holding the same key would.
fn new_key_from(key: &Key) -> VectorSigner {
    match &key.signer {
        VectorSigner::Ed25519(signer) => {
            VectorSigner::Ed25519(KeypairSigner::from_seed(&signer.seed_bytes()).unwrap())
        }
        _ => panic!("only an Ed25519 key is signed again here"),
    }
}

/// `Withdraw` takes SOL from the account itself, never below its rent.
#[test]
fn a_withdraw_below_the_accounts_rent_is_refused() {
    let (node, payer) = node();
    let key = new_key(SchemeId::Ed25519);
    let (account, _) = create(&node, &payer, &key);
    let receiver = KeypairSigner::new_random().pubkey();
    let mut chain = node.chain();
    let slot = read(&chain, &account).created + 1;
    chain.warp(slot);
    chain.fund(&account, SOL);
    let held = chain.balance(&account);
    let rent = chain.rent(SchemeId::Ed25519.account_len());
    let send = |chain: &mut Chain, lamports| {
        let inner = [withdraw(SchemeId::Ed25519, &key.public, &receiver, lamports).unwrap()];
        let part = keeping(chain, &key, &account);
        let (wire, _) = authorized_as(
            chain,
            &payer,
            &[part],
            &inner,
            NEVER_EXPIRES,
            RunsAs::Account,
        );
        chain.send_wire(&wire)
    };
    let failure = send(&mut chain, held - rent + 1).unwrap_err();
    assert!(
        logs(&failure).contains("insufficient funds")
            || logs(&failure).contains("InsufficientFunds"),
        "{}",
        logs(&failure)
    );
    send(&mut chain, held - rent).unwrap_or_else(|failure| panic!("{}", logs(&failure)));
    assert_eq!(chain.balance(&receiver), held - rent);
    assert_eq!(chain.balance(&account), rent);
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
        // What the account holds next: the XMSS key at the leaf after the
        // one that signs.
        let next_key = match scheme {
            SchemeId::Xmss => xmss_next_key(&key.public, 1).unwrap(),
            SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => {
                Vec::new()
            }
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
            SchemeId::Xmss => {
                assert!(after.holds(&key.public));
                assert_eq!(after.next_leaf(), Some(1));
            }
            SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => {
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
    instructions[last] = multi_passthrough(
        &[address(&PROGRAM_ID, key.scheme, &key.public).unwrap()],
        &large,
    )
    .unwrap();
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
            read(&chain, &account).identity().unwrap(),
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
fn an_xmss_account_closes_but_not_in_the_slot_it_was_created() {
    let (node, payer) = node();
    let scheme = SchemeId::Xmss;
    let key = new_key(scheme);
    let (account, _) = create(&node, &payer, &key);
    let receiver = KeypairSigner::new_random().pubkey();
    let mut chain = node.chain();
    // The account holds its rent; the wallet's SOL is at its address.
    let held = chain.balance(&account);
    let inner = [close(&account, &receiver)];
    let next_key = |leaf| xmss_next_key(&key.public, leaf).unwrap();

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
    // the receiver; the wallet's address keeps its SOL.
    let slot = read(&chain, &account).created + 1;
    chain.warp(slot);
    let part = Part {
        key: &key,
        first: &key.public,
        leaf: 1,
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
