//! The browser backend: JSON-RPC over the browser's `fetch`. It asks what the
//! desktop's client asks. Tests build it natively, where `reqwest` speaks the
//! same HTTP to a local port.

use crate::convert::{
    account_head, address_signature, landed_params, landed_tx, refusal, rpc_error,
    simulation_reply, stake_reward, statuses, token_account, token_accounts_params,
    SimulationParts,
};
use crate::naming::TxNaming;
use crate::v2::Raw;
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use reqwest::StatusCode;
use serde::de::DeserializeOwned;
use serde::Deserialize;
use serde_json::{json, Value};
use solana_account_decoder_client_types::UiAccount;
use solana_hash::Hash;
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use solana_transaction_status_client_types::{
    EncodedConfirmedTransactionWithStatusMeta, TransactionStatus, UiInnerInstructions,
    UiTransactionError,
};
use std::time::Duration;
use wallet_core::simulate::{SimulationReply, SimulationRequest};
use wallet_core::stake::{EpochInfo, StakeReward};
use wallet_core::{
    parse_wire, AddressSignature, DiscoveredTokenAccount, LandedTx, RawAccount, RpcError,
    SignatureStatus, TxId,
};

const SEND: &str = "sendTransaction";

pub struct Backend {
    http: reqwest::Client,
    url: String,
    timeout: Duration,
}

/// A value and the slot it was read at.
#[derive(Deserialize)]
struct At<T> {
    context: Context,
    value: T,
}

#[derive(Deserialize)]
struct Context {
    slot: u64,
}

