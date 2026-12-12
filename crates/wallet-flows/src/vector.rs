//! Vector wallets: what signing for one needs from the chain, the
//! transaction that creates its account, and the one that moves it to a key
//! another device signed for.

use crate::error::{FlowError, Prepared};
use solana_pubkey::Pubkey;
use wallet_core::protocol::KeyRotation;
use wallet_core::relay::{vector_accounts, VectorContext};
use wallet_core::vector::{
    address, initialize as build_initialize, initialize_mldsa44 as build_initialize_mldsa44,
    rotation as build_rotation, rotation_message, system_pda, verify, xmss_next_key, SchemeId,
    VectorAccount, MLDSA44_SCRATCH_LEN, PROGRAM_ID,
};
use wallet_core::{
    apply_local_signatures, compile_v1_budget, ComputeBudgetSpec, DecodedTx, KeypairSigner,
    RpcError, SolanaRpc, WalletSigner,
};

/// What is known of each Vector account the `Advance` of `tx` lists: what
/// the chain says now, over what `known` says.
///
/// The nonce and the key that verifies come from the account. A key the
/// account does not keep (Falcon-512's) comes from `known`. An account the
/// node does not have, or that is not a complete Vector account, is as
/// `known` says, or left out.
pub async fn read_context(
    rpc: &dyn SolanaRpc,
    tx: &DecodedTx,
    known: &[VectorContext],
) -> Result<Vec<VectorContext>, RpcError> {
    let listed = vector_accounts(tx);
    let read = rpc.get_accounts(&listed).await?;
    Ok(listed
        .iter()
        .zip(read)
        .filter_map(|(address, raw)| {
            let before = known.iter().find(|context| context.account == *address);
            let Some(account) = raw.and_then(|raw| VectorAccount::parse(&PROGRAM_ID, &raw).ok())
            else {
                return before.cloned();
            };
            let key = account
                .current_key()
                .map(<[u8]>::to_vec)
                .or_else(|| before.and_then(|context| context.key.clone()));
            Some(VectorContext {
                account: *address,
                scheme: account.scheme,
                nonce: Some(account.nonce),
                key,
                leaf_floor: account.next_leaf().unwrap_or(0),
            })
        })
        .collect())
}

/// The Vector account at `address`, when it is a complete account of our
/// program. `None` when the node has no account there, or one that is not
/// ours or not yet fully expanded.
pub async fn read_account(
    rpc: &dyn SolanaRpc,
    address: &Pubkey,
) -> Result<Option<VectorAccount>, RpcError> {
    let Some(raw) = rpc.get_account(address).await? else {
        return Ok(None);
    };
    Ok(VectorAccount::parse(&PROGRAM_ID, &raw).ok())
}

/// [`read_account`] for each of `addresses`, in the order asked, in one
/// request per hundred.
pub async fn read_accounts(
    rpc: &dyn SolanaRpc,
    addresses: &[Pubkey],
) -> Result<Vec<Option<VectorAccount>>, RpcError> {
    Ok(rpc
        .get_accounts(addresses)
        .await?
        .into_iter()
        .map(|raw| raw.and_then(|raw| VectorAccount::parse(&PROGRAM_ID, &raw).ok()))
        .collect())
}

/// What creating an account of a scheme costs its payer, in lamports, as the
/// node prices rent.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct InitializeCost {
    /// Rent for the complete account, which stays in it.
    pub rent: u64,
    /// Rent for the scratch account an ML-DSA-44 key is prepared in: held
    /// while the transaction runs, and returned to the payer when it closes
    /// the scratch account at its end. `None` for a scheme without one.
    pub scratch_deposit: Option<u64>,
}

/// What [`initialize`] for `scheme` costs its payer.
pub async fn initialize_cost(
    rpc: &dyn SolanaRpc,
    scheme: SchemeId,
) -> Result<InitializeCost, RpcError> {
    let rent = rpc.get_rent_exemption(scheme.account_len()).await?;
    let scratch_deposit = if scheme.needs_scratch() {
        Some(scratch_rent(rpc).await?)
    } else {
        None
    };
    Ok(InitializeCost {
        rent,
        scratch_deposit,
    })
}

/// Rent for the scratch account of an ML-DSA-44 `Initialize`.
async fn scratch_rent(rpc: &dyn SolanaRpc) -> Result<u64, RpcError> {
    rpc.get_rent_exemption(MLDSA44_SCRATCH_LEN).await
}

