//! What a node is asked about a v2 transaction (SIMD-0759), on both
//! backends.
//!
//! The clients' own calls read a transaction into a type that refuses the
//! version byte `0x82`, take a signature where a transaction is named, and
//! check that a send is answered with the first signature. None of that
//! holds for v2, so here each request is written by its parameters and its
//! answer read as the JSON the node wrote. A transaction's name in a request
//! comes from [`crate::naming`], which holds every guess about it.
//!
//! Nothing here is reached by a legacy, v0 or v1 transaction.

use std::sync::atomic::{AtomicU64, Ordering};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use solana_hash::Hash;
use solana_pubkey::Pubkey;
use solana_transaction_status_client_types::{
    EncodedConfirmedTransactionWithStatusMeta, TransactionConfirmationStatus, UiTransactionError,
};
use tracing::{info, warn};
use wallet_core::simulate::{SimulationReply, SimulationRequest};
use wallet_core::{AddressSignature, LandedTx, RpcError, SignatureStatus, TxId};

use crate::backend::Backend;
use crate::convert::{
    address_signature, landed_tx, signature_status, simulation_reply, SimulationParts,
};
use crate::naming::TxNaming;

/// The requests made by their parameters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Raw {
    Send,
    Simulate,
    Statuses,
    Transaction,
    SignaturesForAddress,
    /// Any other, by its method.
    Other(&'static str),
}

impl Raw {
    pub fn method(self) -> &'static str {
        match self {
            Self::Send => "sendTransaction",
            Self::Simulate => "simulateTransaction",
            Self::Statuses => "getSignatureStatuses",
            Self::Transaction => "getTransaction",
            Self::SignaturesForAddress => "getSignaturesForAddress",
            Self::Other(method) => method,
        }
    }
}

/// The highest transaction version `getTransaction` is told the app reads,
/// when it asks about a v2 transaction. Any other is asked with 1, as
/// before, so a node that knows nothing of v2 is asked nothing new.
pub const MAX_VERSION: u8 = 2;

/// Whether `wire` is a v2 transaction, by its version byte.
pub fn is_v2(wire: &[u8]) -> bool {
    wire.first() == Some(&wallet_core::V2_PREFIX)
}

/// An error the node answered with, as opposed to no answer: a name or a
/// transaction it cannot read is one of these.
fn refused(err: &RpcError) -> bool {
    matches!(err, RpcError::Message(_))
}

/// Sends `wire` as its bytes in base64, with the options any other
/// transaction is sent with. The id it is followed by is the hash of its
/// message, computed here. Whatever the node answered is kept in `naming`,
/// and asked with first.
pub async fn send(backend: &Backend, naming: &TxNaming, wire: &[u8]) -> Result<TxId, RpcError> {
    let params = json!([STANDARD.encode(wire), backend.send_config()]);
    let answer = backend
        .raw(Raw::Send, params)
        .await
        .map_err(|err| unread(err, wire.len()))?;
    // Only text can be a name. Anything else is logged and not kept.
    let name = answer.as_str().unwrap_or_default();
    let reply = answer.to_string();
    let id = naming
        .sent(wire, name)
        .ok_or_else(|| RpcError::Message("The transaction sent is not a v2 transaction.".into()))?;
    info!(
        target: "airlock::tx",
        id = %id,
        node = %reply,
        form = ?naming.accepted(),
        "v2 transaction sent"
    );
    Ok(TxId::MessageHash(id))
}

/// A node that could not read what it was sent (JSON-RPC's invalid
/// params, -32602, which is how a node answers bytes it cannot decode) is
/// one that does not take v2 transactions, unless what it says is that
/// the `len` bytes are too many ([`too_large`]). Its own words follow,
/// since only they say what it made of the bytes.
fn unread(err: RpcError, len: usize) -> RpcError {
    match err {
        RpcError::Message(text) if too_large(&text) => RpcError::Message(format!(
            "This node does not take a transaction as large as this one, {}. A v2 transaction (SIMD-0759) may hold {}, and a node may take less. It answered: {}",
            bytes(len),
            bytes(wallet_core::MAX_V2_TRANSACTION_SIZE),
            text.trim_end_matches([' ', ';'])
        )),
        RpcError::Message(text) if text.contains("-32602") => RpcError::Message(format!(
            "This node does not take v2 transactions (SIMD-0759). It answered: {}",
            text.trim_end_matches([' ', ';'])
        )),
        other => other,
    }
}

/// The node refused what it was sent for its size, in Agave's words:
/// "decoded data too large: 5283 bytes (max: 4096 bytes)", or the same of
/// its base64. Such a node may well take v2 transactions: smaller ones.
fn too_large(text: &str) -> bool {
    text.contains("-32602") && text.contains("too large")
}

/// "5,283 bytes".
fn bytes(len: usize) -> String {
    format!("{} bytes", wallet_core::group_thousands(&len.to_string()))
}