#[derive(Deserialize)]
struct KeyedAccount {
    pubkey: String,
    account: UiAccount,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct LatestBlockhash {
    blockhash: String,
    last_valid_block_height: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ListedSignature {
    signature: String,
    slot: u64,
    err: Option<UiTransactionError>,
    block_time: Option<i64>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Simulated {
    err: Option<Value>,
    logs: Option<Vec<String>>,
    units_consumed: Option<u64>,
    loaded_accounts_data_size: Option<u32>,
    accounts: Option<Vec<Option<UiAccount>>>,
    inner_instructions: Option<Vec<UiInnerInstructions>>,
    return_data: Option<ReturnData>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct ReturnData {
    program_id: String,
    /// The data, and the name of its encoding.
    data: (String, String),
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Epoch {
    epoch: u64,
    slot_index: u64,
    slots_in_epoch: u64,
    absolute_slot: u64,
    block_height: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct InflationReward {
    epoch: u64,
    amount: u64,
    post_balance: u64,
    commission: Option<u8>,
}

/// The text of a request that got no answer, without the node's address. That
/// can hold an API key.
fn fetch_error(err: reqwest::Error) -> RpcError {
    if err.is_timeout() {
        return RpcError::Timeout;
    }
    let never_left = err.is_builder();
    let text = err.without_url().to_string();
    if never_left {
        RpcError::Message(text)
    } else {
        // A browser does not say whether the request left.
        RpcError::NoAnswer(text)
    }
}

/// An answer that cannot be read does not say a transaction was not taken.
fn unreadable(method: &str, why: impl std::fmt::Display) -> RpcError {
    let text = format!("The answer to {method} could not be read: {why}");
    if method == SEND {
        RpcError::NoAnswer(text)
    } else {
        RpcError::Message(text)
    }
}

/// The `result` in the node's answer to `method`.
fn result_of(method: &str, status: StatusCode, body: &str) -> Result<Value, RpcError> {
    if status == StatusCode::TOO_MANY_REQUESTS {
        return Err(RpcError::RateLimited);
    }
    // It may come from a proxy, after the node took the transaction.
    if method == SEND && status.is_server_error() {
        return Err(RpcError::NoAnswer(format!("HTTP {status}")));
    }
    let answer = serde_json::from_str::<Value>(body);
    if let Some(error) = answer.as_ref().ok().and_then(|answer| answer.get("error")) {
        if !error.is_null() {
            return Err(node_error(error));
        }
    }
    if !status.is_success() {
        return Err(rpc_error(format!("HTTP {status}")));
    }
    answer
        .map_err(|err| unreadable(method, err))?
        .get_mut("result")
        .map(Value::take)
        .ok_or_else(|| unreadable(method, "it has no result"))
}

/// A JSON-RPC error, worded as the desktop's client words it, with the logs of
/// a transaction that failed its simulation.
fn node_error(error: &Value) -> RpcError {
    let code = error["code"].as_i64().unwrap_or_default();
    let mut text = match error["message"].as_str() {
        Some(message) => format!("RPC response error {code}: {message}"),
        None => format!("RPC response error: {error}"),
    };
    let logs: Vec<&str> = error["data"]["logs"]
        .as_array()
        .map(|logs| logs.iter().filter_map(Value::as_str).collect())
        .unwrap_or_default();
    if !logs.is_empty() {
        text += &format!("; {} log messages:\n  {}", logs.len(), logs.join("\n  "));
    }
    refusal(code, text)
}

/// `rows`, when there is one for each thing asked about.
fn one_each<T>(method: &str, asked: usize, rows: Vec<T>) -> Result<Vec<T>, RpcError> {
    if rows.len() == asked {
        Ok(rows)
    } else {
        Err(unreadable(
            method,
            format!("{} answers to {asked} questions", rows.len()),
        ))
    }
}

fn raw_account(method: &str, account: &UiAccount) -> Result<RawAccount, RpcError> {
    account
        .to_account()
        .map(RawAccount::from)
        .ok_or_else(|| unreadable(method, "an account is not in base64"))
}

fn strings<T: ToString>(items: &[T]) -> Vec<String> {
    items.iter().map(T::to_string).collect()
}

impl Backend {
    pub fn new(url: &str, timeout: Duration) -> Self {
        Self {
            http: reqwest::Client::new(),
            url: url.to_owned(),
            timeout,
        }
    }

    async fn call<T: DeserializeOwned>(&self, method: &str, params: Value) -> Result<T, RpcError> {
        let request = json!({ "jsonrpc": "2.0", "id": 1, "method": method, "params": params });
        let response = self
            .http
            .post(&self.url)
            .header("content-type", "application/json")
            .timeout(self.timeout)
            .body(request.to_string())
            .send()
            .await
            .map_err(fetch_error)?;
        let status = response.status();
        let body = response.text().await.map_err(fetch_error)?;
        serde_json::from_value(result_of(method, status, &body)?)
            .map_err(|err| unreadable(method, err))
    }

    pub async fn genesis_hash(&self) -> Result<Hash, RpcError> {
        let method = "getGenesisHash";
        let hash: String = self.call(method, json!([])).await?;
        hash.parse().map_err(|err| unreadable(method, err))
    }

    pub async fn latest_blockhash(&self) -> Result<Hash, RpcError> {
        self.latest_blockhash_with_height()
            .await
            .map(|(hash, _)| hash)
    }

    pub async fn latest_blockhash_with_height(&self) -> Result<(Hash, u64), RpcError> {
        let method = "getLatestBlockhash";
        let latest: At<LatestBlockhash> = self
            .call(method, json!([{ "commitment": "confirmed" }]))
            .await?;
        let hash = latest.value.blockhash.parse();
        Ok((
            hash.map_err(|err| unreadable(method, err))?,
            latest.value.last_valid_block_height,
        ))
    }

    pub async fn block_height(&self) -> Result<u64, RpcError> {
        self.call("getBlockHeight", json!([{ "commitment": "confirmed" }]))
            .await
    }

    pub async fn blockhash_valid(&self, blockhash: &Hash) -> Result<bool, RpcError> {
        let params = json!([blockhash.to_string(), { "commitment": "confirmed" }]);
        let valid: At<bool> = self.call("isBlockhashValid", params).await?;
        Ok(valid.value)
    }

    pub async fn balance(&self, pubkey: &Pubkey) -> Result<u64, RpcError> {
        let params = json!([pubkey.to_string(), { "commitment": "confirmed" }]);
        let balance: At<u64> = self.call("getBalance", params).await?;
        Ok(balance.value)
    }

    pub async fn account(&self, pubkey: &Pubkey) -> Result<Option<RawAccount>, RpcError> {
        let method = "getAccountInfo";
        let params = json!([
            pubkey.to_string(),
            { "encoding": "base64", "commitment": "confirmed" }
        ]);
        let account: At<Option<UiAccount>> = self.call(method, params).await?;
        account
            .value
            .map(|account| raw_account(method, &account))
            .transpose()
    }

    /// `getMultipleAccounts` for at most 100 accounts, in the order asked,
    /// with `None` for one that does not exist, and the slot the node answered
    /// at. `slice` is how much of each account's data is asked for, and a
    /// `min_slot` above zero is one the node must have seen.
    async fn ui_accounts(
        &self,
        pubkeys: &[Pubkey],
        slice: Option<usize>,
        min_slot: u64,
    ) -> Result<(u64, Vec<Option<UiAccount>>), RpcError> {
        let method = "getMultipleAccounts";
        let mut config = json!({ "encoding": "base64", "commitment": "confirmed" });
        if let Some(length) = slice {
            config["dataSlice"] = json!({ "offset": 0, "length": length });
        }
        if min_slot > 0 {
            config["minContextSlot"] = json!(min_slot);
        }
        let answer: At<Vec<Option<UiAccount>>> =
            self.call(method, json!([strings(pubkeys), config])).await?;
        Ok((
            answer.context.slot,
            one_each(method, pubkeys.len(), answer.value)?,
        ))
    }

    /// At most 100 accounts, in the order asked.
    pub async fn accounts(&self, pubkeys: &[Pubkey]) -> Result<Vec<Option<RawAccount>>, RpcError> {
        self.ui_accounts(pubkeys, None, 0)
            .await?
            .1
            .into_iter()
            .map(|account| {
                account
                    .map(|account| raw_account("getMultipleAccounts", &account))
                    .transpose()
            })
            .collect()
    }

    /// The first `len` bytes of at most 100 accounts, in the order asked,
    /// and how long each account's data is. `None` for one that does not
    /// exist, and `Some(None)` for one whose length the node did not give.
    pub async fn account_heads(
        &self,
        pubkeys: &[Pubkey],
        len: usize,
    ) -> Result<Vec<Option<Option<(RawAccount, usize)>>>, RpcError> {
        let (_, accounts) = self.ui_accounts(pubkeys, Some(len), 0).await?;
        Ok(accounts
            .into_iter()
            .map(|account| account.map(account_head))
            .collect())
    }

    /// The balance of at most 100 accounts, in the order asked, without
    /// their data, and the slot the node answered at. `None` for one that
    /// does not exist. A `min_slot` above zero is one the node must have seen.
    pub async fn lamports(
        &self,
        pubkeys: &[Pubkey],
        min_slot: u64,
    ) -> Result<(u64, Vec<Option<u64>>), RpcError> {
        let (slot, accounts) = self.ui_accounts(pubkeys, Some(0), min_slot).await?;
        let lamports = accounts
            .into_iter()
            .map(|account| account.map(|account| account.lamports))
            .collect();
        Ok((slot, lamports))
    }

    /// The token accounts `owner` holds under `program`, from a node that
    /// has seen `min_slot` when it is above zero.
    pub async fn token_accounts(
        &self,
        owner: &Pubkey,
        program: Pubkey,
        min_slot: u64,
    ) -> Result<Vec<DiscoveredTokenAccount>, RpcError> {
        let params = token_accounts_params(owner, &program, min_slot);
        let keyed: At<Vec<KeyedAccount>> = self.call("getTokenAccountsByOwner", params).await?;
        Ok(keyed
            .value
            .iter()
            .filter_map(|row| token_account(*owner, &row.pubkey, &row.account.data))
            .collect())
    }

    /// The accounts of `program` that are `data_size` bytes long and hold
    /// `address` at `offset`.
    pub async fn program_accounts(
        &self,
        program: &Pubkey,
        data_size: u64,
        offset: usize,
        address: &Pubkey,
    ) -> Result<Vec<(Pubkey, RawAccount)>, RpcError> {
        let method = "getProgramAccounts";
        let params = json!([
            program.to_string(),
            {
                "encoding": "base64",
                "commitment": "confirmed",
                "filters": [
                    { "dataSize": data_size },
                    { "memcmp": { "offset": offset, "bytes": address.to_string() } },
                ],
            }
        ]);
        let rows: Vec<KeyedAccount> = self.call(method, params).await?;
        rows.iter()
            .map(|row| {
                let pubkey = row.pubkey.parse().map_err(|err| unreadable(method, err))?;
                Ok((pubkey, raw_account(method, &row.account)?))
            })
            .collect()
    }

    pub async fn send(&self, wire: &[u8]) -> Result<Signature, RpcError> {
        let params = json!([STANDARD.encode(wire), self.send_config()]);
        let answered: String = self.call(SEND, params).await?;
        let signature = answered.parse().map_err(|err| unreadable(SEND, err))?;
        let own = parse_wire(wire).ok().and_then(|tx| tx.signature());
        if own.is_some_and(|own| own != signature) {
            return Err(unreadable(SEND, "it names another transaction"));
        }
        Ok(signature)
    }

    /// One request by its parameters, answered with the node's `result` as
    /// it wrote it: what [`crate::v2`] asks with, where the client's own
    /// calls take or answer a signature.
    pub async fn raw(&self, request: Raw, params: Value) -> Result<Value, RpcError> {
        self.call(request.method(), params).await
    }

    /// The commitment every request is made at, as a request writes it.
    pub fn commitment(&self) -> Value {
        json!("confirmed")
    }

    /// The options [`Self::send`] sends a transaction with.
    pub fn send_config(&self) -> Value {
        json!({ "encoding": "base64", "preflightCommitment": "confirmed" })
    }

    /// The options [`Self::simulate`] simulates `request` with.
    pub fn simulate_config(&self, request: &SimulationRequest) -> Value {
        json!({
            "encoding": "base64",
            "commitment": "confirmed",
            "sigVerify": false,
            "replaceRecentBlockhash": request.replace_recent_blockhash,
            "innerInstructions": true,
            "accounts": { "encoding": "base64", "addresses": strings(&request.watched) },
        })
    }

    pub async fn signature_statuses(
        &self,
        signatures: &[Signature],
    ) -> Result<Vec<Option<SignatureStatus>>, RpcError> {
        Ok(self.statuses_at(signatures, false).await?.1)
    }

    pub async fn search_signature_statuses(
        &self,
        signatures: &[Signature],
    ) -> Result<(u64, Vec<Option<SignatureStatus>>), RpcError> {
        self.statuses_at(signatures, true).await
    }

    async fn statuses_at(
        &self,
        signatures: &[Signature],
        search: bool,
    ) -> Result<(u64, Vec<Option<SignatureStatus>>), RpcError> {
        let method = "getSignatureStatuses";
        let mut params = vec![json!(strings(signatures))];
        if search {
            params.push(json!({ "searchTransactionHistory": true }));
        }
        let answer: At<Vec<Option<TransactionStatus>>> = self.call(method, params.into()).await?;
        let answered = one_each(method, signatures.len(), answer.value)?;
        Ok((answer.context.slot, statuses(answered)))
    }

    pub async fn signatures_for_address(
        &self,
        naming: &TxNaming,
        address: &Pubkey,
        limit: usize,
    ) -> Result<Vec<TxId>, RpcError> {
        let listed = self.address_history(naming, address, limit, None).await?;
        Ok(listed.into_iter().map(|entry| entry.signature).collect())
    }

    /// The transactions that named `address`, before the one signed
    /// `before` when there is one. An entry whose name cannot be read is
    /// left out: the rest of the page stands.
    pub async fn address_history(
        &self,
        naming: &TxNaming,
        address: &Pubkey,
        limit: usize,
        before: Option<&Signature>,
    ) -> Result<Vec<AddressSignature>, RpcError> {
        let mut config = json!({ "limit": limit });
        if let Some(before) = before {
            config["before"] = json!(before.to_string());
        }
        let listed: Vec<ListedSignature> = self
            .call(
                "getSignaturesForAddress",
                json!([address.to_string(), config]),
            )
            .await?;
        Ok(listed
            .into_iter()
            .filter_map(|entry| {
                address_signature(
                    naming,
                    &entry.signature,
                    entry.slot,
                    entry.block_time,
                    entry.err.map(|err| err.to_string()),
                )
            })
            .collect())
    }

    pub async fn landed_transaction(
        &self,
        signature: &Signature,
    ) -> Result<Option<LandedTx>, RpcError> {
        let answer: Option<EncodedConfirmedTransactionWithStatusMeta> = self
            .call("getTransaction", landed_params(signature))
            .await?;
        answer.map(landed_tx).transpose()
    }

    pub async fn simulate(&self, request: &SimulationRequest) -> Result<SimulationReply, RpcError> {
        let params = json!([
            STANDARD.encode(&request.wire),
            self.simulate_config(request)
        ]);
        let simulated: At<Simulated> = self.call("simulateTransaction", params).await?;
        let result = simulated.value;
        Ok(simulation_reply(SimulationParts {
            err: result.err,
            logs: result.logs,
            units_consumed: result.units_consumed,
            loaded_accounts_data_size: result.loaded_accounts_data_size,
            accounts: result.accounts,
            inner_instructions: result.inner_instructions,
            return_data: result
                .return_data
                .map(|returned| (returned.program_id, returned.data.0)),
        }))
    }

    pub async fn epoch_info(&self) -> Result<EpochInfo, RpcError> {
        let info: Epoch = self
            .call("getEpochInfo", json!([{ "commitment": "confirmed" }]))
            .await?;
        Ok(EpochInfo {
            epoch: info.epoch,
            slot_index: info.slot_index,
            slots_in_epoch: info.slots_in_epoch,
            slot: info.absolute_slot,
            block_height: info.block_height,
        })
    }

    pub async fn rent_exemption(&self, data_len: usize) -> Result<u64, RpcError> {
        self.call("getMinimumBalanceForRentExemption", json!([data_len]))
            .await
    }

    pub async fn stake_minimum_delegation(&self) -> Result<u64, RpcError> {
        let params = json!([{ "commitment": "confirmed" }]);
        let least: At<u64> = self.call("getStakeMinimumDelegation", params).await?;
        Ok(least.value)
    }

    pub async fn inflation_rewards(
        &self,
        accounts: &[Pubkey],
        epoch: u64,
    ) -> Result<Vec<StakeReward>, RpcError> {
        let method = "getInflationReward";
        let params = json!([strings(accounts), { "epoch": epoch, "commitment": "confirmed" }]);
        let rows: Vec<Option<InflationReward>> = self.call(method, params).await?;
        Ok(accounts
            .iter()
            .zip(one_each(method, accounts.len(), rows)?)
            .filter_map(|(account, row)| {
                let row = row?;
                stake_reward(
                    *account,
                    row.epoch,
                    row.amount,
                    row.post_balance,
                    row.commission,
                )
            })
            .collect())
    }
}
