//! Rebuilding a transaction for a wallet that has no key: a programmatic
//! signer, a Vector wallet or a Squads vault.

use crate::error::FlowError;
use crate::simulate::{measure, simulate};
use solana_pubkey::Pubkey;
use wallet_core::adapt::{
    swap_fee_payer_for_signers, AdaptError, AdaptPlan, Adapted, AdaptedStep, AskedWallet, HeldBack,
    PayerSwap,
};
#[cfg(test)]
use wallet_core::decode_v1_transaction;
use wallet_core::refill::Refill;
use wallet_core::relay::{
    fit_compute_units, fit_loaded_accounts, name_xmss_leaf, with_compute_unit_limit, AuthContext,
    VectorContext,
};
use wallet_core::vector::{local_leaf_floor, LeafMarks, SchemeId, VectorSigner};
use wallet_core::{
    decode_v1_like_transaction, format_sol, renew, DecodedTx, Phrase, SolanaRpc, VaultStore,
    WalletRecord, MAX_TRANSACTION_SIZE, MAX_V2_TRANSACTION_SIZE,
};

/// Raise the XMSS leaf each of `plan`'s Vector wallets signs with to what
/// this device's own key has used, for the wallets whose key it holds, while
/// the account still holds that key.
///
/// A wrap that keeps an XMSS key names the leaf that signs; the chain's
/// lowest is not enough when this device has signed since (a transaction
/// still out, a rotation it made), and the key would refuse to sign below
/// its own count ([`LeafError::LeafBelowFloor`](wallet_core::vector::LeafError)).
/// Call this before [`rebuild`]. A key device elsewhere answers
/// `LeafBelowFloor { floor, .. }` instead: raise that account to `floor`
/// with [`AdaptPlan::raise_leaf_floor`] and rebuild.
pub fn raise_local_leaf_floors<M: VaultStore>(
    plan: &mut AdaptPlan,
    wallets: &[WalletRecord],
    marks: &LeafMarks<M>,
) {
    for asked in plan.asked() {
        match asked {
            AskedWallet::Vector {
                scheme: SchemeId::Xmss,
                address,
                ..
            } => {
                // Leaves are counted, and the plan raised, by the account the
                // `Advance` lists, not by the wallet's address.
                let Some(record) = wallets
                    .iter()
                    .find(|record| record.address() == Some(address))
                else {
                    continue;
                };
                let Some(account) = record.vector_account() else {
                    continue;
                };
                let Some(floor) = local_leaf_floor(wallets, marks, &account) else {
                    continue;
                };
                // The count is of the key the record signs with now.
                let Ok(signer) = VectorSigner::from_record(wallets, record.id) else {
                    continue;
                };
                plan.raise_leaf_floor_of_key(&account, &signer.key(), floor);
            }
            AskedWallet::Vector { .. }
            | AskedWallet::Squads { .. }
            | AskedWallet::Programmatic { .. } => {}
        }
    }
}

/// Carry `plan` out for `tx`, the transaction it was made for: read the
/// accounts it needs, rebuild on a fresh blockhash, and bring the compute
/// and loaded-accounts limits down to what the node says the result uses.
///
/// An XMSS wallet whose key is here should have its floor raised first:
/// [`raise_local_leaf_floors`].
pub async fn rebuild(
    rpc: &dyn SolanaRpc,
    tx: &DecodedTx,
    plan: &AdaptPlan,
) -> Result<(Adapted, u64), FlowError> {
    rebuild_or(rpc, tx, plan, FlowError::refused).await
}

/// [`rebuild`] of a site's request: what is refused is said as the site's
/// ([`AdaptError::for_site`]), for a transaction the person cannot split.
pub async fn rebuild_for_site(
    rpc: &dyn SolanaRpc,
    tx: &DecodedTx,
    plan: &AdaptPlan,
) -> Result<(Adapted, u64), FlowError> {
    rebuild_or(rpc, tx, plan, |err| FlowError::Refused(err.for_site())).await
}

/// What [`rebuild_for_leaf`] made.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ForLeaf {
    pub wire: Vec<u8>,
    /// The Vector accounts as they were read for it: what signing for them
    /// needs, and what its context note carries.
    pub context: Vec<VectorContext>,
    /// The height at which its new blockhash expires.
    pub last_valid_height: u64,
}

