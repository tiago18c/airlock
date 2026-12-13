//! A fee payer refilled by the wallet it pays for (D29).

use super::vector::{add_vector, vector_account};
use super::*;
use crate::wallets::refill::{refill_lamports, PaidFee, Refill, RENT_EXEMPT_EMPTY};
use crate::wallets::squads::Squad;
use crate::wallets::vector::SchemeId;
use crate::MAX_TRANSACTION_SIZE;

/// A System account holding `lamports`: the wallet's balance as read.
fn balance(address: Pubkey, lamports: u64) -> (Pubkey, RawAccount) {
    (
        address,
        RawAccount {
            lamports,
            data: Vec::new(),
            owner: crate::ids::SYSTEM_PROGRAM_ID,
            executable: false,
            rent_epoch: 0,
        },
    )
}

const SOL: u64 = 1_000_000_000;

/// The desk with its hot wallet's tick set.
fn refilling() -> Desk {
    let mut d = desk();
    let payer_id = d.payer_id;
    let payer = d.wallets.iter_mut().find(|w| w.id == payer_id).unwrap();
    payer.refill_fees = true;
    d
}

/// The instructions that run inside the authorization of `wire`.
fn authorized(wire: &[u8]) -> Vec<Instruction> {
    let rebuilt = decode_v1_transaction(wire).unwrap();
    let execute = rebuilt
        .instructions
        .iter()
        .find(|ix| ix.program_id == ED25519_SIGNER_PROGRAM_ID)
        .unwrap();
    Submission::parse_parts(&execute.accounts, &execute.data)
        .unwrap()
        .instructions()
}

#[test]
fn a_programmatic_signer_pays_its_fee_payer_back_inside_its_authorization() {
    let d = refilling();
    let tx = site_tx(d.address);
    let plan = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
    // Its balance is read with the nonce, in the same request.
    assert_eq!(plan.accounts_to_read(), vec![d.nonce, d.address]);
    let read = [d.nonce_account(), balance(d.address, SOL)];
    let adapted = plan.build(&tx, &read, blockhash(4)).unwrap();
    let rebuilt = decode_v1_transaction(&adapted.wire).unwrap();
    // One signature, the hot wallet's, and no priority fee.
    assert_eq!(rebuilt.fee_lamports(), 5_000);
    assert_eq!(
        adapted.refill,
        Some(Refill::Added {
            from: d.address,
            to: d.payer.pubkey(),
            lamports: 5_000,
        })
    );
    // What the site asked, then the refill, both signed by the authority.
    let inner = authorized(&adapted.wire);
    let mut asked = tx.native_instructions();
    asked.push(crate::wallets::refill::refill_instruction(
        &d.address,
        &d.payer.pubkey(),
        5_000,
    ));
    assert_eq!(inner, asked);
    // The fee payer receives in it, and is not asked to sign anything new.
    assert_eq!(signer_keys(&rebuilt), vec![d.payer.pubkey()]);
    let refill = inner.last().unwrap();
    assert!(refill
        .accounts
        .iter()
        .all(|meta| meta.pubkey != d.payer.pubkey() || !meta.is_signer));
    // Review names it from the transaction alone.
    let raw: Vec<Pubkey> = refill.accounts.iter().map(|meta| meta.pubkey).collect();
    assert_eq!(
        refill_lamports(
            &PaidFee::of(&rebuilt).unwrap(),
            &refill.program_id,
            &raw,
            &refill.data
        ),
        Some(5_000)
    );
    // Both keys here still sign all of it.
    let signed = d.sign_both(&adapted.wire);
    let signed = decode_v1_transaction(&signed.wire).unwrap();
    let local = [d.payer.pubkey(), d.authority.pubkey()];
    assert!(signing_status(&signed, &local).complete());
}