/// The transaction that creates the Vector account of `key` under `scheme`,
/// paid by `payer`. The address is derived here so the caller can check it
/// matches the wallet.
///
/// An ML-DSA-44 account is made in one transaction of six instructions
/// that a fresh scratch account signs along with `payer`: the verifier
/// expands the key into it, three `Initialize`s copy it into the account,
/// and the scratch account is closed back to `payer`. Its keypair is made
/// here, signs the transaction, and is dropped before this returns, so the
/// transaction comes back with the scratch signature in it and only the fee
/// payer's to add. Its message does not change on the Sign screen until it
/// has to move to another blockhash: then the scratch account, which the
/// chain has never seen, is taken for a one-time key, and a key made on the
/// device takes its place and signs (`refresh_blockhash` in the app). No
/// other fee payer can be swapped in, since `CreateAccount` names the payer.
pub async fn initialize(
    rpc: &dyn SolanaRpc,
    payer: Pubkey,
    scheme: SchemeId,
    key: &[u8],
) -> Result<Prepared, FlowError> {
    let account = address(&PROGRAM_ID, scheme, key).map_err(FlowError::refused)?;
    let scratch = scheme.needs_scratch().then(KeypairSigner::new_random);
    let (instructions, budget) = match &scratch {
        None => (
            build_initialize(&payer, scheme, key).map_err(FlowError::refused)?,
            ComputeBudgetSpec::default(),
        ),
        Some(scratch) => {
            let lamports = scratch_rent(rpc).await?;
            let instructions = build_initialize_mldsa44(&payer, &scratch.pubkey(), lamports, key)
                .map_err(FlowError::refused)?;
            // Expanding the key and copying it three times takes about 1.1M CU.
            let budget = ComputeBudgetSpec {
                cu_limit: Some(MLDSA44_INITIALIZE_CU),
                ..ComputeBudgetSpec::default()
            };
            (instructions, budget)
        }
    };
    let (blockhash, _) = rpc.get_latest_blockhash_with_height().await?;
    let compiled = compile_v1_budget(payer, instructions, None, Some(blockhash), budget)
        .map_err(FlowError::refused)?;
    let wire = match &scratch {
        None => compiled.wire,
        Some(scratch) => {
            apply_local_signatures(&compiled.wire, &[scratch]).map_err(FlowError::refused)?
        }
    };
    drop(scratch);
    let wallet = system_pda(&account);
    let note = wallet_core::Phrase::default()
        .t("This creates the Vector account ")
        .a(account)
        .t(", which keeps the key and nonce of the wallet at ")
        .a(wallet)
        .t(". The fee payer pays its rent. What the wallet already holds stays where it is.");
    Ok(Prepared { wire, note })
}

/// Compute units the transaction that creates an ML-DSA-44 account asks
/// for: it uses about 1.1M.
pub const MLDSA44_INITIALIZE_CU: u32 = 1_400_000;