/// `tx`, a transaction rebuilt for a Vector wallet, with the XMSS account
/// `account` signing with leaf `leaf` of the key it keeps: the leaf the
/// device that holds the key asked for when it refused the one named
/// ([`LeafError::LeafBelowFloor`](wallet_core::vector::LeafError)).
///
/// The accounts of its advance are read again, so every nonce is the
/// chain's and the account still holds that key; the account's `Verify`
/// names the leaf, every `Verify` names the message that makes, and the
/// transaction moves to a fresh blockhash. Every signature made before is
/// cleared. Nothing else changes: the same instructions, compute and fee
/// payer. A leaf the chain says is used, or one of the last leaves, kept for
/// a rotation, is refused.
pub async fn rebuild_for_leaf(
    rpc: &dyn SolanaRpc,
    tx: &DecodedTx,
    known: &[VectorContext],
    account: &Pubkey,
    leaf: u32,
) -> Result<ForLeaf, FlowError> {
    let mut context = crate::vector::read_context(rpc, tx, known).await?;
    let named = name_xmss_leaf(tx, &AuthContext { vector: &context }, account, leaf)
        .map_err(FlowError::refused)?;
    // The note tells the device that holds the key the floor the
    // transaction was built for, as a rebuild's does.
    if let Some(read) = context.iter_mut().find(|read| read.account == *account) {
        read.leaf_floor = leaf;
    }
    let (blockhash, last_valid_height) = rpc.get_latest_blockhash_with_height().await?;
    let wire = renew(&named, blockhash, &[]).map_err(FlowError::refused)?;
    Ok(ForLeaf {
        wire,
        context,
        last_valid_height,
    })
}

/// [`rebuild`], with `refused` saying why a plan that cannot be built is
/// refused.
pub(crate) async fn rebuild_or(
    rpc: &dyn SolanaRpc,
    tx: &DecodedTx,
    plan: &AdaptPlan,
    refused: impl Fn(AdaptError) -> FlowError,
) -> Result<(Adapted, u64), FlowError> {
    let addresses = plan.accounts_to_read();
    let accounts: Vec<_> = addresses
        .iter()
        .zip(rpc.get_accounts(&addresses).await?)
        .filter_map(|(address, account)| Some((*address, account?)))
        .collect();
    let (blockhash, last_valid_height) = rpc.get_latest_blockhash_with_height().await?;
    let mut adapted = plan.build(tx, &accounts, blockhash).map_err(refused)?;
    // The wrap starts loaded accounts at the maximum, but keeps the inner
    // compute limit plus a fixed overhead. Raise compute to the maximum too,
    // measure, then fit both. A node that cannot say leaves the wire as it
    // is. An authorization that is not signed yet may still under-count
    // compute; Sign fits again once the authorization is signed.
    if decode_v1_like_transaction(&adapted.wire).is_ok() {
        if let Ok(fitted) = fit_limits_from_measure(rpc, &adapted.wire).await {
            adapted.wire = fitted;
        }
    }
    Ok((adapted, last_valid_height))
}

/// Probe `wire` at the highest compute limit, measure what it uses, and write
/// both limits back with the usual margin. Authorization signatures stay.
pub async fn fit_limits_from_measure(
    rpc: &dyn SolanaRpc,
    wire: &[u8],
) -> Result<Vec<u8>, FlowError> {
    // `with_compute_unit_limit` caps at the network maximum.
    let probe = with_compute_unit_limit(wire, u32::MAX).map_err(FlowError::refused)?;
    let probed = decode_v1_like_transaction(&probe).map_err(FlowError::refused)?;
    let simulation = measure(rpc, &probed).await?;
    apply_measured_limits(&probe, &simulation)
}

/// Simulate `wire` at the highest compute limit (for balance changes), then
/// write both limits back with the usual margin. Authorization signatures
/// stay. Returns the fitted wire and the simulation of the probe.
///
/// When a signature over the transaction is already in place, limits are left
/// alone: rewriting them would void that signature. The simulation then runs
/// on `wire` as it is, which is what would be submitted.
pub async fn simulate_fitting(
    rpc: &dyn SolanaRpc,
    wire: &[u8],
) -> Result<(Vec<u8>, wallet_core::simulate::Simulation), FlowError> {
    let original = decode_v1_like_transaction(wire).map_err(FlowError::refused)?;
    if original.signers.iter().any(|slot| slot.filled) {
        let simulation = simulate(rpc, &original).await?;
        return Ok((wire.to_vec(), simulation));
    }
    let probe = with_compute_unit_limit(wire, u32::MAX).map_err(FlowError::refused)?;
    let probed = decode_v1_like_transaction(&probe).map_err(FlowError::refused)?;
    let simulation = simulate(rpc, &probed).await?;
    let fitted = apply_measured_limits(&probe, &simulation)?;
    Ok((fitted, simulation))
}

