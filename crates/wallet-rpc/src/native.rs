//! The desktop backend: Agave's `solana-client`.

use crate::convert::{
    account_head, address_signature, landed_params, landed_tx, refusal, rpc_error,
    simulation_reply, stake_reward, statuses, token_account, token_accounts_params,
    SimulationParts,
};
use crate::naming::TxNaming;
use crate::v2::Raw;
use serde_json::{json, Value};
use solana_account_decoder_client_types::{UiAccountEncoding, UiDataSliceConfig};
use solana_client::client_error::{reqwest, ClientError, ClientErrorKind};
use solana_client::nonblocking::rpc_client::RpcClient;
use solana_client::rpc_config::{
    RpcAccountInfoConfig, RpcProgramAccountsConfig, RpcSendTransactionConfig,
    RpcSimulateTransactionAccountsConfig, RpcSimulateTransactionConfig,
};
use solana_client::rpc_filter::{Memcmp, RpcFilterType};
use solana_client::rpc_request::{self, RpcRequest};
use solana_client::rpc_response::{Response, RpcKeyedAccount};
use solana_commitment_config::CommitmentConfig;
use solana_hash::Hash;
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use solana_transaction_agave::versioned::VersionedTransaction;
use solana_transaction_status_client_types::{
    EncodedConfirmedTransactionWithStatusMeta, UiTransactionEncoding,
};
use std::time::Duration;
use wallet_core::simulate::{SimulationReply, SimulationRequest};
use wallet_core::stake::{EpochInfo, StakeReward};
use wallet_core::{
    AddressSignature, DiscoveredTokenAccount, LandedTx, RawAccount, RpcError, SignatureStatus, TxId,
};

pub struct Backend {
    client: RpcClient,
}

/// The text of an HTTP error, without the node's address. That can hold an API
/// key, and this text reaches sites, the notices and the logs.
fn http_error_text(err: &reqwest::Error) -> String {
    let text = err.to_string();
    match err.url() {
        Some(url) => text
            .replace(&format!(" for url ({url})"), "")
            .replace(url.as_str(), "the node"),
        None => text,
    }
}

/// The client's error, with a timeout, a node that could not be reached and a
/// request that got no answer told apart from an answer the node gave.
fn client_error(err: ClientError) -> RpcError {
    match err.kind() {
        ClientErrorKind::Reqwest(inner) if inner.is_timeout() => RpcError::Timeout,
        ClientErrorKind::Reqwest(inner) if inner.is_connect() => {
            RpcError::Unreachable(http_error_text(inner))
        }
        ClientErrorKind::Reqwest(inner) => rpc_error(http_error_text(inner)),
        ClientErrorKind::Io(inner) => RpcError::NoAnswer(inner.to_string()),
        ClientErrorKind::RpcError(rpc_request::RpcError::RpcResponseError { code, .. }) => {
            refusal(*code, err.to_string())
        }
        _ => rpc_error(err),
    }
}

/// The error of a send. A server error may come from a proxy in front of the
/// node, and a body that cannot be read says nothing either, so neither says
/// the transaction was not taken.
fn send_error(err: ClientError) -> RpcError {
    match err.kind() {
        ClientErrorKind::Reqwest(inner)
            if inner.is_decode()
                || inner
                    .status()
                    .is_some_and(|status| status.is_server_error()) =>
        {
            RpcError::NoAnswer(http_error_text(inner))
        }
        ClientErrorKind::SerdeJson(inner) => RpcError::NoAnswer(inner.to_string()),
        _ => client_error(err),
    }
}

/// The client sends and simulates a typed transaction. It writes it back out
/// in the same wire layout it is read from here. Legacy, v0 and v1 all
/// deserialize as [`VersionedTransaction`]. A v2 transaction does not, and
/// goes out as its bytes: see [`crate::v2`].
fn typed(wire: &[u8]) -> Result<VersionedTransaction, RpcError> {
    wincode::deserialize(wire)
        .map_err(|err| RpcError::Message(format!("The transaction could not be read: {err}")))
}

impl Backend {
    pub fn new(url: &str, timeout: Duration) -> Self {
        Self {
            client: RpcClient::new_with_timeout_and_commitment(
                url.to_string(),
                timeout,
                CommitmentConfig::confirmed(),
            ),
        }
    }

