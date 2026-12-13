use super::*;
use crate::fixtures::{blockhash, pk, transfer};
use crate::tx::builder::{compile_v1, compile_v1_budget, ComputeBudgetSpec};

fn decoded(wire: &[u8]) -> DecodedTx {
    decode_v1_transaction(wire).unwrap()
}

#[test]
fn the_amount_is_five_thousand_lamports_for_each_signature() {
    let one = compile_v1(
        pk(1),
        vec![transfer(pk(1), pk(2), 5)],
        None,
        Some(blockhash(1)),
    )
    .unwrap();
    assert_eq!(decoded(&one.wire).fee_lamports(), 5_000);
    // A second key signs a transfer of its own.
    let two = compile_v1(
        pk(1),
        vec![transfer(pk(1), pk(2), 5), transfer(pk(3), pk(2), 5)],
        None,
        Some(blockhash(1)),
    )
    .unwrap();
    assert_eq!(decoded(&two.wire).fee_lamports(), 10_000);
}

#[test]
fn the_amount_adds_the_priority_fee_the_transaction_sets() {
    // 200,000 units at 1,500 micro-lamports each is 300 lamports.
    let budget = ComputeBudgetSpec {
        cu_limit: Some(200_000),
        cu_price_micro_lamports: Some(1_500),
        loaded_accounts_data_size: None,
    };
    let wire = compile_v1_budget(
        pk(1),
        vec![transfer(pk(1), pk(2), 5), transfer(pk(3), pk(2), 5)],
        None,
        Some(blockhash(1)),
        budget,
    )
    .unwrap()
    .wire;
    assert_eq!(decoded(&wire).fee_lamports(), 10_000 + 300);
    // Rounded up, as the chain does: 1,001 units at 1 micro-lamport is
    // 0.001001 lamports, which costs 1.
    let budget = ComputeBudgetSpec {
        cu_limit: Some(1_001),
        cu_price_micro_lamports: Some(1),
        loaded_accounts_data_size: None,
    };
    let wire = compile_v1_budget(
        pk(1),
        vec![transfer(pk(1), pk(2), 5)],
        None,
        Some(blockhash(1)),
        budget,
    )
    .unwrap()
    .wire;
    assert_eq!(decoded(&wire).fee_lamports(), 5_000 + 1);
}

#[test]
fn a_precompile_s_signatures_are_charged_too() {
    let check = Instruction {
        program_id: solana_sdk_ids::ed25519_program::ID,
        accounts: Vec::new(),
        // Two signatures, then their offsets, which do not matter here.
        data: vec![2, 0],
    };
    let wire = compile_v1(pk(1), vec![check], None, Some(blockhash(1)))
        .unwrap()
        .wire;
    assert_eq!(decoded(&wire).fee_lamports(), 3 * 5_000);
}

#[test]
fn what_the_transaction_moves_out_is_counted_before_the_refill() {
    let wire = compile_v1(
        pk(1),
        vec![
            transfer(pk(4), pk(2), 1_000),
            transfer(pk(4), pk(3), 2_000),
            transfer(pk(5), pk(4), 9_000),
        ],
        None,
        Some(blockhash(1)),
    )
    .unwrap()
    .wire;
    let instructions = decoded(&wire).native_instructions();
    assert_eq!(moved_out(&instructions, &pk(4)), 3_000);
    assert_eq!(moved_out(&instructions, &pk(9)), 0);
}

#[test]
fn a_wallet_pays_back_only_what_leaves_it_whole_or_empty() {
    assert!(can_pay(10_000_000, 1_000_000, 5_000));
    // Not enough.
    assert!(!can_pay(5_000, 1, 5_000));
    // Everything, to the lamport: the account closes, which the chain takes.
    assert!(can_pay(1_005_000, 1_000_000, 5_000));
    // Less than rent left, and more than nothing: the chain refuses it.
    assert!(!can_pay(1_005_001, 1_000_000, 5_000));
    assert!(can_pay(RENT_EXEMPT_EMPTY + 5_000, 0, 5_000));
}

#[test]
fn review_names_a_transfer_of_the_fee_to_the_fee_payer() {
    let payer = pk(1);
    let wallet = pk(4);
    let wire = compile_v1(
        payer,
        vec![
            transfer(wallet, pk(2), 7),
            refill_instruction(&wallet, &payer, 10_000),
            transfer(wallet, payer, 9_999),
        ],
        None,
        Some(blockhash(1)),
    )
    .unwrap()
    .wire;
    let tx = decoded(&wire);
    assert_eq!(tx.fee_lamports(), 10_000);
    let paid = PaidFee::of(&tx).unwrap();
    let named: Vec<Option<u64>> = tx
        .instructions
        .iter()
        .map(|ix| refill_lamports(&paid, &ix.program_id, &ix.accounts, &ix.data))
        .collect();
    // A transfer elsewhere, and one of another amount, are not refills.
    assert_eq!(named, vec![None, Some(10_000), None]);
}

#[test]
fn a_vault_pays_back_its_carrying_transaction_and_an_execution_left_for_later() {
    let budget = ComputeBudgetSpec {
        cu_limit: Some(100_000),
        cu_price_micro_lamports: Some(10_000),
        loaded_accounts_data_size: None,
    };
    // Paid by one key, signed by a member: two signatures and 1,000
    // lamports of priority fee.
    let wire = compile_v1_budget(
        pk(1),
        vec![transfer(pk(3), pk(2), 5)],
        None,
        Some(blockhash(1)),
        budget,
    )
    .unwrap()
    .wire;
    let carrying = decoded(&wire);
    assert_eq!(carrying.fee_lamports(), 11_000);
    // It executes too: exactly its own fee.
    assert_eq!(squads_refill_lamports(&carrying, true, true), 11_000);
    // Executed later by a member that is a key: two more signatures, at
    // the same priority fee.
    assert_eq!(
        squads_refill_lamports(&carrying, false, true),
        11_000 + 11_000
    );
    // By a programmatic member: the fee payer's signature alone.
    assert_eq!(
        squads_refill_lamports(&carrying, false, false),
        11_000 + 6_000
    );
}