fn apply_measured_limits(
    wire: &[u8],
    simulation: &wallet_core::simulate::Simulation,
) -> Result<Vec<u8>, FlowError> {
    let mut fitted = wire.to_vec();
    // A run that failed stopped early, often on an authorization not signed
    // yet, so what it used says nothing of what the full run needs. Compute
    // stays at the probe's maximum until a run succeeds.
    if let (Some(units), None) = (simulation.units_consumed, &simulation.error) {
        fitted = fit_compute_units(&fitted, units).map_err(FlowError::refused)?;
    }
    if let Some(size) = simulation.loaded_accounts_data_size {
        fitted = fit_loaded_accounts(&fitted, size).map_err(FlowError::refused)?;
    }
    Ok(fitted)
}

/// `tx` with the fee payer of `swap`, when the node says that would succeed.
///
/// Simulated before any rebuild: a simulation checks no signature, so an
/// address without a key can stand as a signer in it.
pub async fn swap_payer_if_it_works(
    rpc: &dyn SolanaRpc,
    tx: &DecodedTx,
    swap: &PayerSwap,
    typed: &wallet_core::TypedSigners,
) -> Option<Vec<u8>> {
    let swapped = swap_fee_payer_for_signers(tx, swap, typed).ok()?;
    let simulation = simulate(rpc, &decode_v1_like_transaction(&swapped).ok()?)
        .await
        .ok()?;
    simulation.error.is_none().then_some(swapped)
}

/// One sentence for why a proposal was not taken all the way.
pub fn held_back_note(held: &HeldBack) -> String {
    match held {
        HeldBack::Size { bytes } => format!(
            "Going further would make it {bytes} of {MAX_TRANSACTION_SIZE} bytes, so this transaction stops here. Finish it from Proposals."
        ),
        HeldBack::SizeV2 { bytes } => format!(
            "Going further would make it {bytes} of {MAX_V2_TRANSACTION_SIZE} bytes, so this transaction stops here. Finish it from Proposals."
        ),
        HeldBack::Compute { units } => format!(
            "Going further would need {units} compute units, above the limit, so this transaction stops here. Finish it from Proposals."
        ),
        HeldBack::TimeLock => {
            "The multisig's time lock holds execution, so the proposal is left approved.".into()
        }
        HeldBack::NoExecutor => {
            "Nobody among the voters may execute, so the proposal waits for a member that can."
                .into()
        }
        HeldBack::Order => {
            "Executing too would put another member's vote inside the programmatic signer's authorization, so the proposal is left for a member to execute from Proposals.".into()
        }
        HeldBack::Votes { missing } => format!(
            "It still needs {missing} more approval(s) from members that can vote in this transaction."
        ),
    }
}