#[test]
fn the_refill_counts_every_signature_and_the_priority_fee() {
    let d = refilling();
    // The authority key signs a transfer of its own too, so the rebuilt
    // transaction has two signatures, and the site set a priority fee.
    let budget = crate::tx::builder::ComputeBudgetSpec {
        cu_limit: Some(100_000),
        cu_price_micro_lamports: Some(10_000),
        loaded_accounts_data_size: None,
    };
    let wire = crate::tx::builder::compile_v1_budget(
        d.address,
        vec![
            transfer(d.address, pk(2), 5),
            transfer(d.authority.pubkey(), pk(2), 5),
        ],
        None,
        Some(blockhash(1)),
        budget,
    )
    .unwrap()
    .wire;
    let tx = decode_v1_transaction(&wire).unwrap();
    assert_eq!(tx.budget.priority_fee, Some(1_000));
    let plan = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
    let read = [d.nonce_account(), balance(d.address, SOL)];
    let adapted = plan.build(&tx, &read, blockhash(4)).unwrap();
    let rebuilt = decode_v1_transaction(&adapted.wire).unwrap();
    assert_eq!(rebuilt.signers.len(), 2);
    let Some(Refill::Added { lamports, .. }) = adapted.refill else {
        panic!("no refill: {:?}", adapted.refill);
    };
    assert_eq!(lamports, 2 * 5_000 + 1_000);
    assert_eq!(lamports, rebuilt.fee_lamports());
}

#[test]
fn a_vector_wallet_pays_its_fee_payer_back_inside_its_passthrough() {
    let mut d = refilling();
    let key = KeypairSigner::new_random();
    let (_, address, account) = add_vector(&mut d, &key);
    let tx = site_tx(address);
    let plan = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
    assert!(plan.accounts_to_read().contains(&address));
    let read = [
        clock(),
        (
            account,
            vector_account(key.pubkey().as_ref(), SchemeId::Ed25519, [6u8; 32]),
        ),
        balance(address, SOL),
    ];
    let adapted = plan.build(&tx, &read, blockhash(2)).unwrap();
    let rebuilt = decode_v1_transaction(&adapted.wire).unwrap();
    assert_eq!(
        adapted.refill,
        Some(Refill::Added {
            from: address,
            to: d.payer.pubkey(),
            lamports: rebuilt.fee_lamports(),
        })
    );
    // The refill runs as the wallet inside the `Passthrough` its key signs,
    // and nothing at the top level moves the payer's lamports.
    let passthrough = rebuilt
        .instructions
        .iter()
        .find(|ix| {
            ix.program_id == crate::wallets::vector::PROGRAM_ID
                && ix.data.first() == Some(&crate::wallets::vector::PASSTHROUGH_DISCRIMINATOR)
        })
        .unwrap();
    assert!(passthrough.accounts.contains(&d.payer.pubkey()));
    assert!(rebuilt
        .instructions
        .iter()
        .all(|ix| ix.program_id != crate::ids::SYSTEM_PROGRAM_ID));
    assert_eq!(signer_keys(&rebuilt), vec![d.payer.pubkey()]);
}

#[test]
fn without_the_tick_nothing_is_added() {
    let d = desk();
    let tx = site_tx(d.address);
    let plan = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
    assert_eq!(plan.accounts_to_read(), vec![d.nonce]);
    let adapted = plan.build(&tx, &[d.nonce_account()], blockhash(4)).unwrap();
    assert_eq!(adapted.refill, None);
    assert_eq!(authorized(&adapted.wire), tx.native_instructions());
}

#[test]
fn a_tick_on_another_wallet_than_the_fee_payer_adds_nothing() {
    let mut d = desk();
    let authority = d
        .wallets
        .iter_mut()
        .find(|w| w.label == "Authority")
        .unwrap();
    authority.refill_fees = true;
    let tx = site_tx(d.address);
    let plan = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
    let adapted = plan.build(&tx, &[d.nonce_account()], blockhash(4)).unwrap();
    assert_eq!(adapted.refill, None);
}