/// Simulates `request`, a v2 transaction, from its bytes in base64. A node
/// that cannot read it is said to be one that cannot simulate v2.
pub async fn simulate(
    backend: &Backend,
    request: &SimulationRequest,
) -> Result<SimulationReply, RpcError> {
    let params = json!([
        STANDARD.encode(&request.wire),
        backend.simulate_config(request)
    ]);
    let answer = match backend.raw(Raw::Simulate, params).await {
        Ok(answer) => answer,
        Err(err) if refused(&err) => {
            warn!(target: "airlock::tx", %err, "the node refused to simulate a v2 transaction");
            return Err(match &err {
                RpcError::Message(text) if too_large(text) => RpcError::Message(format!(
                    "This node does not simulate a transaction as large as this one, {}.",
                    bytes(request.wire.len())
                )),
                _ => cannot_simulate(),
            });
        }
        Err(err) => return Err(err),
    };
    read_simulation(&answer["value"]).ok_or_else(cannot_simulate)
}

fn cannot_simulate() -> RpcError {
    RpcError::Message("This node cannot simulate v2 transactions (SIMD-0759).".into())
}

fn read_simulation(value: &Value) -> Option<SimulationReply> {
    if !value.is_object() {
        return None;
    }
    let field = |name: &str| value.get(name).filter(|field| !field.is_null()).cloned();
    fn read<T: serde::de::DeserializeOwned>(field: Option<Value>) -> Option<T> {
        field.and_then(|field| serde_json::from_value(field).ok())
    }
    let return_data = field("returnData").and_then(|data| {
        Some((
            data.get("programId")?.as_str()?.to_owned(),
            data.get("data")?.get(0)?.as_str()?.to_owned(),
        ))
    });
    Some(simulation_reply(SimulationParts {
        err: field("err"),
        logs: read(field("logs")),
        units_consumed: read(field("unitsConsumed")),
        loaded_accounts_data_size: read(field("loadedAccountsDataSize")),
        accounts: read(field("accounts")),
        inner_instructions: read(field("innerInstructions")),
        return_data,
    }))
}

/// A runtime error as the node wrote it, in the words a signature's status
/// has, or as its JSON when it is one this build does not know.
fn error_text(err: &Value) -> Option<String> {
    if err.is_null() {
        return None;
    }
    Some(
        serde_json::from_value::<UiTransactionError>(err.clone())
            .map_or_else(|_| err.to_string(), |err| err.to_string()),
    )
}

fn read_status(status: &Value) -> Option<SignatureStatus> {
    let slot = status.get("slot")?.as_u64()?;
    let confirmation = status.get("confirmationStatus").and_then(|level| {
        serde_json::from_value::<TransactionConfirmationStatus>(level.clone()).ok()
    });
    Some(signature_status(
        slot,
        status.get("confirmations").and_then(Value::as_u64),
        status.get("err").and_then(error_text),
        confirmation.as_ref(),
    ))
}

/// Asks the node about `id` by each name `naming` gives, in turn, until
/// one finds it. A name the node refuses, or does not know, goes on to the
/// next. The one that finds it is the form the node takes from then on.
///
/// `None` when no name found it: the node has not seen it, or names it in
/// a way none of them is. An error when the node refused every name.
async fn ask<T>(
    backend: &Backend,
    naming: &TxNaming,
    id: &Hash,
    request: Raw,
    params: impl Fn(&str) -> Value,
    read: impl Fn(&Value) -> Result<Option<T>, RpcError>,
) -> Result<Option<T>, RpcError> {
    let mut refusal = None;
    let mut answered = false;
    for (form, name) in naming.lookups(id) {
        match backend.raw(request, params(&name)).await {
            Ok(answer) => {
                answered = true;
                if let Some(found) = read(&answer)? {
                    if naming.accepted() != Some(form) {
                        info!(
                            target: "airlock::tx",
                            id = %id,
                            name = %name,
                            form = form.label(),
                            method = request.method(),
                            "the node knows a v2 transaction by this name"
                        );
                    }
                    naming.found(form);
                    return Ok(Some(found));
                }
            }
            Err(err) if refused(&err) => {
                refusal.get_or_insert(err);
            }
            Err(err) => return Err(err),
        }
    }
    match refusal {
        Some(err) if !answered => Err(err),
        _ => Ok(None),
    }
}

/// The status of the v2 transaction `id`. `None` when the node has not
/// seen it.
pub async fn status(
    backend: &Backend,
    naming: &TxNaming,
    id: &Hash,
) -> Result<Option<SignatureStatus>, RpcError> {
    ask(
        backend,
        naming,
        id,
        Raw::Statuses,
        |name| json!([[name]]),
        |answer| Ok(answer["value"].get(0).and_then(read_status)),
    )
    .await
}