    pub async fn genesis_hash(&self) -> Result<Hash, RpcError> {
        self.client.get_genesis_hash().await.map_err(client_error)
    }

    pub async fn latest_blockhash(&self) -> Result<Hash, RpcError> {
        self.latest_blockhash_with_height()
            .await
            .map(|(hash, _)| hash)
    }

    pub async fn latest_blockhash_with_height(&self) -> Result<(Hash, u64), RpcError> {
        self.client
            .get_latest_blockhash_with_commitment(self.client.commitment())
            .await
            .map_err(client_error)
    }

    pub async fn block_height(&self) -> Result<u64, RpcError> {
        self.client.get_block_height().await.map_err(client_error)
    }

    pub async fn blockhash_valid(&self, blockhash: &Hash) -> Result<bool, RpcError> {
        self.client
            .is_blockhash_valid(blockhash, self.client.commitment())
            .await
            .map_err(client_error)
    }

    pub async fn balance(&self, pubkey: &Pubkey) -> Result<u64, RpcError> {
        self.client.get_balance(pubkey).await.map_err(client_error)
    }

    pub async fn account(&self, pubkey: &Pubkey) -> Result<Option<RawAccount>, RpcError> {
        self.client
            .get_account_with_commitment(pubkey, self.client.commitment())
            .await
            .map(|answer| answer.value.map(RawAccount::from))
            .map_err(client_error)
    }

    /// At most 100 accounts, in the order asked.
    pub async fn accounts(&self, pubkeys: &[Pubkey]) -> Result<Vec<Option<RawAccount>>, RpcError> {
        self.client
            .get_multiple_accounts(pubkeys)
            .await
            .map(|accounts| {
                accounts
                    .into_iter()
                    .map(|account| account.map(RawAccount::from))
                    .collect()
            })
            .map_err(client_error)
    }

