//! Moving a Vector wallet's account to another key with the program's
//! `Migrate`, as `wallet_flows::vector::migrate` builds it, against the
//! deployed programs: the move is signed by the key the account holds,
//! lands, is found among the keys the vault offered, and the wallet signs
//! from then on with the key it moved to, at the same address. A key whose
//! identity is longer than one `Initialize` grows is finished by the app's
//! own `Initialize`s first.

use crate::support::vector::{run, Desk};
use crate::support::SOL;
use solana_pubkey::Pubkey;
use wallet_core::vector::{MigrationTarget, SchemeId, VectorAccount, WalletAccount, PROGRAM_ID};
use wallet_core::{
    apply_local_signatures, signing_route, KeypairSigner, VaultData, WalletId, WalletSigner,
};
use wallet_flows::vector::{initialize_step, migrate, moved_to_which, CloseKeys};
use wallet_flows::FlowError;

const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

fn transfer(from: &Pubkey, to: &Pubkey, lamports: u64) -> wallet_core::Instruction {
    solana_system_interface::instruction::transfer(from, to, lamports)
}

fn read(desk: &Desk, account: &Pubkey) -> VectorAccount {
    VectorAccount::parse(&PROGRAM_ID, &desk.chain().account(account).unwrap()).unwrap()
}

fn vault_of(desk: &Desk) -> VaultData {
    VaultData {
        wallets: desk.wallets.clone(),
        selected: None,
        seeds: desk.seeds.clone(),
    }
}

/// What the move of `wallet` to `target` builds, from what this device knows.
fn migrate_of(
    desk: &Desk,
    wallet: WalletId,
    target: MigrationTarget,
) -> Result<wallet_flows::Prepared, FlowError> {
    let route = signing_route(&desk.wallets, wallet).unwrap();
    let keys = CloseKeys::of(&desk.wallets, &desk.leaf_marks, wallet).unwrap();
    let (scheme, key) = vault_of(desk).migration_key(wallet, target).unwrap();
    run(migrate(&desk.node, &route, &keys, scheme, &key))
}

/// Move `wallet` to `target`, land it, and take the move as the Wallets
/// list does: the account read, the key found among those offered, the
/// record given it.
fn move_and_take(desk: &mut Desk, wallet: WalletId, account: Pubkey, target: MigrationTarget) {
    let made = migrate_of(desk, wallet, target).unwrap();
    let signed = desk.sign(&made.wire, &[]).unwrap();
    assert_eq!(signed.authorizations, 1);
    let landed = desk.land(&signed.wire);
    println!(
        "Migrate to {target:?}: {} CU, {} bytes",
        landed.compute_units, landed.size
    );

    let mut data = vault_of(desk);
    let candidates: Vec<(SchemeId, Vec<u8>)> = data
        .migration_targets(wallet)
        .into_iter()
        .map(|candidate| (candidate.scheme, candidate.key))
        .collect();
    let found = run(moved_to_which(&desk.node, &account, &candidates))
        .unwrap()
        .expect("the key moved to is among those offered");
    let target_found = data.migration_targets(wallet)[found].target;
    assert_eq!(target_found, target);
    data.install_migration(wallet, target).unwrap();
    desk.wallets = data.wallets;
    desk.seeds = data.seeds;
}

/// The chain moves on a slot past the one `account` was created or moved in.
fn next_slot(desk: &Desk, account: &Pubkey) {
    let created = read(desk, account).created;
    desk.chain().warp(created + 1);
}

fn send(desk: &mut Desk, address: Pubkey, receiver: &Pubkey, lamports: u64) {
    let adapted = desk.rebuild(address, vec![transfer(&address, receiver, lamports)]);
    let signed = desk.sign(&adapted.wire, &adapted.context).unwrap();
    desk.land(&signed.wire);
}

