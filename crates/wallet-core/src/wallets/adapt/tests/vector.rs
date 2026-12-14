//! Rebuilding for a Vector wallet: what is read, what is refused, and the
//! context signing for it needs.

use super::*;
use crate::review::signing::{signing_status_in, LocalKeys};
use crate::wallets::record::Authority;
use crate::wallets::relay::{authority_slots, AuthContext};
use crate::wallets::vector::{
    identity, read_advance, seed, xmss_next_key, ReadAdvance, SchemeId, AUTHORIZATION_SLOTS,
    HEADER_LEN, NEVER_EXPIRES, PROGRAM_ID,
};

/// The advance of the rebuilt transaction `wire`.
fn advance_of(wire: &[u8]) -> ReadAdvance {
    read_advance(&decode_v1_transaction(wire).unwrap().native_instructions()).unwrap()
}

/// The `valid_until` of the advance in `wire`.
fn expiry_of(wire: &[u8]) -> Option<u64> {
    Some(advance_of(wire).valid_until)
}

/// A Vector wallet whose key is on another device, paid for by the desk's
/// hot wallet: its id, its address (the system PDA) and its account.
pub(super) fn add_vector(d: &mut Desk, key: &KeypairSigner) -> (WalletId, Pubkey, Pubkey) {
    let mut wallet = WalletRecord::vector(
        "Quantum",
        SchemeId::Ed25519,
        PROGRAM_ID,
        key.pubkey().to_bytes().to_vec(),
        Authority::Outside,
    );
    wallet.kind.set_fee_payer(Some(d.payer_id));
    let found = (
        wallet.id,
        wallet.address().unwrap(),
        wallet.vector_account().unwrap(),
    );
    d.wallets.push(wallet);
    found
}

/// An account as the program writes it: created with `first`, holding
/// `current` (identities), at `nonce`.
fn account_data(scheme: SchemeId, first: &[u8], current: &[u8], nonce: [u8; 32]) -> RawAccount {
    let mut data = nonce.to_vec();
    data.extend_from_slice(&seed(scheme, first));
    data.extend_from_slice(scheme.verifier().as_ref());
    // The slot it was created in, its bump and its system PDA's.
    data.extend_from_slice(&1u64.to_le_bytes());
    data.extend_from_slice(&[255, 254]);
    data.resize(HEADER_LEN, 0);
    data.extend_from_slice(current);
    assert_eq!(data.len(), scheme.account_len());
    owned(PROGRAM_ID, data)
}

/// The account of `key` (as its holder has it) as the program writes it,
/// at `nonce`.
pub(super) fn vector_account(key: &[u8], scheme: SchemeId, nonce: [u8; 32]) -> RawAccount {
    let identity = identity(scheme, key).unwrap();
    account_data(scheme, &identity, &identity, nonce)
}

#[test]
fn a_transaction_for_a_vector_wallet_is_wrapped_with_the_account_as_read() {
    let mut d = desk();
    let key = KeypairSigner::new_random();
    let (_, address, account) = add_vector(&mut d, &key);
    let tx = site_tx(address);

    let plan = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
    assert_eq!(
        plan.asked(),
        vec![AskedWallet::Vector {
            wallet: "Quantum".into(),
            scheme: SchemeId::Ed25519,
            address,
        }]
    );
    assert_eq!(plan.accounts_to_read(), vec![account, clock().0]);
    // The site made the wallet pay. The hot wallet set for it does.
    assert_eq!(plan.fee_payer, d.payer.pubkey());

    let nonce = [6u8; 32];
    let read = [
        clock(),
        (
            account,
            vector_account(key.pubkey().as_ref(), SchemeId::Ed25519, nonce),
        ),
    ];
    let adapted = plan.build(&tx, &read, blockhash(2)).unwrap();
    assert_eq!(
        adapted.steps,
        vec![AdaptedStep::Vector {
            wallet: "Quantum".into(),
            scheme: SchemeId::Ed25519,
            address,
        }]
    );
    assert_eq!(adapted.context.len(), 1);
    assert_eq!(adapted.context[0].nonce, Some(nonce));
    assert_eq!(
        adapted.context[0].key.as_deref(),
        Some(key.pubkey().as_ref())
    );

    let rebuilt = decode_v1_transaction(&adapted.wire).unwrap();
    assert_eq!(signer_keys(&rebuilt), vec![d.payer.pubkey()]);
    assert_eq!(authority_slots(&rebuilt).len(), 1);
    // The authorization expires a while after the slot the node is at.
    assert_eq!(expiry_of(&adapted.wire), Some(SLOT + AUTHORIZATION_SLOTS));
    // The account's `Verify`, by its verifier, right before the `Advance`,
    // keeping its key and not signed yet.
    let advance = advance_of(&adapted.wire);
    assert_eq!(advance.accounts(), vec![account]);
    assert_eq!(advance.verifies(), advance.index - 1..advance.index);
    let signer = &advance.signers[0];
    assert_eq!(signer.verifier, SchemeId::Ed25519.verifier());
    assert_eq!(signer.next_key, None);
    assert!(!signer.signed());
    // The hot wallet waits for the account's key, which is elsewhere.
    let ctx = AuthContext {
        vector: &adapted.context,
    };
    let local = LocalKeys {
        keys: &[d.payer.pubkey()],
        vector: &[],
        devices: &[],
    };
    let status = signing_status_in(&rebuilt, &local, &ctx);
    assert_eq!(status.authorizations_elsewhere(), 1);
    assert!(status.waiting_for_authority);
    assert_eq!(status.signable, 0);
}

