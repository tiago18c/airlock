//! The local chain behind the port the app reaches a node through.

use super::{logs, Chain};
use async_trait::async_trait;
use solana_hash::Hash;
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use std::sync::Mutex;
use wallet_core::simulate::{SimulationReply, SimulationRequest};
use wallet_core::spl::{Mint, TokenAccount};
use wallet_core::stake::{EpochInfo, StakeReward};
use wallet_core::{
    DiscoveredTokenAccount, RawAccount, RpcError, SignatureStatus, SolanaRpc, TxId,
    TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID,
};

/// It answers what a node reads from accounts, and simulates as a node does,
/// without checking signatures. What a node keeps an index for, token
/// accounts by owner and a program's accounts, it answers by going through
/// every account it has. It keeps the transactions that landed, for the
/// history of an address and a landed transaction; the signatures of an
/// address alone it makes up from whether it has an account.
pub struct Node(pub Mutex<Chain>);

impl Node {
    pub fn chain(&self) -> std::sync::MutexGuard<'_, Chain> {
        self.0.lock().unwrap()
    }

    /// Every account the chain holds that `keep` keeps.
    fn scan(&self, keep: impl Fn(&RawAccount) -> bool) -> Vec<(Pubkey, RawAccount)> {
        let chain = self.chain();
        let mut found: Vec<(Pubkey, RawAccount)> = chain
            .svm
            .accounts_db()
            .inner
            .iter()
            .map(|(address, account)| {
                let account: solana_account::Account = account.clone().into();
                (*address, RawAccount::from(account))
            })
            .filter(|(_, account)| account.lamports > 0 && keep(account))
            .collect();
        found.sort_by_key(|(address, _)| *address);
        found
    }
}

/// A transaction's error as a node's JSON has it: an instruction's error as
/// `{"InstructionError": [index, detail]}`, a program's own code as
/// `{"Custom": code}`, anything else by its name.
fn as_node_words(err: &solana_transaction::TransactionError) -> serde_json::Value {
    match err {
        solana_transaction::TransactionError::InstructionError(index, detail) => {
            let named = format!("{detail:?}");
            let code = named
                .strip_prefix("Custom(")
                .and_then(|rest| rest.strip_suffix(')'))
                .and_then(|code| code.parse::<u32>().ok());
            let detail = match code {
                Some(code) => serde_json::json!({ "Custom": code }),
                None => serde_json::Value::String(named),
            };
            serde_json::json!({ "InstructionError": [index, detail] })
        }
        other => serde_json::Value::String(format!("{other:?}")),
    }
}

fn not_served<T>(what: &str) -> Result<T, RpcError> {
    Err(RpcError::Message(format!(
        "The test chain does not serve {what}."
    )))
}

#[async_trait]
impl SolanaRpc for Node {
    async fn get_balance(&self, pubkey: &Pubkey) -> Result<u64, RpcError> {
        Ok(self.chain().balance(pubkey))
    }

    async fn get_account(&self, pubkey: &Pubkey) -> Result<Option<RawAccount>, RpcError> {
        Ok(self.chain().account(pubkey))
    }

    /// The token accounts of either token program that `owner` owns.
    async fn get_token_accounts_by_owner(
        &self,
        owner: &Pubkey,
    ) -> Result<Vec<DiscoveredTokenAccount>, RpcError> {
        let found = self.scan(|raw| {
            [TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID].contains(&raw.owner)
                && TokenAccount::parse(raw).is_some_and(|account| account.owner == *owner)
        });
        let chain = self.chain();
        Ok(found
            .into_iter()
            .filter_map(|(pubkey, raw)| {
                let account = TokenAccount::parse(&raw)?;
                let decimals = chain
                    .account(&account.mint)
                    .and_then(|mint| Mint::parse(&mint))
                    .map_or(0, |mint| mint.decimals);
                Some(DiscoveredTokenAccount {
                    pubkey,
                    owner: account.owner,
                    mint: account.mint,
                    amount: account.amount,
                    decimals,
                })
            })
            .collect())
    }

    async fn get_program_accounts(
        &self,
        program: &Pubkey,
        data_size: u64,
        offset: usize,
        address: &Pubkey,
    ) -> Result<Vec<(Pubkey, RawAccount)>, RpcError> {
        Ok(self.scan(|raw| {
            raw.owner == *program
                && raw.data.len() as u64 == data_size
                && raw.data.get(offset..offset + 32) == Some(address.as_ref())
        }))
    }

    async fn get_latest_blockhash(&self) -> Result<Hash, RpcError> {
        self.get_latest_blockhash_with_height()
            .await
            .map(|(hash, _)| hash)
    }

    async fn get_latest_blockhash_with_height(&self) -> Result<(Hash, u64), RpcError> {
        Ok((self.chain().latest_blockhash(), 150))
    }

    async fn get_block_height(&self) -> Result<u64, RpcError> {
        Ok(0)
    }

    async fn is_blockhash_valid(&self, _blockhash: &Hash) -> Result<bool, RpcError> {
        Ok(true)
    }