/// The status of the v2 transaction `id` in all the node has kept, and the
/// slot it answered at. That is slot 0 for one not found on a node not known
/// to take any name for it: it may have it under another, so its answer does
/// not show that the transaction did not land.
pub async fn search(
    backend: &Backend,
    naming: &TxNaming,
    id: &Hash,
) -> Result<(u64, Option<SignatureStatus>), RpcError> {
    let slot = AtomicU64::new(u64::MAX);
    let found = ask(
        backend,
        naming,
        id,
        Raw::Statuses,
        |name| json!([[name], { "searchTransactionHistory": true }]),
        |answer| {
            let at = answer["context"]["slot"].as_u64().unwrap_or_default();
            slot.fetch_min(at, Ordering::Relaxed);
            Ok(answer["value"].get(0).and_then(read_status))
        },
    )
    .await?;
    let slot = match found.is_none() && naming.accepted().is_none() {
        true => 0,
        false => slot.into_inner(),
    };
    Ok((slot, found))
}

/// The v2 transaction `id` as it landed. `None` when the node does not
/// have it.
pub async fn landed(
    backend: &Backend,
    naming: &TxNaming,
    id: &Hash,
) -> Result<Option<LandedTx>, RpcError> {
    let commitment = backend.commitment();
    ask(
        backend,
        naming,
        id,
        Raw::Transaction,
        |name| {
            json!([
                name,
                {
                    "encoding": "base64",
                    "commitment": commitment,
                    "maxSupportedTransactionVersion": MAX_VERSION,
                }
            ])
        },
        |answer| {
            if answer.is_null() {
                return Ok(None);
            }
            read_landed(answer).map(Some)
        },
    )
    .await
}

/// A `getTransaction` answer in base64. Its bytes are taken as they are:
/// nothing here reads them as a transaction, which `wallet-core` does. A
/// `version` this build's types do not know is left out before the rest is
/// read, and an answer whose metadata they cannot read keeps its bytes, slot
/// and time.
fn read_landed(answer: &Value) -> Result<LandedTx, RpcError> {
    let unreadable = || RpcError::Message("The node returned a transaction it cannot read.".into());
    let mut typed = answer.clone();
    if let Some(fields) = typed.as_object_mut() {
        fields.remove("version");
    }
    if let Ok(typed) = serde_json::from_value::<EncodedConfirmedTransactionWithStatusMeta>(typed) {
        return landed_tx(typed);
    }
    let wire = answer["transaction"]
        .get(0)
        .and_then(Value::as_str)
        .and_then(|blob| STANDARD.decode(blob).ok())
        .ok_or_else(unreadable)?;
    let meta = &answer["meta"];
    let amounts = |name: &str| -> Vec<u64> {
        meta[name]
            .as_array()
            .map(|list| list.iter().filter_map(Value::as_u64).collect())
            .unwrap_or_default()
    };
    Ok(LandedTx {
        slot: answer["slot"].as_u64().ok_or_else(unreadable)?,
        block_time: answer["blockTime"].as_i64(),
        wire,
        err: meta.get("err").and_then(error_text),
        fee: meta["fee"].as_u64().unwrap_or(0),
        loaded_writable: Vec::new(),
        loaded_readonly: Vec::new(),
        pre_balances: amounts("preBalances"),
        post_balances: amounts("postBalances"),
        token_balances: Vec::new(),
        logs: meta["logMessages"]
            .as_array()
            .map(|logs| {
                logs.iter()
                    .filter_map(|log| log.as_str().map(str::to_owned))
                    .collect()
            })
            .unwrap_or_default(),
    })
}

/// The transactions that named `address` before the v2 transaction
/// `before`, which is named as the node is likeliest to know it.
pub async fn history_before(
    backend: &Backend,
    naming: &TxNaming,
    address: &Pubkey,
    limit: usize,
    before: &Hash,
) -> Result<Vec<AddressSignature>, RpcError> {
    let mut refusal = None;
    for (form, name) in naming.lookups(before) {
        // The options the clients list with, `before` aside.
        let params = json!([
            address.to_string(),
            { "before": name, "limit": limit, "minContextSlot": null, "until": null }
        ]);
        match backend.raw(Raw::SignaturesForAddress, params).await {
            Ok(answer) => {
                let listed = read_listing(naming, &answer);
                // A node lists nothing before a name it does not know, so
                // an empty answer shows nothing of the form.
                if !listed.is_empty() {
                    naming.found(form);
                }
                return Ok(listed);
            }
            Err(err) if refused(&err) => {
                refusal.get_or_insert(err);
            }
            Err(err) => return Err(err),
        }
    }
    match refusal {
        Some(err) => Err(err),
        None => Ok(Vec::new()),
    }
}

fn read_listing(naming: &TxNaming, answer: &Value) -> Vec<AddressSignature> {
    answer
        .as_array()
        .map(|entries| {
            entries
                .iter()
                .filter_map(|entry| {
                    address_signature(
                        naming,
                        entry.get("signature")?.as_str()?,
                        entry.get("slot")?.as_u64()?,
                        entry.get("blockTime").and_then(Value::as_i64),
                        entry.get("err").and_then(error_text),
                    )
                })
                .collect()
        })
        .unwrap_or_default()
}