#[test]
fn a_transaction_the_wallet_acts_as_its_own_payer_for_is_left_alone() {
    // The hot wallet pays and acts: nothing is rebuilt, so nothing is added.
    let d = refilling();
    let tx = site_tx(d.payer.pubkey());
    assert_eq!(plan_adaptation(&tx, &d.wallets, None), Ok(None));
}

#[test]
fn a_wallet_that_cannot_pay_it_back_is_not_asked_to() {
    let d = refilling();
    let tx = site_tx(d.address);
    let plan = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
    let build = |lamports: Option<u64>| {
        let mut read = vec![d.nonce_account()];
        read.extend(lamports.map(|lamports| balance(d.address, lamports)));
        plan.build(&tx, &read, blockhash(4)).unwrap()
    };
    // Nothing on chain: it holds nothing.
    let none = build(None);
    assert_eq!(
        none.refill,
        Some(Refill::CannotPay {
            from: d.address,
            to: d.payer.pubkey(),
            lamports: 5_000,
            balance: 0,
        })
    );
    assert_eq!(authorized(&none.wire), tx.native_instructions());
    // The site's 5 lamports and the fee would leave less than rent.
    let short = build(Some(RENT_EXEMPT_EMPTY));
    assert!(matches!(short.refill, Some(Refill::CannotPay { .. })));
    // Enough to stay after both.
    let enough = build(Some(RENT_EXEMPT_EMPTY + 5 + 5_000));
    assert!(matches!(enough.refill, Some(Refill::Added { .. })));
    // Everything it holds, to the lamport: the account closes.
    let all = build(Some(5 + 5_000));
    assert!(matches!(all.refill, Some(Refill::Added { .. })));
}

/// The site's transfer behind an instruction of `padding` bytes of data that
/// no wallet signs, which stays at the top level.
fn padded_tx(d: &Desk, padding: usize) -> DecodedTx {
    let pad = Instruction {
        program_id: pk(40),
        accounts: Vec::new(),
        data: vec![7; padding],
    };
    let wire = compile_v1(
        d.address,
        vec![pad, transfer(d.address, pk(2), 5)],
        None,
        Some(blockhash(1)),
    )
    .unwrap()
    .wire;
    decode_v1_transaction(&wire).unwrap()
}

#[test]
fn a_refill_that_does_not_fit_is_left_out_and_one_that_fits_exactly_is_added() {
    let d = refilling();
    let read = [d.nonce_account(), balance(d.address, SOL)];
    let adapt = |padding: usize| {
        let tx = padded_tx(&d, padding);
        let plan = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
        plan.build(&tx, &read, blockhash(4))
    };
    // How many bytes the refill adds, from a small transaction.
    let small = adapt(10).unwrap();
    let Some(Refill::Added { .. }) = small.refill else {
        panic!("no refill: {:?}", small.refill);
    };
    let without = {
        let d = desk();
        let tx = padded_tx(&d, 10);
        let plan = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
        // The same keys are not needed: only the size is compared.
        let read = [d.nonce_account()];
        plan.build(&tx, &read, blockhash(4)).unwrap().wire.len()
    };
    let added = small.wire.len() - without;
    assert!(added > 0);

    // Filled so that the refilled transaction is the most the chain takes,
    // to the byte: it is added.
    let exact = 10 + MAX_TRANSACTION_SIZE - small.wire.len();
    let fits = adapt(exact).unwrap();
    assert_eq!(fits.wire.len(), MAX_TRANSACTION_SIZE);
    assert!(matches!(fits.refill, Some(Refill::Added { .. })));

    // One byte more: left out, and the transaction goes as it would have.
    let over = adapt(exact + 1).unwrap();
    assert_eq!(
        over.refill,
        Some(Refill::DoesNotFit {
            from: d.address,
            to: d.payer.pubkey(),
        })
    );
    assert_eq!(over.wire.len(), MAX_TRANSACTION_SIZE + 1 - added);
    let tx = padded_tx(&d, exact + 1);
    assert_eq!(
        authorized(&over.wire),
        tx.native_instructions()[1..].to_vec()
    );

    // Filled to the limit without the refill: still sent, without it.
    let full = adapt(exact + added).unwrap();
    assert_eq!(full.wire.len(), MAX_TRANSACTION_SIZE);
    assert!(matches!(full.refill, Some(Refill::DoesNotFit { .. })));
}