/// What a rebuild did, for the note above the transaction. Each wallet is
/// named by its address, so the screen shows it with its current name.
pub fn rebuilt_note(adapted: &Adapted) -> Phrase {
    let mut note = Phrase::default();
    let mut sentence = |part: Phrase| {
        if !note.0.is_empty() {
            note.push_text(" ");
        }
        note = std::mem::take(&mut note).and(part);
    };
    for step in &adapted.steps {
        if let AdaptedStep::Squads {
            vault,
            member,
            index,
            voters,
            executor,
            held_back,
            ..
        } = step
        {
            let done = match (voters.len(), executor.is_some()) {
                (0, _) => "creates".into(),
                (1, true) => "creates, approves and executes".into(),
                (1, false) => "creates and approves".into(),
                (n, true) => format!("creates, approves as {n} members and executes"),
                (n, false) => format!("creates and approves as {n} members"),
            };
            let mut part = Phrase::default()
                .t("Rebuilt for ")
                .a(*vault)
                .t(format!(
                    ": the instructions are stored as its transaction {index}, in a proposal "
                ))
                .a(*member)
                .t(format!(" {done}."));
            if let Some(held) = held_back {
                part = part.t(format!(" {}", held_back_note(held)));
            }
            sentence(part);
        }
        if let AdaptedStep::SquadsSync { vault, signers, .. } = step {
            let part = Phrase::default()
                .t("Rebuilt for ")
                .a(*vault)
                .t(": the instructions run at once, approved by ")
                .and(listed(signers))
                .t(", who sign this transaction. Nothing is stored and no proposal is opened.");
            sentence(part);
        }
    }
    // Several programmatic signers share one authorization, and several
    // Vector wallets one Advance, so each kind gets one sentence.
    let signers: Vec<Pubkey> = adapted
        .steps
        .iter()
        .filter_map(|step| match step {
            AdaptedStep::Programmatic { address, .. } => Some(*address),
            AdaptedStep::Squads { .. }
            | AdaptedStep::SquadsSync { .. }
            | AdaptedStep::Vector { .. } => None,
        })
        .collect();
    match signers.as_slice() {
        [] => {}
        [one] => sentence(
            Phrase::default()
                .t("Rebuilt for ")
                .a(*one)
                .t(": the instructions run through its authorization."),
        ),
        many => sentence(Phrase::default().t("Rebuilt for ").and(listed(many)).t(
            ": the instructions run through one authorization, which the authority of each signs.",
        )),
    }
    let accounts: Vec<Pubkey> = adapted
        .steps
        .iter()
        .filter_map(|step| match step {
            AdaptedStep::Vector { address, .. } => Some(*address),
            AdaptedStep::Squads { .. }
            | AdaptedStep::SquadsSync { .. }
            | AdaptedStep::Programmatic { .. } => None,
        })
        .collect();
    match accounts.as_slice() {
        [] => {}
        [one] => sentence(
            Phrase::default()
                .t("Rebuilt for ")
                .a(*one)
                .t(": what it signs runs as that address, once its key signs the whole transaction."),
        ),
        many => sentence(
            Phrase::default()
                .t("Rebuilt for ")
                .and(listed(many))
                .t(": what each signs runs as that address, once the key of each signs the whole transaction."),
        ),
    }
    if let Some(refill) = &adapted.refill {
        sentence(refill_sentence(refill));
    }
    sentence(Phrase::text("Read it again before signing."));
    note
}

/// What became of the fee payer's refill (D29), in one sentence.
pub fn refill_sentence(refill: &Refill) -> Phrase {
    match *refill {
        Refill::Added { from, to, lamports } => Phrase::default()
            .t(format!(
                "Airlock added a transfer of {} from ",
                format_sol(lamports)
            ))
            .a(from)
            .t(" to ")
            .a(to)
            .t(", which pays the fee: the fee of this transaction, paid back."),
        Refill::DoesNotFit { to, .. } => Phrase::default()
            .t("The fee is not paid back to ")
            .a(to)
            .t(": the transaction would be too large with it."),
        Refill::CannotPay {
            from,
            to,
            lamports,
            balance,
        } => Phrase::default()
            .t("The fee is not paid back to ")
            .a(to)
            .t(": ")
            .a(from)
            .t(format!(
                " holds {}, too little to send {} besides what this transaction sends.",
                format_sol(balance),
                format_sol(lamports)
            )),
    }
}