    /// The first `len` bytes of at most 100 accounts, in the order asked,
    /// and how long each account's data is. `None` for one that does not
    /// exist, and `Some(None)` for one whose length the node did not give.
    pub async fn account_heads(
        &self,
        pubkeys: &[Pubkey],
        len: usize,
    ) -> Result<Vec<Option<Option<(RawAccount, usize)>>>, RpcError> {
        let config = RpcAccountInfoConfig {
            encoding: Some(UiAccountEncoding::Base64),
            data_slice: Some(UiDataSliceConfig {
                offset: 0,
                length: len,
            }),
            commitment: Some(self.client.commitment()),
            min_context_slot: None,
        };
        let answer = self
            .client
            .get_multiple_ui_accounts_with_config(pubkeys, config)
            .await
            .map_err(client_error)?;
        Ok(answer
            .value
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
        let config = RpcAccountInfoConfig {
            encoding: Some(UiAccountEncoding::Base64),
            data_slice: Some(UiDataSliceConfig {
                offset: 0,
                length: 0,
            }),
            commitment: Some(self.client.commitment()),
            min_context_slot: (min_slot > 0).then_some(min_slot),
        };
        self.client
            .get_multiple_ui_accounts_with_config(pubkeys, config)
            .await
            .map(|answer| {
                let lamports = answer
                    .value
                    .into_iter()
                    .map(|account| account.map(|account| account.lamports))
                    .collect();
                (answer.context.slot, lamports)
            })
            .map_err(client_error)
    }

    /// The token accounts `owner` holds under `program`, from a node that
    /// has seen `min_slot` when it is above zero.
    pub async fn token_accounts(
        &self,
        owner: &Pubkey,
        program: Pubkey,
        min_slot: u64,
    ) -> Result<Vec<DiscoveredTokenAccount>, RpcError> {
        // The client's own call cannot ask for a slot.
        let keyed: Response<Vec<RpcKeyedAccount>> = self
            .client
            .send(
                RpcRequest::GetTokenAccountsByOwner,
                token_accounts_params(owner, &program, min_slot),
            )
            .await
            .map_err(client_error)?;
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
        let config = RpcProgramAccountsConfig {
            filters: Some(vec![
                RpcFilterType::DataSize(data_size),
                RpcFilterType::Memcmp(Memcmp::new_raw_bytes(offset, address.to_bytes().to_vec())),
            ]),
            account_config: RpcAccountInfoConfig {
                encoding: Some(UiAccountEncoding::Base64),
                ..RpcAccountInfoConfig::default()
            },
            with_context: Some(false),
            sort_results: Some(false),
        };
        let accounts = self
            .client
            .get_program_ui_accounts_with_config(program, config)
            .await
            .map_err(client_error)?;
        Ok(accounts
            .into_iter()
            .filter_map(|(pubkey, ui)| {
                ui.to_account()
                    .map(|account| (pubkey, RawAccount::from(account)))
            })
            .collect())
    }

    pub async fn send(&self, wire: &[u8]) -> Result<Signature, RpcError> {
        self.client
            .send_transaction(&typed(wire)?)
            .await
            .map_err(send_error)
    }

    /// One request by its parameters, answered with the node's `result` as
    /// it wrote it: what [`crate::v2`] asks with, where the client's own
    /// calls take or answer a signature.
    pub async fn raw(&self, request: Raw, params: Value) -> Result<Value, RpcError> {
        let (request, sends) = match request {
            Raw::Send => (RpcRequest::SendTransaction, true),
            Raw::Simulate => (RpcRequest::SimulateTransaction, false),
            Raw::Statuses => (RpcRequest::GetSignatureStatuses, false),
            Raw::Transaction => (RpcRequest::GetTransaction, false),
            Raw::SignaturesForAddress => (RpcRequest::GetSignaturesForAddress, false),
            Raw::Other(method) => (RpcRequest::Custom { method }, false),
        };
        self.client.send(request, params).await.map_err(if sends {
            send_error
        } else {
            client_error
        })
    }

    /// The commitment every request is made at, as a request writes it.
    pub fn commitment(&self) -> Value {
        json!(self.client.commitment().commitment)
    }

    /// The options [`Self::send`] sends a transaction with, as the client
    /// writes them.
    pub fn send_config(&self) -> Value {
        json!(RpcSendTransactionConfig {
            encoding: Some(UiTransactionEncoding::Base64),
            preflight_commitment: Some(self.client.commitment().commitment),
            ..RpcSendTransactionConfig::default()
        })
    }

    /// The options [`Self::simulate`] simulates `request` with.
    pub fn simulate_config(&self, request: &SimulationRequest) -> Value {
        json!(self.simulation_config(request))
    }

    fn simulation_config(&self, request: &SimulationRequest) -> RpcSimulateTransactionConfig {
        RpcSimulateTransactionConfig {
            sig_verify: false,
            replace_recent_blockhash: request.replace_recent_blockhash,
            commitment: Some(self.client.commitment()),
            encoding: Some(UiTransactionEncoding::Base64),
            accounts: Some(RpcSimulateTransactionAccountsConfig {
                encoding: Some(UiAccountEncoding::Base64),
                addresses: request.watched.iter().map(Pubkey::to_string).collect(),
            }),
            min_context_slot: None,
            inner_instructions: true,
        }
    }

    pub async fn signature_statuses(
        &self,
        signatures: &[Signature],
    ) -> Result<Vec<Option<SignatureStatus>>, RpcError> {
        let answered = self
            .client
            .get_signature_statuses(signatures)
            .await
            .map_err(client_error)?
            .value;
        Ok(statuses(answered))
    }

    pub async fn search_signature_statuses(
        &self,
        signatures: &[Signature],
    ) -> Result<(u64, Vec<Option<SignatureStatus>>), RpcError> {
        let answered = self
            .client
            .get_signature_statuses_with_history(signatures)
            .await
            .map_err(client_error)?;
        Ok((answered.context.slot, statuses(answered.value)))
    }

    pub async fn signatures_for_address(
        &self,
        naming: &TxNaming,
        address: &Pubkey,
        limit: usize,
    ) -> Result<Vec<TxId>, RpcError> {
        let config = solana_client::rpc_client::GetConfirmedSignaturesForAddress2Config {
            limit: Some(limit),
            ..Default::default()
        };
        self.client
            .get_signatures_for_address_with_config(address, config)
            .await
            .map_err(client_error)
            .map(|listed| {
                listed
                    .into_iter()
                    .filter_map(|entry| naming.read(&entry.signature))
                    .collect()
            })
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
        let config = solana_client::rpc_client::GetConfirmedSignaturesForAddress2Config {
            limit: Some(limit),
            before: before.copied(),
            ..Default::default()
        };
        Ok(self
            .client
            .get_signatures_for_address_with_config(address, config)
            .await
            .map_err(client_error)?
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

    /// The client's own call cannot tell a transaction the node does not have
    /// from an answer it cannot read, so this asks directly.
    pub async fn landed_transaction(
        &self,
        signature: &Signature,
    ) -> Result<Option<LandedTx>, RpcError> {
        let answer: Option<EncodedConfirmedTransactionWithStatusMeta> = self
            .client
            .send(RpcRequest::GetTransaction, landed_params(signature))
            .await
            .map_err(client_error)?;
        answer.map(landed_tx).transpose()
    }

    pub async fn simulate(&self, request: &SimulationRequest) -> Result<SimulationReply, RpcError> {
        let config = self.simulation_config(request);
        let result = self
            .client
            .simulate_transaction_with_config(&typed(&request.wire)?, config)
            .await
            .map_err(client_error)?
            .value;
        Ok(simulation_reply(SimulationParts {
            err: result.err.and_then(|err| serde_json::to_value(err).ok()),
            logs: result.logs,
            units_consumed: result.units_consumed,
            loaded_accounts_data_size: result.loaded_accounts_data_size,
            accounts: result.accounts,
            inner_instructions: result.inner_instructions,
            return_data: result
                .return_data
                .map(|data| (data.program_id, data.data.0)),
        }))
    }

    pub async fn epoch_info(&self) -> Result<EpochInfo, RpcError> {
        self.client
            .get_epoch_info()
            .await
            .map(|info| EpochInfo {
                epoch: info.epoch,
                slot_index: info.slot_index,
                slots_in_epoch: info.slots_in_epoch,
                slot: info.absolute_slot,
                block_height: info.block_height,
            })
            .map_err(client_error)
    }

    pub async fn rent_exemption(&self, data_len: usize) -> Result<u64, RpcError> {
        self.client
            .get_minimum_balance_for_rent_exemption(data_len)
            .await
            .map_err(client_error)
    }

    pub async fn stake_minimum_delegation(&self) -> Result<u64, RpcError> {
        self.client
            .get_stake_minimum_delegation()
            .await
            .map_err(client_error)
    }

    pub async fn inflation_rewards(
        &self,
        accounts: &[Pubkey],
        epoch: u64,
    ) -> Result<Vec<StakeReward>, RpcError> {
        let rows = self
            .client
            .get_inflation_reward(accounts, Some(epoch))
            .await
            .map_err(client_error)?;
        Ok(accounts
            .iter()
            .zip(rows)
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

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use solana_message::{Message as LegacyMessage, MessageHeader, VersionedMessage};
    // The workspace's transaction, which writes the wires these tests hand
    // to `typed`: it reads them into the one Agave's client takes.
    use solana_signature::Signature;
    use solana_transaction::versioned::VersionedTransaction;
    use std::io::{Read, Write};
    use std::net::{TcpListener, TcpStream};
    use wallet_core::{KeypairSigner, WalletSigner, SYSTEM_PROGRAM_ID};

    /// A node on a local port that deals with every request by `serve`.
    pub(crate) fn local_node(serve: impl Fn(TcpStream) + Send + 'static) -> String {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let url = format!("http://{}", listener.local_addr().unwrap());
        std::thread::spawn(move || {
            for stream in listener.incoming().flatten() {
                serve(stream);
            }
        });
        url
    }

    /// Reads the whole of one HTTP request.
    fn read_request(stream: &mut TcpStream) {
        let mut seen = Vec::new();
        let mut chunk = [0; 4096];
        loop {
            let read = stream.read(&mut chunk).unwrap_or(0);
            if read == 0 {
                return;
            }
            seen.extend_from_slice(&chunk[..read]);
            let text = String::from_utf8_lossy(&seen).to_ascii_lowercase();
            let Some(head) = text.find("\r\n\r\n") else {
                continue;
            };
            let length = text
                .lines()
                .find_map(|line| line.strip_prefix("content-length:"))
                .and_then(|length| length.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if seen.len() >= head + 4 + length {
                return;
            }
        }
    }

    /// A node that answers every request with `status` and `body`.
    pub(crate) fn answering(status: &'static str, body: &'static str) -> String {
        local_node(move |mut stream| {
            read_request(&mut stream);
            let reply = format!(
                "HTTP/1.1 {status}\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{body}",
                body.len()
            );
            let _ = stream.write_all(reply.as_bytes());
        })
    }

    fn any_wire() -> Vec<u8> {
        let payer = KeypairSigner::new_random().pubkey();
        wincode::serialize(&VersionedTransaction {
            signatures: vec![Signature::default()].into(),
            message: VersionedMessage::Legacy(LegacyMessage::new(&[], Some(&payer))),
        })
        .unwrap()
    }

    async fn send_to(url: &str, timeout: Duration) -> RpcError {
        Backend::new(url, timeout)
            .send(&any_wire())
            .await
            .unwrap_err()
    }

    pub(crate) const LONG: Duration = Duration::from_secs(20);

    #[tokio::test]
    async fn no_read_that_fails_names_the_node() {
        let url = answering("403 Forbidden", "{}");
        let node = Backend::new(&format!("{url}/v2/SMOKE-KEY"), LONG);
        let key = KeypairSigner::new_random().pubkey();
        let naming = TxNaming::of_node(&url);
        let errors = [
            node.signatures_for_address(&naming, &key, 1)
                .await
                .unwrap_err(),
            node.address_history(&naming, &key, 1, None)
                .await
                .unwrap_err(),
            node.balance(&key).await.unwrap_err(),
        ];
        for err in errors {
            assert!(!err.to_string().contains("SMOKE-KEY"), "{err}");
        }
    }

    /// Reads one HTTP request, and gives its body.
    pub(crate) fn read_body(stream: &mut TcpStream) -> String {
        let mut seen = Vec::new();
        let mut chunk = [0; 4096];
        loop {
            let read = stream.read(&mut chunk).unwrap_or(0);
            if read == 0 {
                return String::new();
            }
            seen.extend_from_slice(&chunk[..read]);
            let text = String::from_utf8_lossy(&seen).to_string();
            let Some(head) = text.find("\r\n\r\n") else {
                continue;
            };
            let length = text
                .to_ascii_lowercase()
                .lines()
                .find_map(|line| line.strip_prefix("content-length:").map(str::to_owned))
                .and_then(|length| length.trim().parse::<usize>().ok())
                .unwrap_or(0);
            if seen.len() >= head + 4 + length {
                return String::from_utf8_lossy(&seen[head + 4..head + 4 + length]).to_string();
            }
        }
    }

    /// The Vector accounts' heads are read with a `dataSlice` of what is
    /// asked, and the node's `space` gives each one's whole length. An
    /// account the node gives no length for is read again whole and cut:
    /// its length is then its data's. One that does not exist is `None`.
    #[tokio::test]
    async fn account_heads_are_read_by_a_data_slice_with_the_whole_length_beside() {
        use base64::Engine;
        let asked = std::sync::Arc::new(std::sync::Mutex::new(Vec::<serde_json::Value>::new()));
        let seen = asked.clone();
        let account = |data: &[u8], space: Option<usize>| {
            let mut value = serde_json::json!({
                "data": [base64::engine::general_purpose::STANDARD.encode(data), "base64"],
                "executable": false,
                "lamports": 1_000u64,
                "owner": SYSTEM_PROGRAM_ID.to_string(),
                "rentEpoch": 0u64,
            });
            if let Some(space) = space {
                value["space"] = space.into();
            }
            value
        };
        let head = vec![7u8; 3_040];
        let whole = vec![9u8; 4_000];
        let url = local_node(move |mut stream| {
            let body: serde_json::Value =
                serde_json::from_str(&read_body(&mut stream)).unwrap_or_default();
            let sliced = body["params"][1]["dataSlice"].is_object();
            seen.lock().unwrap().push(body.clone());
            let value = if sliced {
                serde_json::json!([
                    account(&head, Some(122_752)),
                    null,
                    account(&head[..100], None)
                ])
            } else {
                serde_json::json!([account(&whole, None)])
            };
            let reply = serde_json::json!({
                "jsonrpc": "2.0",
                "id": body["id"],
                "result": { "context": { "slot": 1 }, "value": value },
            })
            .to_string();
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                    reply.len()
                )
                .as_bytes(),
            );
        });
        let rpc = crate::Rpc::connect(&url);
        let keys = [
            KeypairSigner::new_random().pubkey(),
            KeypairSigner::new_random().pubkey(),
            KeypairSigner::new_random().pubkey(),
        ];
        let read = wallet_core::SolanaRpc::get_account_heads(&rpc, &keys, 3_040)
            .await
            .unwrap();
        let (first, len) = read[0].clone().expect("a head");
        assert_eq!((first.data.len(), len), (3_040, 122_752));
        assert_eq!(first.owner, SYSTEM_PROGRAM_ID);
        assert!(read[1].is_none());
        // No `space`: read whole, then cut to what was asked.
        let (third, len) = read[2].clone().expect("read whole");
        assert_eq!((third.data.len(), len), (3_040, 4_000));

        let asked = asked.lock().unwrap();
        assert_eq!(asked.len(), 2, "{asked:?}");
        assert_eq!(asked[0]["method"], "getMultipleAccounts");
        assert_eq!(
            asked[0]["params"][1]["dataSlice"],
            serde_json::json!({ "offset": 0, "length": 3_040 })
        );
        assert_eq!(
            asked[1]["params"][0],
            serde_json::json!([keys[2].to_string()])
        );
        assert!(!asked[1]["params"][1]["dataSlice"].is_object());
    }

    #[tokio::test]
    async fn a_node_that_is_asked_too_often_says_so_and_a_send_it_refused_did_not_go_out() {
        let url = answering("429 Too Many Requests", "{}");
        let err = Backend::new(&url, LONG).genesis_hash().await.unwrap_err();
        assert_eq!(err, RpcError::RateLimited);
        let err = send_to(&url, LONG).await;
        assert_eq!(err, RpcError::RateLimited);
        assert!(!err.may_have_gone_out());
        assert!(!err.is_down());
        assert!(err.stops_a_read());
    }

    #[tokio::test]
    async fn a_search_answers_with_its_slot_and_a_node_without_history_refuses() {
        let found = answering(
            "200 OK",
            r#"{"jsonrpc":"2.0","id":0,"result":{"context":{"slot":120},"value":[{"slot":72,"confirmations":null,"err":null,"status":{"Ok":null},"confirmationStatus":"finalized"},null]}}"#,
        );
        let asked = [Signature::from([1; 64]), Signature::from([2; 64])];
        let (slot, statuses) = Backend::new(&found, LONG)
            .search_signature_statuses(&asked)
            .await
            .unwrap();
        assert_eq!(slot, 120);
        assert_eq!(statuses[0].as_ref().unwrap().slot, 72);
        assert!(statuses[1].is_none());

        let refuses = answering(
            "200 OK",
            r#"{"jsonrpc":"2.0","id":0,"error":{"code":-32011,"message":"Transaction history is not available from this node"}}"#,
        );
        assert!(Backend::new(&refuses, LONG)
            .search_signature_statuses(&asked)
            .await
            .is_err());
    }

    #[tokio::test]
    async fn a_refused_connection_sent_nothing() {
        let closed = {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            listener.local_addr().unwrap()
        };
        let err = send_to(&format!("http://{closed}"), LONG).await;
        assert!(matches!(err, RpcError::Unreachable(_)), "{err:?}");
        assert!(!err.may_have_gone_out());
    }

    #[tokio::test]
    async fn a_node_that_says_no_has_not_taken_it() {
        let url = answering(
            "200 OK",
            r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32002,"message":"Transaction simulation failed"}}"#,
        );
        let err = send_to(&url, LONG).await;
        assert!(matches!(err, RpcError::Message(_)), "{err:?}");
        assert!(!err.may_have_gone_out());

        let err = send_to(&answering("400 Bad Request", ""), LONG).await;
        assert!(matches!(err, RpcError::Message(_)), "{err:?}");
        assert!(!err.may_have_gone_out());
    }

    #[tokio::test]
    async fn a_send_that_got_no_answer_may_have_gone_out() {
        let dropped = local_node(|mut stream| {
            read_request(&mut stream);
            drop(stream);
        });
        let unreadable = answering("200 OK", "<html>not json</html>");
        for (what, url) in [
            ("dropped", dropped),
            ("a proxy's error", answering("502 Bad Gateway", "")),
            ("unreadable", unreadable),
        ] {
            let err = send_to(&url, LONG).await;
            assert!(matches!(err, RpcError::NoAnswer(_)), "{what}: {err:?}");
            assert!(err.may_have_gone_out(), "{what}");
        }
    }

    #[tokio::test]
    async fn an_error_never_holds_the_address_of_the_node() {
        const SECRET: &str = "my-api-key";
        let closed = {
            let listener = TcpListener::bind("127.0.0.1:0").unwrap();
            format!("http://{}", listener.local_addr().unwrap())
        };
        let dropped = local_node(|mut stream| {
            read_request(&mut stream);
            drop(stream);
        });
        for url in [
            closed,
            dropped,
            answering("502 Bad Gateway", ""),
            answering("400 Bad Request", ""),
            answering("200 OK", "<html>not json</html>"),
        ] {
            let host = url.trim_start_matches("http://").to_owned();
            let err = send_to(&format!("{url}/{SECRET}?api-key={SECRET}"), LONG).await;
            let text = err.to_string();
            assert!(!text.contains(SECRET), "{text}");
            assert!(!text.contains(&host), "{text}");
        }
    }

    #[tokio::test]
    async fn a_send_that_timed_out_may_have_gone_out() {
        let url = local_node(|mut stream| {
            read_request(&mut stream);
            // Answers nothing, and keeps the connection open.
            std::thread::spawn(move || {
                std::thread::sleep(Duration::from_secs(5));
                drop(stream);
            });
        });
        let err = send_to(&url, Duration::from_millis(300)).await;
        assert!(matches!(err, RpcError::Timeout), "{err:?}");
        assert!(err.may_have_gone_out());
    }

    fn transfer_data() -> Vec<u8> {
        let mut data = 2u32.to_le_bytes().to_vec();
        data.extend_from_slice(&1u64.to_le_bytes());
        data
    }

    #[test]
    fn typed_reads_legacy_and_v0_wires() {
        let payer = KeypairSigner::new_random().pubkey();
        let to = Pubkey::new_from_array([2; 32]);
        let header = MessageHeader {
            num_required_signatures: 1,
            num_readonly_signed_accounts: 0,
            num_readonly_unsigned_accounts: 1,
        };
        let legacy = LegacyMessage {
            header,
            account_keys: vec![payer, SYSTEM_PROGRAM_ID, to],
            recent_blockhash: Hash::new_from_array([1; 32]),
            instructions: vec![solana_message::compiled_instruction::CompiledInstruction {
                program_id_index: 1,
                accounts: vec![0, 2],
                data: transfer_data(),
            }],
        };
        let legacy_wire = wincode::serialize(&VersionedTransaction {
            signatures: vec![Signature::default()].into(),
            message: VersionedMessage::Legacy(legacy),
        })
        .unwrap();
        assert!(typed(&legacy_wire).is_ok());

        let v0 = solana_message::v0::Message {
            header,
            account_keys: vec![payer, SYSTEM_PROGRAM_ID, to],
            recent_blockhash: Hash::new_from_array([1; 32]),
            instructions: vec![solana_message::compiled_instruction::CompiledInstruction {
                program_id_index: 1,
                accounts: vec![0, 2],
                data: transfer_data(),
            }],
            address_table_lookups: vec![],
        };
        let v0_wire = wincode::serialize(&VersionedTransaction {
            signatures: vec![Signature::default()].into(),
            message: VersionedMessage::V0(v0),
        })
        .unwrap();
        assert!(typed(&v0_wire).is_ok());
    }
}