#[test]
fn an_ed25519_vector_wallet_moved_to_a_hot_wallets_key_signs_with_it_at_the_same_address() {
    let mut desk = Desk::new();
    let made = desk.add_vector("Quantum", true);
    // The desk's hot wallet: once moved, it signs for the Vector wallet and
    // pays its fees, as a Vector · Ed25519 wallet of a hot wallet's key does.
    let hot_id = desk.wallets[0].id;
    let hot_key = desk.payer.pubkey();
    let target = MigrationTarget::Wallet(hot_id);

    // In the slot it was created in, the program would refuse it.
    let words = match migrate_of(&desk, made.wallet, target) {
        Err(FlowError::Refused(words)) => words,
        other => panic!("not refused: {:?}", other.map(|_| ())),
    };
    assert!(words.contains("slot"), "{words}");

    next_slot(&desk, &made.account);
    move_and_take(&mut desk, made.wallet, made.account, target);
    let held = read(&desk, &made.account);
    assert_eq!(held.scheme, SchemeId::Ed25519);
    assert!(held.holds(&hot_key.to_bytes()));
    // The address keeps what it held.
    assert_eq!(desk.chain().balance(&made.address), SOL);

    // The hot wallet's key signs for it now, at the same address.
    let record = desk.wallets.iter().find(|w| w.id == made.wallet).unwrap();
    assert_eq!(record.address(), Some(made.address));
    next_slot(&desk, &made.account);
    let receiver = KeypairSigner::new_random().pubkey();
    send(&mut desk, made.address, &receiver, SOL / 4);
    assert_eq!(desk.chain().balance(&receiver), SOL / 4);
}

#[test]
fn a_vector_wallet_moved_to_an_accounts_ml_dsa_key_is_finished_and_signs_with_it() {
    let mut desk = Desk::new();
    let made = desk.add_vector("Quantum", true);
    let seed = desk.add_account("Treasury", PHRASE, true);
    let mut data = vault_of(&desk);
    data.add_key(seed, 0, SchemeId::MlDsa44).unwrap();
    desk.wallets = data.wallets;
    desk.seeds = data.seeds;
    let target = MigrationTarget::SeedKey {
        seed,
        sub: 0,
        scheme: SchemeId::MlDsa44,
    };
    let fees = desk.wallets[0].id;

    next_slot(&desk, &made.account);
    move_and_take(&mut desk, made.wallet, made.account, target);
    let record = desk.wallets.iter().find(|w| w.id == made.wallet).unwrap();
    assert_eq!(record.address(), Some(made.address));
    assert_eq!(record.source.as_ref().map(|source| source.seed), Some(seed));
    // The account's fee payer is the one it had: the account has no Key
    // wallet here that pays.
    assert_eq!(record.kind.fee_payer(), Some(fees));
    let keys = record.kind.vector_keys().unwrap();
    assert_eq!(keys.account, made.account);
    assert!(keys.origin().is_some());

    // The move grew it by one `Initialize`: the rest are still to send,
    // and it signs nothing until they land.
    let raw = desk.chain().account(&made.account);
    assert!(matches!(
        keys.read(raw.as_ref()),
        WalletAccount::Unfinished { .. }
    ));
    let mut steps = 0;
    while let Some(step) = run(initialize_step(
        &desk.node,
        desk.payer.pubkey(),
        &keys,
        None,
    ))
    .unwrap()
    {
        let wire = apply_local_signatures(&step.prepared.wire, &[&desk.payer as &dyn WalletSigner])
            .unwrap();
        desk.land(&wire);
        steps += 1;
        assert!(steps < 10, "the account is never finished");
    }
    assert!(steps >= 1);
    let raw = desk.chain().account(&made.account);
    assert!(matches!(keys.read(raw.as_ref()), WalletAccount::Ready(_)));

    next_slot(&desk, &made.account);
    let receiver = KeypairSigner::new_random().pubkey();
    send(&mut desk, made.address, &receiver, SOL / 4);
    assert_eq!(desk.chain().balance(&receiver), SOL / 4);
}