/// "A, B and C", with each an address.
fn listed(addresses: &[Pubkey]) -> Phrase {
    let mut out = Phrase::default();
    for (i, address) in addresses.iter().enumerate() {
        if i > 0 {
            out.push_text(if i + 1 == addresses.len() {
                " and "
            } else {
                ", "
            });
        }
        out.push_address(*address);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{pk, transfer, FakeRpc};
    use wallet_core::simulate::SimulationReply;
    use wallet_core::{apply_local_signatures, compile_v1, KeypairSigner, WalletSigner};

    fn rebuilt_for(wallets: &[&str]) -> Adapted {
        Adapted {
            wire: Vec::new(),
            steps: wallets
                .iter()
                .enumerate()
                .map(|(i, wallet)| AdaptedStep::Programmatic {
                    wallet: wallet.to_string(),
                    authority: pk(1),
                    address: pk(10 + i as u8),
                })
                .collect(),
            fee_payer: pk(3),
            voided: 0,
            context: Vec::new(),
            refill: None,
        }
    }

    #[test]
    fn a_refill_is_told_after_the_rebuild_and_so_is_one_left_out() {
        let short = |n: u8| wallet_core::short_pubkey(&pk(n));
        let mut adapted = rebuilt_for(&["Alice"]);
        adapted.refill = Some(Refill::Added {
            from: pk(10),
            to: pk(3),
            lamports: 5_000,
        });
        assert_eq!(
            rebuilt_note(&adapted).plain(),
            format!("Rebuilt for {}: the instructions run through its authorization. Airlock added a transfer of 0.000005 SOL from {} to {}, which pays the fee: the fee of this transaction, paid back. Read it again before signing.", short(10), short(10), short(3))
        );
        adapted.refill = Some(Refill::DoesNotFit {
            from: pk(10),
            to: pk(3),
        });
        assert!(rebuilt_note(&adapted).plain().contains(&format!(
            "The fee is not paid back to {}: the transaction would be too large with it.",
            short(3)
        )));
        adapted.refill = Some(Refill::CannotPay {
            from: pk(10),
            to: pk(3),
            lamports: 5_000,
            balance: 0,
        });
        assert!(rebuilt_note(&adapted).plain().contains(&format!(
            "{} holds 0 SOL, too little to send 0.000005 SOL besides what this transaction sends.",
            short(10)
        )));
    }

    #[test]
    fn a_rebuild_for_several_programmatic_signers_is_told_in_one_sentence() {
        let short = |n: u8| wallet_core::short_pubkey(&pk(n));
        assert_eq!(
            rebuilt_note(&rebuilt_for(&["Alice"])).plain(),
            format!("Rebuilt for {}: the instructions run through its authorization. Read it again before signing.", short(10))
        );
        assert_eq!(
            rebuilt_note(&rebuilt_for(&["Alice", "Bob"])).plain(),
            format!("Rebuilt for {} and {}: the instructions run through one authorization, which the authority of each signs. Read it again before signing.", short(10), short(11))
        );
        assert_eq!(
            rebuilt_note(&rebuilt_for(&["Alice", "Bob", "Carol"])).plain(),
            format!("Rebuilt for {}, {} and {}: the instructions run through one authorization, which the authority of each signs. Read it again before signing.", short(10), short(11), short(12))
        );
    }

    /// The XMSS account of `key` at `nonce`, as the chain holds it once
    /// every leaf below `next_leaf` is used.
    fn xmss_account(key: &[u8], next_leaf: u32, nonce: [u8; 32]) -> wallet_core::RawAccount {
        use wallet_core::vector::{seed, xmss_next_key, HEADER_LEN, PROGRAM_ID};
        let identity = xmss_next_key(key, next_leaf).unwrap();
        let mut data = vec![0u8; SchemeId::Xmss.account_len()];
        data[..32].copy_from_slice(&nonce);
        data[32..64].copy_from_slice(&seed(SchemeId::Xmss, &xmss_next_key(key, 0).unwrap()));
        data[64..96].copy_from_slice(SchemeId::Xmss.verifier().as_ref());
        crate::testing::vector_lens(&mut data, SchemeId::Xmss);
        data[96..104].copy_from_slice(&42u64.to_le_bytes());
        data[104] = 254;
        data[105] = 253;
        data[HEADER_LEN..].copy_from_slice(&identity);
        wallet_core::RawAccount {
            lamports: 1,
            data,
            owner: PROGRAM_ID,
            executable: false,
            rent_epoch: 0,
        }
    }

    #[test]
    fn an_xmss_transaction_is_built_again_for_the_leaf_its_key_device_asked_for() {
        use wallet_core::relay::{wrap_for_vector, xmss_keep, xmss_leaves, VectorWrap, XmssLeaf};
        use wallet_core::vector::{address, advance_message, read_advance, system_pda, PROGRAM_ID};
        let key = wallet_core::vector::new_xmss_authority().0;
        let account = address(&PROGRAM_ID, SchemeId::Xmss, &key).unwrap();
        let payer = pk(1);
        let nonce = [4u8; 32];
        // The site moves SOL from the wallet's address, the account's system PDA.
        let site = compile_v1(
            payer,
            vec![crate::testing::transfer_instruction(
                system_pda(&account),
                pk(2),
            )],
            None,
            Some(solana_hash::Hash::new_from_array([8; 32])),
        )
        .unwrap()
        .wire;
        let wrap = VectorWrap {
            account,
            scheme: SchemeId::Xmss,
            nonce,
            update: Some(xmss_keep(3).unwrap()),
        };
        let wire = wrap_for_vector(
            &decode_v1_transaction(&site).unwrap(),
            &[wrap],
            payer,
            solana_hash::Hash::new_from_array([8; 32]),
            1_000,
        )
        .unwrap();
        let tx = decode_v1_transaction(&wire).unwrap();
        // The chain says leaves below 3 are used, and the account moved on to
        // another nonce since the transaction was built.
        let moved = [6u8; 32];
        let rpc = FakeRpc {
            accounts: [(account, xmss_account(&key, 3, moved))].into(),
            ..FakeRpc::default()
        };

        let built = pollster::block_on(rebuild_for_leaf(&rpc, &tx, &[], &account, 7)).unwrap();
        let after = decode_v1_transaction(&built.wire).unwrap();
        assert_eq!(
            xmss_leaves(&after),
            vec![XmssLeaf {
                account,
                leaf: 7,
                signed: false
            }]
        );
        // Named over the nonce the chain holds now.
        let read = read_advance(&after.native_instructions()).unwrap();
        let made = advance_message(&after.native_instructions(), &payer, &[moved]).unwrap();
        assert_eq!(read.named_message, made);
        assert_eq!(built.context.len(), 1);
        assert_eq!(built.context[0].nonce, Some(moved));
        assert_eq!(built.context[0].leaf_floor, 7);
        assert_eq!(built.context[0].key.as_deref(), Some(key.as_slice()));
        assert_ne!(after.lifetime, tx.lifetime);
        assert_eq!(
            after.native_instructions().len(),
            tx.native_instructions().len()
        );

        // A leaf the chain says is used is refused, with the lowest it takes.
        let refused = pollster::block_on(rebuild_for_leaf(&rpc, &tx, &[], &account, 2));
        match refused {
            Err(FlowError::Refused(why)) => assert!(why.contains("leaf 3 or above"), "{why}"),
            other => panic!("not refused: {other:?}"),
        }
    }

    #[test]
    fn held_back_size_names_the_byte_count() {
        assert_eq!(
            held_back_note(&HeldBack::Size { bytes: 4412 }),
            "Going further would make it 4412 of 4096 bytes, so this transaction stops here. Finish it from Proposals."
        );
    }

    #[test]
    fn simulate_fitting_leaves_a_signed_transaction_alone() {
        let payer = KeypairSigner::new_random();
        let wire = compile_v1(
            payer.pubkey(),
            vec![crate::testing::transfer_instruction(payer.pubkey(), pk(2))],
            None,
            Some(solana_hash::Hash::default()),
        )
        .unwrap()
        .wire;
        let signed = apply_local_signatures(&wire, &[&payer as &dyn WalletSigner]).unwrap();
        assert!(decode_v1_transaction(&signed).unwrap().signers[0].filled);

        let rpc = FakeRpc {
            simulation: Some(SimulationReply {
                units_consumed: Some(150),
                loaded_accounts_data_size: Some(1_000),
                ..SimulationReply::default()
            }),
            ..FakeRpc::default()
        };
        let (fitted, _) = pollster::block_on(simulate_fitting(&rpc, &signed)).unwrap();
        assert_eq!(fitted, signed);
        assert!(decode_v1_transaction(&fitted).unwrap().signers[0].filled);
    }

    #[test]
    fn simulate_fitting_rewrites_limits_while_unsigned() {
        let tx = transfer(pk(1), pk(2));
        let rpc = FakeRpc {
            simulation: Some(SimulationReply {
                units_consumed: Some(150),
                loaded_accounts_data_size: Some(1_000),
                ..SimulationReply::default()
            }),
            ..FakeRpc::default()
        };
        let (fitted, _) = pollster::block_on(simulate_fitting(&rpc, &tx.wire)).unwrap();
        let budget = decode_v1_transaction(&fitted).unwrap().budget;
        assert_eq!(budget.compute_unit_limit, Some(165));
        assert_eq!(budget.loaded_accounts_data_size_limit, Some(1_100));
        assert!(!decode_v1_transaction(&fitted).unwrap().signers[0].filled);
    }

    #[test]
    fn a_failed_simulation_leaves_compute_at_the_maximum() {
        let tx = transfer(pk(1), pk(2));
        let rpc = FakeRpc {
            simulation: Some(SimulationReply {
                err: Some(
                    serde_json::json!({ "InstructionError": [0, "MissingRequiredSignature"] }),
                ),
                units_consumed: Some(150),
                loaded_accounts_data_size: Some(1_000),
                ..SimulationReply::default()
            }),
            ..FakeRpc::default()
        };
        let (fitted, _) = pollster::block_on(simulate_fitting(&rpc, &tx.wire)).unwrap();
        let budget = decode_v1_transaction(&fitted).unwrap().budget;
        // The network maximum.
        assert_eq!(budget.compute_unit_limit, Some(1_400_000));
        assert_eq!(budget.loaded_accounts_data_size_limit, Some(1_100));
    }
}