#[test]
fn an_account_that_cannot_sign_as_its_wallet_says_is_refused_before_wrapping() {
    let mut d = desk();
    let key = KeypairSigner::new_random();
    let (_, address, account) = add_vector(&mut d, &key);
    let tx = site_tx(address);
    let plan = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
    let build = |read: &[(Pubkey, RawAccount)]| plan.build(&tx, read, blockhash(2)).unwrap_err();
    let ours = key.pubkey().to_bytes();

    assert_eq!(build(&[]), AdaptError::NotInitialized("Quantum".into()));
    let mut foreign = vector_account(&ours, SchemeId::Ed25519, [0; 32]);
    foreign.owner = pk(66);
    assert!(matches!(
        build(&[(account, foreign)]),
        AdaptError::VectorAccount { .. }
    ));
    let other = vector_account(&[9; 32], SchemeId::Ed25519, [0; 32]);
    assert_eq!(
        build(&[(account, other)]),
        AdaptError::OtherKey("Quantum".into())
    );
}

#[test]
fn a_vector_wallet_and_a_programmatic_signer_share_one_rebuild() {
    let mut d = desk();
    let key = KeypairSigner::new_random();
    let (_, address, account) = add_vector(&mut d, &key);
    let both = decode_v1_transaction(
        &compile_v1(
            d.payer.pubkey(),
            vec![transfer(address, pk(2), 5), transfer(d.address, pk(3), 5)],
            None,
            Some(blockhash(1)),
        )
        .unwrap()
        .wire,
    )
    .unwrap();
    let plan = plan_adaptation(&both, &d.wallets, None).unwrap().unwrap();
    assert_eq!(plan.asked().len(), 2, "{:?}", plan.asked());
    let read = [
        clock(),
        d.nonce_account(),
        (
            account,
            vector_account(key.pubkey().as_ref(), SchemeId::Ed25519, [1; 32]),
        ),
    ];
    let adapted = plan.build(&both, &read, blockhash(2)).unwrap();
    assert!(
        matches!(
            adapted.steps.as_slice(),
            [AdaptedStep::Programmatic { .. }, AdaptedStep::Vector { .. }]
        ),
        "{:?}",
        adapted.steps
    );
    let rebuilt = decode_v1_transaction(&adapted.wire).unwrap();
    assert_eq!(authority_slots(&rebuilt).len(), 2);

    let plan = plan_adaptation(&site_tx(address), &d.wallets, None)
        .unwrap()
        .unwrap();
    assert_eq!(
        plan.clone().unless_vector_off(false),
        Err(AdaptError::VectorOff("Quantum".into()))
    );
    assert_eq!(plan.clone().unless_vector_off(true), Ok(plan));
    // A plan for another kind of wallet is not the setting's business.
    let other = plan_adaptation(&site_tx(d.address), &d.wallets, None)
        .unwrap()
        .unwrap();
    assert!(other.unless_vector_off(false).is_ok());
}