/// The transaction that moves the Vector account made from `key` under
/// `scheme` to the key `rotation` names, paid by `payer`. The device that
/// holds the key signed it at each nonce the account may be at. The one the
/// account holds now is written in and checked against its key.
pub async fn rotate(
    rpc: &dyn SolanaRpc,
    payer: Pubkey,
    scheme: SchemeId,
    key: &[u8],
    rotation: &KeyRotation,
) -> Result<Prepared, FlowError> {
    let account = address(&PROGRAM_ID, scheme, key).map_err(FlowError::refused)?;
    if rotation.account != account.to_bytes() || rotation.verifier != scheme.verifier().to_bytes() {
        return Err(FlowError::refused(
            "this rotation is for another account than this wallet's",
        ));
    }
    let held = read_account(rpc, &account)
        .await?
        .ok_or_else(|| FlowError::refused("this account is not initialized on this cluster"))?;
    if held.holds(&rotation.next_key) {
        return Err(FlowError::refused(
            "the account already holds this key: the rotation has landed",
        ));
    }
    let signed = rotation
        .signed
        .iter()
        .find(|signed| signed.nonce == held.nonce)
        .ok_or_else(|| {
            FlowError::refused(
                "it was signed at nonces this account is not at. The account acted after it was made, or the device that made it missed a transaction. Make the rotation again there, after it signs the transaction this device sends next.",
            )
        })?;
    // What the `Verify` names: a Winternitz key as it is, an XMSS key at its
    // first leaf.
    let named = match scheme {
        SchemeId::Xmss => xmss_next_key(&rotation.next_key, 0).map_err(FlowError::refused)?,
        SchemeId::Winternitz => rotation.next_key.clone(),
        SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 => {
            return Err(FlowError::refused(
                "a key of this scheme never changes, so its account has no next key to move to",
            ))
        }
    };
    let message = rotation_message(scheme, key, &named, &held.nonce).map_err(FlowError::refused)?;
    verify(scheme, held.identity(), &message, &named, &signed.signature)
        .map_err(FlowError::refused)?;
    let instructions = build_rotation(scheme, key, &named, &message, &signed.signature)
        .map_err(FlowError::refused)?;
    let budget = ComputeBudgetSpec {
        cu_limit: Some(scheme.advance_cu() + 20_000),
        ..ComputeBudgetSpec::default()
    };
    let (blockhash, _) = rpc.get_latest_blockhash_with_height().await?;
    let compiled = compile_v1_budget(payer, instructions, None, Some(blockhash), budget)
        .map_err(FlowError::refused)?;
    let note = wallet_core::Phrase::default()
        .t("This moves the Vector account ")
        .a(account)
        .t(" to its next key, as the device that holds the key signed it. The fee payer pays the fee, and nothing else changes.");
    Ok(Prepared {
        wire: compiled.wire,
        note,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{pk, FakeRpc};
    use wallet_core::{decode_v1_transaction, KeypairSigner, WalletSigner};

    #[test]
    fn initialize_is_paid_by_the_fee_payer_and_names_the_account() {
        let rpc = FakeRpc::default();
        let payer = pk(2);
        let key = KeypairSigner::new_random();
        let bytes = key.pubkey().to_bytes();
        let account = address(&PROGRAM_ID, SchemeId::Ed25519, &bytes).unwrap();
        let made = pollster::block_on(initialize(&rpc, payer, SchemeId::Ed25519, &bytes)).unwrap();
        let tx = decode_v1_transaction(&made.wire).unwrap();
        assert_eq!(tx.fee_payer(), Some(payer));
        assert!(tx.accounts.iter().any(|meta| meta.pubkey == account));
        assert!(made.note.0.contains(&wallet_core::Part::Address(account)));
    }

    #[test]
    fn an_mldsa_account_comes_signed_by_its_scratch_account_with_the_payers_left() {
        let rpc = FakeRpc::default();
        let payer = pk(2);
        let (key, _) = wallet_core::vector::new_mldsa44_authority();
        let made = pollster::block_on(initialize(&rpc, payer, SchemeId::MlDsa44, &key)).unwrap();
        let tx = decode_v1_transaction(&made.wire).unwrap();
        assert_eq!(tx.fee_payer(), Some(payer));
        assert_eq!(tx.signers.len(), 2);
        assert!(!tx.signers[0].filled);
        assert!(tx.signers[1].valid);
        assert_eq!(tx.instructions.len(), 6);
        assert_eq!(tx.budget.compute_unit_limit, Some(MLDSA44_INITIALIZE_CU));
        // A fresh scratch account each time.
        let again = pollster::block_on(initialize(&rpc, payer, SchemeId::MlDsa44, &key)).unwrap();
        let other = decode_v1_transaction(&again.wire).unwrap();
        assert_ne!(other.signers[1].pubkey, tx.signers[1].pubkey);
    }

    #[test]
    fn only_an_mldsa_account_holds_a_scratch_deposit_besides_its_rent() {
        let rpc = FakeRpc::default();
        let rent = 2_282_880;
        for scheme in SchemeId::ALL {
            let cost = pollster::block_on(initialize_cost(&rpc, scheme)).unwrap();
            assert_eq!(cost.rent, rent);
            assert_eq!(
                cost.scratch_deposit,
                scheme.needs_scratch().then_some(rent),
                "{scheme:?}"
            );
        }
    }

    #[test]
    fn a_missing_account_reads_as_none() {
        let found = pollster::block_on(read_account(&FakeRpc::default(), &pk(9))).unwrap();
        assert!(found.is_none());
    }
}