    async fn send_transaction(&self, wire: &[u8]) -> Result<TxId, RpcError> {
        // A node answers with the fee payer's signature: the first after the message.
        let message = wallet_core::decode_v1_transaction(wire)
            .map_err(|err| RpcError::Message(err.to_string()))?
            .message;
        let first = wire
            .get(message.len()..message.len() + wallet_core::SIGNATURE_BYTES)
            .and_then(|bytes| Signature::try_from(bytes).ok())
            .unwrap_or_default();
        self.chain()
            .send_wire(wire)
            .map(|_| TxId::Signature(first))
            .map_err(|failure| RpcError::Message(logs(&failure)))
    }

    async fn get_signature_statuses(
        &self,
        _signatures: &[TxId],
    ) -> Result<Vec<Option<SignatureStatus>>, RpcError> {
        not_served("signature statuses")
    }

    /// The test chain keeps no history: an address with an account counts as
    /// used, and any other as never seen.
    async fn get_signatures_for_address(
        &self,
        address: &Pubkey,
        limit: usize,
    ) -> Result<Vec<TxId>, RpcError> {
        Ok(match self.chain().account(address) {
            Some(_) => vec![TxId::Signature(Signature::default()); limit.min(1)],
            None => Vec::new(),
        })
    }

    /// The transactions that landed naming `address`, newest first, as a
    /// node lists them.
    async fn get_address_history(
        &self,
        address: &Pubkey,
        limit: usize,
        before: Option<&TxId>,
    ) -> Result<Vec<wallet_core::AddressSignature>, RpcError> {
        let chain = self.chain();
        let newest_first = chain.landed.iter().enumerate().rev();
        let mut listed: Vec<wallet_core::AddressSignature> = newest_first
            .filter(|(_, (_, _, named))| named.contains(address))
            .map(|(slot, (signature, _, _))| wallet_core::AddressSignature {
                signature: TxId::Signature(*signature),
                slot: slot as u64,
                block_time: None,
                err: None,
            })
            .collect();
        if let Some(before) = before {
            let at = listed.iter().position(|entry| entry.signature == *before);
            listed.drain(..at.map_or(listed.len(), |at| at + 1));
        }
        listed.truncate(limit);
        Ok(listed)
    }

    /// A transaction that landed, as a node keeps it.
    async fn get_landed_transaction(
        &self,
        signature: &TxId,
    ) -> Result<Option<wallet_core::LandedTx>, RpcError> {
        let chain = self.chain();
        Ok(chain
            .landed
            .iter()
            .enumerate()
            .find(|(_, (landed, _, _))| TxId::Signature(*landed) == *signature)
            .map(|(slot, (_, wire, _))| wallet_core::LandedTx {
                slot: slot as u64,
                block_time: None,
                wire: wire.clone(),
                err: None,
                fee: 5_000,
                loaded_writable: Vec::new(),
                loaded_readonly: Vec::new(),
                pre_balances: Vec::new(),
                post_balances: Vec::new(),
                token_balances: Vec::new(),
                logs: Vec::new(),
            }))
    }

    /// As a node does with `sigVerify` off: a blockhash it is told to replace
    /// is not checked, the watched accounts' balances after are answered, and
    /// a failure is the runtime's error as a node words it in JSON.
    async fn simulate(&self, request: &SimulationRequest) -> Result<SimulationReply, RpcError> {
        let chain = self.chain();
        let (meta, err, balances) = match chain
            .simulate_wire_as_node(&request.wire, request.replace_recent_blockhash)
        {
            Ok(simulated) => {
                let balances = request
                    .watched
                    .iter()
                    .map(|watched| {
                        simulated
                            .post_accounts
                            .iter()
                            .find(|(address, _)| address == watched)
                            .map(|(_, account)| solana_account::ReadableAccount::lamports(account))
                            .unwrap_or_else(|| chain.balance(watched))
                    })
                    .collect();
                (simulated.meta, None, balances)
            }
            Err(failure) => {
                let err = as_node_words(&failure.err);
                let balances = request
                    .watched
                    .iter()
                    .map(|watched| chain.balance(watched))
                    .collect();
                (failure.meta, Some(err), balances)
            }
        };
        Ok(SimulationReply {
            err,
            logs: meta.logs,
            units_consumed: Some(meta.compute_units_consumed),
            loaded_accounts_data_size: Some(meta.loaded_accounts_data_size),
            balances,
            ..SimulationReply::default()
        })
    }

    /// The epoch the Clock sysvar says it is.
    async fn get_epoch_info(&self) -> Result<EpochInfo, RpcError> {
        // The Clock's epoch is its third eight bytes.
        let clock = Pubkey::from_str_const("SysvarC1ock11111111111111111111111111111111");
        let epoch = self
            .chain()
            .account(&clock)
            .and_then(|raw| Some(u64::from_le_bytes(raw.data.get(16..24)?.try_into().ok()?)))
            .unwrap_or(0);
        Ok(EpochInfo {
            epoch,
            slot_index: 0,
            slots_in_epoch: 432_000,
            ..EpochInfo::default()
        })
    }

    async fn get_rent_exemption(&self, data_len: usize) -> Result<u64, RpcError> {
        Ok(self.chain().rent(data_len))
    }

    async fn get_stake_minimum_delegation(&self) -> Result<u64, RpcError> {
        not_served("the minimum delegation")
    }

    async fn get_stake_rewards(
        &self,
        _accounts: &[Pubkey],
        _epoch: u64,
    ) -> Result<Vec<StakeReward>, RpcError> {
        not_served("stake rewards")
    }
}