#[test]
fn an_mldsa_member_refuses_when_even_create_and_propose_do_not_fit() {
    let mut d = desk();
    let (public, _) = crate::wallets::vector::new_mldsa44_authority();
    let mut wallet = WalletRecord::vector(
        "Dilithium",
        SchemeId::MlDsa44,
        PROGRAM_ID,
        public.clone(),
        Authority::Outside,
    );
    wallet.kind.set_fee_payer(Some(d.payer_id));
    let address = wallet.address().unwrap();
    let account = wallet.vector_account().unwrap();
    let vector_id = wallet.id;
    d.wallets.push(wallet);
    let squad = d.add_squad(SquadsProgram::V4, vector_id);
    let vault = squad.vault(0);
    let payments: Vec<Instruction> = (0..40u8).map(|n| transfer(vault, pk(100 + n), 1)).collect();
    let wire = compile_v1(vault, payments, None, Some(blockhash(1)))
        .unwrap()
        .wire;
    let tx = decode_v1_transaction(&wire).unwrap();
    let plan = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
    let read = [
        clock(),
        squad_account(&squad, 1, 0, 0, &[(address, PERMISSION_ALL)]),
        (account, vector_account(&public, SchemeId::MlDsa44, [1; 32])),
    ];
    let error = plan.build(&tx, &read, blockhash(2)).unwrap_err();
    let message = error.to_string();
    assert!(
        message.contains("too large") && message.contains("bytes"),
        "{message}"
    );
}

#[test]
fn an_mldsa_member_still_executes_when_a_stacked_cu_estimate_would_have_exceeded() {
    let mut d = desk();
    let (public, _) = crate::wallets::vector::new_mldsa44_authority();
    let mut wallet = WalletRecord::vector(
        "Dilithium",
        SchemeId::MlDsa44,
        PROGRAM_ID,
        public.clone(),
        Authority::Outside,
    );
    wallet.kind.set_fee_payer(Some(d.payer_id));
    let address = wallet.address().unwrap();
    let account = wallet.vector_account().unwrap();
    let vector_id = wallet.id;
    d.wallets.push(wallet);
    let squad = d.add_squad(SquadsProgram::V4, vector_id);
    let vault = squad.vault(0);
    // Eight transfers used to trip a static "site CU + wrap overhead" check
    // above 1.4M and drop execute. The wrap caps at the maximum; simulation
    // sizes the limit afterwards, so execute stays when the bytes fit.
    let payments: Vec<Instruction> = (0..8u8).map(|n| transfer(vault, pk(100 + n), 1)).collect();
    let wire = compile_v1(vault, payments, None, Some(blockhash(1)))
        .unwrap()
        .wire;
    let tx = decode_v1_transaction(&wire).unwrap();
    let plan = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
    let read = [
        clock(),
        squad_account(&squad, 1, 0, 0, &[(address, PERMISSION_ALL)]),
        (account, vector_account(&public, SchemeId::MlDsa44, [1; 32])),
    ];
    let adapted = plan.build(&tx, &read, blockhash(2)).unwrap();
    assert!(
        matches!(
            &adapted.steps[0],
            AdaptedStep::Squads {
                voters,
                executor: Some(exec),
                held_back: None,
                ..
            } if voters == &[address] && exec == &address
        ),
        "{:?}",
        adapted.steps[0]
    );
    assert!(matches!(adapted.steps[1], AdaptedStep::Vector { .. }));
}

#[test]
fn a_multisig_acted_on_by_a_vector_wallet_proposes_through_its_advance() {
    let mut d = desk();
    let key = KeypairSigner::new_random();
    let (vector_id, address, account) = add_vector(&mut d, &key);
    let squad = d.add_squad(SquadsProgram::V4, vector_id);
    let vault = squad.vault(0);
    let plan = plan_adaptation(&site_tx(vault), &d.wallets, None)
        .unwrap()
        .unwrap();
    assert_eq!(
        plan.accounts_to_read(),
        vec![squad.address, account, clock().0]
    );
    let read = [
        clock(),
        squad_account(&squad, 1, 0, 0, &[(address, PERMISSION_ALL)]),
        (
            account,
            vector_account(key.pubkey().as_ref(), SchemeId::Ed25519, [1; 32]),
        ),
    ];
    let adapted = plan.build(&site_tx(vault), &read, blockhash(2)).unwrap();
    assert!(matches!(
        adapted.steps.as_slice(),
        [AdaptedStep::Squads { .. }, AdaptedStep::Vector { .. }]
    ));
    let rebuilt = decode_v1_transaction(&adapted.wire).unwrap();
    assert_eq!(signer_keys(&rebuilt), vec![d.payer.pubkey()]);
    assert_eq!(authority_slots(&rebuilt)[0].address, account);
}