/// The desk with a hot member acting for a multisig of `program` whose
/// fee payer is the desk's ticked hot wallet, and the chain as read: the
/// multisig at `threshold`, and the vault holding a SOL.
fn squads_desk(
    program: SquadsProgram,
    threshold: u16,
) -> (Desk, KeypairSigner, Squad, Vec<(Pubkey, RawAccount)>) {
    let mut d = refilling();
    let member = KeypairSigner::new_random();
    let member_wallet = WalletRecord::from_keypair_seed("Member", member.seed_bytes());
    let member_id = member_wallet.id;
    d.wallets.push(member_wallet);
    let squad = d.add_squad(program, member_id);
    let chain = vec![
        squad_account(
            &squad,
            threshold,
            0,
            4,
            &[(member.pubkey(), PERMISSION_ALL), (pk(8), PERMISSION_ALL)],
        ),
        balance(squad.vault(0), SOL),
    ];
    (d, member, squad, chain)
}

/// What the vault runs, as the transaction that stores it says.
fn stored_of(wire: &[u8]) -> Vec<Instruction> {
    let rebuilt = decode_v1_transaction(wire).unwrap();
    StoredTransaction::parse(&rebuilt.native_instructions()[0])
        .unwrap()
        .instructions
}

#[test]
fn a_vault_that_executes_at_once_pays_back_the_fee_of_that_transaction() {
    for program in [SquadsProgram::V4, SquadsProgram::SmartAccount] {
        let (d, member, squad, chain) = squads_desk(program, 1);
        let vault = squad.vault(0);
        let tx = site_tx(vault);
        let plan = plan_adaptation(&tx, &d.wallets, None)
            .unwrap()
            .unwrap()
            .proposal_only();
        // The vault's balance is read with the multisig.
        assert_eq!(plan.accounts_to_read(), vec![squad.address, vault]);
        let adapted = plan.build(&tx, &chain, blockhash(4)).unwrap();
        let rebuilt = decode_v1_transaction(&adapted.wire).unwrap();
        // The hot wallet pays and the member signs: two signatures.
        assert_eq!(rebuilt.fee_lamports(), 10_000);
        assert_eq!(
            adapted.refill,
            Some(Refill::Added {
                from: vault,
                to: d.payer.pubkey(),
                lamports: 10_000,
            }),
            "{program:?}"
        );
        // The vault runs the site's transfer, then the refill.
        let mut asked = tx.native_instructions();
        asked.push(crate::wallets::refill::refill_instruction(
            &vault,
            &d.payer.pubkey(),
            10_000,
        ));
        assert_eq!(stored_of(&adapted.wire), asked);
        // Still created, approved and executed in this one transaction.
        let Some(AdaptedStep::Squads { executor, .. }) = adapted.steps.first() else {
            panic!("{:?}", adapted.steps);
        };
        assert_eq!(*executor, Some(member.pubkey()));
    }
}

#[test]
fn a_smart_account_that_runs_at_once_pays_back_that_transaction_s_fee() {
    let (d, _, squad, chain) = squads_desk(SquadsProgram::SmartAccount, 1);
    let vault = squad.vault(0);
    let tx = site_tx(vault);
    let plan = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
    let adapted = plan.build(&tx, &chain, blockhash(4)).unwrap();
    assert!(matches!(
        adapted.steps.first(),
        Some(AdaptedStep::SquadsSync { .. })
    ));
    let rebuilt = decode_v1_transaction(&adapted.wire).unwrap();
    assert_eq!(
        adapted.refill,
        Some(Refill::Added {
            from: vault,
            to: d.payer.pubkey(),
            lamports: rebuilt.fee_lamports(),
        })
    );
    // What runs at once ends with the refill.
    let refill = crate::wallets::refill::refill_instruction(
        &vault,
        &d.payer.pubkey(),
        rebuilt.fee_lamports(),
    );
    assert!(rebuilt
        .native_instructions()
        .iter()
        .any(|ix| ix.data.windows(refill.data.len()).any(|w| w == refill.data)));
}