/// An XMSS account created with `first`, holding `current` at `next_leaf`.
fn xmss_account(first: &[u8], current: &[u8], next_leaf: u32) -> RawAccount {
    account_data(
        SchemeId::Xmss,
        &xmss_next_key(first, 0).unwrap(),
        &xmss_next_key(current, next_leaf).unwrap(),
        [7; 32],
    )
}

/// What the rebuilt transaction's `Verify` names for the XMSS account
/// `account` to hold next: a key and the lowest leaf that may sign.
fn next_key_in(wire: &[u8], account: Pubkey) -> Vec<u8> {
    let advance = advance_of(wire);
    let signer = advance.signer(&account).unwrap();
    assert_eq!(signer.scheme, Some(SchemeId::Xmss));
    signer.next_key.clone().unwrap()
}

#[test]
fn an_xmss_wallet_rotates_only_when_few_leaves_are_left_and_never_into_the_key_it_holds() {
    let mut d = desk();
    let (first, next) = (vec![5u8; 41], vec![6u8; 41]);
    let mut wallet = WalletRecord::vector(
        "Leaves",
        SchemeId::Xmss,
        PROGRAM_ID,
        first.clone(),
        Authority::Outside,
    );
    wallet.kind.set_fee_payer(Some(d.payer_id));
    wallet.accept_vector_next_pubkey(next.clone()).unwrap();
    let address = wallet.address().unwrap();
    let account = wallet.vector_account().unwrap();
    d.wallets.push(wallet);
    let tx = site_tx(address);
    let plan = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
    let build = |held: &[u8], next_leaf: u32| {
        let read = [clock(), (account, xmss_account(&first, held, next_leaf))];
        plan.build(&tx, &read, blockhash(2))
    };

    // A next key is ready, but leaves are left: the `Verify` names the key
    // the account holds, at the leaf after the one it signs with, which is
    // the lowest the chain accepts.
    assert_eq!(
        next_key_in(&build(&first, 10).unwrap().wire, account),
        xmss_next_key(&first, 11).unwrap()
    );
    // An XMSS signature that lapsed could only be replaced by a second one
    // from the same leaf, so it never expires.
    assert_eq!(
        expiry_of(&build(&first, 10).unwrap().wire),
        Some(NEVER_EXPIRES)
    );
    // Past the threshold, the account moves to it, at its first leaf.
    assert_eq!(
        next_key_in(&build(&first, 250).unwrap().wire, account),
        xmss_next_key(&next, 0).unwrap()
    );
    // The account already holds it: rotating into it again is refused.
    assert!(matches!(
        build(&next, 250),
        Err(AdaptError::Message(text)) if text.contains("already holds the next key")
    ));
}

#[test]
fn a_raised_leaf_floor_names_a_leaf_above_the_chains() {
    let mut d = desk();
    let first = vec![5u8; 41];
    let mut wallet = WalletRecord::vector(
        "Floor",
        SchemeId::Xmss,
        PROGRAM_ID,
        first.clone(),
        Authority::Outside,
    );
    wallet.kind.set_fee_payer(Some(d.payer_id));
    let address = wallet.address().unwrap();
    let account = wallet.vector_account().unwrap();
    d.wallets.push(wallet);
    let tx = site_tx(address);
    let mut plan = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
    let read = [clock(), (account, xmss_account(&first, &first, 10))];
    let named = |plan: &AdaptPlan| {
        let adapted = plan.build(&tx, &read, blockhash(2)).unwrap();
        let floor = adapted.context[0].leaf_floor;
        (next_key_in(&adapted.wire, account), floor)
    };

    // A floor below the chain's changes nothing.
    plan.raise_leaf_floor(&account, 4);
    assert_eq!(named(&plan), (xmss_next_key(&first, 11).unwrap(), 10));
    // Above it, the key signs with that leaf, and the context says so.
    plan.raise_leaf_floor(&account, 17);
    assert_eq!(named(&plan), (xmss_next_key(&first, 18).unwrap(), 17));
    // It only rises.
    plan.raise_leaf_floor(&account, 12);
    assert_eq!(named(&plan).1, 17);
    // Another account is not touched.
    let mut other = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
    other.raise_leaf_floor(&Pubkey::new_unique(), 40);
    assert_eq!(named(&other).1, 10);

    // A floor of the key the account holds applies; one of a key it has
    // moved away from does not.
    let mut own = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
    own.raise_leaf_floor_of_key(&account, &[9u8; 41], 30);
    assert_eq!(named(&own).1, 10);
    own.raise_leaf_floor_of_key(&account, &first, 20);
    assert_eq!(named(&own), (xmss_next_key(&first, 21).unwrap(), 20));
}