#[test]
fn a_proposal_left_for_more_votes_pays_back_its_creation_and_its_execution() {
    // Two votes, one member here: created and approved, executed later.
    let (d, member, squad, chain) = squads_desk(SquadsProgram::V4, 2);
    let vault = squad.vault(0);
    let tx = site_tx(vault);
    let plan = plan_adaptation(&tx, &d.wallets, None).unwrap().unwrap();
    let adapted = plan.build(&tx, &chain, blockhash(4)).unwrap();
    let Some(AdaptedStep::Squads { executor, .. }) = adapted.steps.first() else {
        panic!("{:?}", adapted.steps);
    };
    assert_eq!(*executor, None);
    let rebuilt = decode_v1_transaction(&adapted.wire).unwrap();
    // This transaction's two signatures, then the execution's: the fee
    // payer's and the member's.
    assert_eq!(rebuilt.fee_lamports(), 10_000);
    let Some(Refill::Added { lamports, from, .. }) = adapted.refill else {
        panic!("{:?}", adapted.refill);
    };
    assert_eq!((from, lamports), (vault, 20_000));
    assert_ne!(member.pubkey(), d.payer.pubkey());
}

#[test]
fn a_refill_that_would_hold_the_execution_back_is_left_out() {
    let (d, _, squad, chain) = squads_desk(SquadsProgram::V4, 1);
    let vault = squad.vault(0);
    let build = |padding: usize| {
        let pad = Instruction {
            program_id: pk(40),
            accounts: Vec::new(),
            data: vec![7; padding],
        };
        let wire = compile_v1(
            vault,
            vec![pad, transfer(vault, pk(2), 5)],
            None,
            Some(blockhash(1)),
        )
        .unwrap()
        .wire;
        let tx = decode_v1_transaction(&wire).unwrap();
        let plan = plan_adaptation(&tx, &d.wallets, None)
            .unwrap()
            .unwrap()
            .proposal_only();
        plan.build(&tx, &chain, blockhash(4)).unwrap()
    };
    let executes = |adapted: &Adapted| {
        matches!(
            adapted.steps.first(),
            Some(AdaptedStep::Squads {
                executor: Some(_),
                ..
            })
        )
    };
    // The most padding with which the transaction still executes at once.
    let mut padding = 100;
    while executes(&build(padding + 100)) {
        padding += 100;
    }
    while executes(&build(padding + 1)) {
        padding += 1;
    }
    let adapted = build(padding);
    assert!(executes(&adapted));
    assert_eq!(
        adapted.refill,
        Some(Refill::DoesNotFit {
            from: vault,
            to: d.payer.pubkey(),
        })
    );
    // As it would have been without the tick.
    assert_eq!(stored_of(&adapted.wire).len(), 2);
}

#[test]
fn a_vault_that_cannot_pay_it_back_is_not_asked_to() {
    let (d, _, squad, mut chain) = squads_desk(SquadsProgram::V4, 1);
    let vault = squad.vault(0);
    chain.pop();
    let tx = site_tx(vault);
    let plan = plan_adaptation(&tx, &d.wallets, None)
        .unwrap()
        .unwrap()
        .proposal_only();
    let adapted = plan.build(&tx, &chain, blockhash(4)).unwrap();
    assert!(matches!(
        adapted.refill,
        Some(Refill::CannotPay { balance: 0, .. })
    ));
    assert_eq!(stored_of(&adapted.wire), tx.native_instructions());
}