#[test]
fn a_winternitz_wallet_always_moves_to_its_stored_next_key() {
    let mut d = desk();
    let (first, next) = (vec![5u8; 41], vec![6u8; 41]);
    let mut wallet = WalletRecord::vector(
        "Once",
        SchemeId::Winternitz,
        PROGRAM_ID,
        first.clone(),
        Authority::Outside,
    );
    wallet.kind.set_fee_payer(Some(d.payer_id));
    let address = wallet.address().unwrap();
    let account = wallet.vector_account().unwrap();
    let without = wallet.clone();
    wallet.accept_vector_next_pubkey(next.clone()).unwrap();
    d.wallets.push(wallet);
    let tx = site_tx(address);
    let read = [
        clock(),
        (
            account,
            vector_account(&first, SchemeId::Winternitz, [3; 32]),
        ),
    ];

    let adapted = plan_adaptation(&tx, &d.wallets, None)
        .unwrap()
        .unwrap()
        .build(&tx, &read, blockhash(2))
        .unwrap();
    let advance = advance_of(&adapted.wire);
    assert_eq!(advance.signers[0].next_key, Some(next));
    assert_eq!(advance.signers[0].scheme, Some(SchemeId::Winternitz));
    assert_eq!(advance.valid_until, NEVER_EXPIRES);

    // With no next key stored, nothing can be built.
    d.wallets.pop();
    d.wallets.push(without);
    let refused = plan_adaptation(&tx, &d.wallets, None)
        .unwrap()
        .unwrap()
        .build(&tx, &read, blockhash(2));
    assert!(matches!(
        refused,
        Err(AdaptError::Message(text)) if text.contains("Prepare the next public key")
    ));
}

/// Only the app's own close runs as a Vector account. A site's transaction
/// that names the account itself as a signer, a `Close` or anything else,
/// is not rebuilt for the wallet at all: nothing signs for the account, so
/// it stays unsignable. The close `wrap_close` builds is already wrapped,
/// and the account's key, held here, is what it waits for.
#[test]
fn only_the_apps_own_close_signs_as_the_account() {
    use crate::wallets::relay::{wrap_close, VectorContext, VectorWrap};
    use crate::wallets::vector::close;

    let mut d = desk();
    let key = KeypairSigner::new_random();
    let (_, _, account) = add_vector(&mut d, &key);
    let mut site_close = close(SchemeId::Ed25519, key.pubkey().as_ref(), &pk(9)).unwrap();
    site_close.accounts[0].is_signer = true;
    let site = decode_v1_transaction(
        &compile_v1(d.payer.pubkey(), vec![site_close], None, Some(blockhash(1)))
            .unwrap()
            .wire,
    )
    .unwrap();
    assert_eq!(plan_adaptation(&site, &d.wallets, None).unwrap(), None);

    let wrap = VectorWrap {
        account,
        scheme: SchemeId::Ed25519,
        key: key.pubkey().to_bytes().to_vec(),
        nonce: [6; 32],
        next_key: None,
    };
    let wire = wrap_close(&wrap, pk(9), d.payer.pubkey(), blockhash(2), SLOT).unwrap();
    let ours = decode_v1_transaction(&wire).unwrap();
    // Nothing to rebuild: it is ready for the account's key.
    assert_eq!(plan_adaptation(&ours, &d.wallets, None).unwrap(), None);
    let known = [VectorContext {
        account,
        scheme: SchemeId::Ed25519,
        nonce: Some([6; 32]),
        key: Some(key.pubkey().to_bytes().to_vec()),
        leaf_floor: 0,
    }];
    let local = LocalKeys {
        keys: &[d.payer.pubkey()],
        vector: &[account],
        devices: &[],
    };
    let status = signing_status_in(&ours, &local, &AuthContext { vector: &known });
    assert_eq!(status.authorizations_here(), 1);
    assert_eq!(status.authorizations_elsewhere(), 0);
    assert!(status.signable > 0);
}
