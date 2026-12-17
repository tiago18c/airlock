//! What goes to a node and what is read back, for the transactions named by
//! a signature and for v2 transactions, against a node on a local port that
//! keeps every request it was sent.

use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};

use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use solana_hash::Hash;
use solana_message::v1::{self, TransactionConfig};
use solana_message::VersionedMessage;
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use solana_transaction::versioned::VersionedTransaction;
use wallet_core::simulate::SimulationRequest;
use wallet_core::{parse_wire, ConfirmationLevel, RpcError, SolanaRpc, TxFormat, TxId};
use wallet_core::{MlDsa44Signer, WalletSigner as _};

use crate::naming::{Named, TxNameForm, CANDIDATES};
use crate::Rpc;

/// A v2 transfer of one lamport, paid and signed by an ML-DSA-44 key, on
/// `blockhash`.
pub(crate) fn v2_wire(blockhash: [u8; 32]) -> Vec<u8> {
    let key = MlDsa44Signer::from_seed(&[1; 32]).unwrap();
    let payer = key.pubkey();
    let to = Pubkey::new_from_array([2; 32]);
    let transfer = solana_system_interface::instruction::transfer(&payer, &to, 1);
    let message = v1::Message::try_compile_with_config(
        &payer,
        &[transfer],
        Hash::new_from_array(blockhash),
        TransactionConfig::empty(),
    )
    .unwrap();
    let transaction =
        VersionedTransaction::try_new_typed(VersionedMessage::V2(message), &[&key]).unwrap();
    wincode::serialize(&transaction).unwrap()
}

/// A legacy transfer, signed with `signature`.
fn legacy_wire(signature: Signature) -> Vec<u8> {
    use solana_message::Message;
    let payer = Pubkey::new_from_array([5; 32]);
    let to = Pubkey::new_from_array([2; 32]);
    let transfer = solana_system_interface::instruction::transfer(&payer, &to, 1);
    let mut message = Message::new(&[transfer], Some(&payer));
    message.recent_blockhash = Hash::new_from_array([9; 32]);
    wincode::serialize(&solana_transaction::versioned::VersionedTransaction {
        signatures: vec![signature].into(),
        message: VersionedMessage::Legacy(message),
    })
    .unwrap()
}

fn read_body(stream: &mut TcpStream) -> String {
    let mut seen = Vec::new();
    let mut chunk = [0; 8192];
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

/// What the node answers a request with.
enum Answer {
    Result(Value),
    /// A JSON-RPC error, by its message.
    Refused(&'static str),
}

type Asked = Arc<Mutex<Vec<Value>>>;

/// A node that answers each request by `answer`, and keeps what it was
/// asked: each request's method and parameters.
fn node(answer: impl Fn(&str, &Value) -> Answer + Send + 'static) -> (Rpc, Asked) {
    let asked: Asked = Arc::default();
    let seen = asked.clone();
    let listener = TcpListener::bind("127.0.0.1:0").unwrap();
    let url = format!("http://{}", listener.local_addr().unwrap());
    std::thread::spawn(move || {
        for mut stream in listener.incoming().flatten() {
            let body: Value = serde_json::from_str(&read_body(&mut stream)).unwrap_or_default();
            let method = body["method"].as_str().unwrap_or_default().to_owned();
            seen.lock()
                .unwrap()
                .push(json!({ "method": method, "params": body["params"] }));
            let mut reply = json!({ "jsonrpc": "2.0", "id": body["id"] });
            match answer(&method, &body["params"]) {
                Answer::Result(result) => reply["result"] = result,
                Answer::Refused(message) => {
                    reply["error"] = json!({ "code": -32602, "message": message });
                }
            }
            let reply = reply.to_string();
            let _ = stream.write_all(
                format!(
                    "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                    reply.len()
                )
                .as_bytes(),
            );
        }
    });
    (Rpc::connect(&url), asked)
}

fn asked(asked: &Asked) -> Vec<Value> {
    std::mem::take(&mut *asked.lock().unwrap())
}

fn confirmed(slot: u64) -> Value {
    json!({
        "context": { "slot": slot },
        "value": [{
            "slot": slot,
            "confirmations": 3,
            "err": null,
            "status": { "Ok": null },
            "confirmationStatus": "confirmed",
        }],
    })
}

fn unknown() -> Value {
    json!({ "context": { "slot": 1 }, "value": [null] })
}

/// A node as one is today, for a name it is asked about: 64 bytes in base58
/// are a signature it has not seen, and anything else is refused.
fn as_a_signature(name: &str) -> Answer {
    match name.parse::<Signature>() {
        Ok(_) => Answer::Result(unknown()),
        Err(_) => Answer::Refused("Invalid param: Invalid"),
    }
}

const LEGACY_BASE64: &str = "AQcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcHBwcBAAEDBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUFBQUCAgICAgICAgICAgICAgICAgICAgICAgICAgICAgICAgAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAAACQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkJCQkBAgIAAQwCAAAAAQAAAAAAAAA=";
const SIGNATURE_BASE58: &str =
    "99eUso3aSbE9tqGSTXzo3TLfKb9RkMTURrHKQ1K7Zh3BbeqPevr5E1iCbpTjqHuTFLtfxTTD5ekfVuZFzQyEQf8";
const ADDRESS: &str = "LbUiWL3xVV8hTFYBVdbTNrpDo41NKS6o3LHHuDzjfcY";

fn address() -> Pubkey {
    Pubkey::new_from_array([5; 32])
}

fn simulated() -> Value {
    json!({
        "context": { "slot": 1 },
        "value": { "err": null, "logs": ["ran"], "accounts": [null], "unitsConsumed": 150 },
    })
}

/// The requests a transaction named by a signature makes are the ones the
/// app made before it knew of v2, to the byte: what a node of today is
/// asked has not changed.
#[tokio::test]
async fn a_transaction_named_by_a_signature_is_asked_about_as_before() {
    let signature = Signature::from([7u8; 64]);
    assert_eq!(signature.to_string(), SIGNATURE_BASE58);
    let (rpc, seen) = node(move |method, _| match method {
        "sendTransaction" => Answer::Result(json!(SIGNATURE_BASE58)),
        "getSignatureStatuses" => Answer::Result(confirmed(5)),
        "getTransaction" => Answer::Result(Value::Null),
        "getSignaturesForAddress" => Answer::Result(json!([])),
        _ => Answer::Result(simulated()),
    });
    let wire = legacy_wire(signature);
    assert_eq!(STANDARD.encode(&wire), LEGACY_BASE64);
    let id = TxId::Signature(signature);

    assert_eq!(rpc.send_transaction(&wire).await, Ok(id));
    let statuses = rpc.get_signature_statuses(&[id]).await.unwrap();
    assert_eq!(
        statuses[0].as_ref().unwrap().confirmation,
        Some(ConfirmationLevel::Confirmed)
    );
    assert_eq!(rpc.get_landed_transaction(&id).await, Ok(None));
    rpc.get_address_history(&address(), 25, None).await.unwrap();
    rpc.get_address_history(&address(), 25, Some(&id))
        .await
        .unwrap();
    rpc.get_signatures_for_address(&address(), 1).await.unwrap();
    let request = SimulationRequest {
        wire,
        replace_recent_blockhash: true,
        watched: vec![address()],
    };
    assert_eq!(
        rpc.simulate(&request).await.unwrap().units_consumed,
        Some(150)
    );

    let bodies: Vec<String> = asked(&seen).iter().map(Value::to_string).collect();
    let expected = [
        format!(
            r#"{{"method":"sendTransaction","params":["{LEGACY_BASE64}",{{"encoding":"base64","maxRetries":null,"minContextSlot":null,"preflightCommitment":"confirmed","skipPreflight":false}}]}}"#
        ),
        format!(r#"{{"method":"getSignatureStatuses","params":[["{SIGNATURE_BASE58}"]]}}"#),
        format!(
            r#"{{"method":"getTransaction","params":["{SIGNATURE_BASE58}",{{"commitment":"confirmed","encoding":"base64","maxSupportedTransactionVersion":1}}]}}"#
        ),
        format!(
            r#"{{"method":"getSignaturesForAddress","params":["{ADDRESS}",{{"before":null,"limit":25,"minContextSlot":null,"until":null}}]}}"#
        ),
        format!(
            r#"{{"method":"getSignaturesForAddress","params":["{ADDRESS}",{{"before":"{SIGNATURE_BASE58}","limit":25,"minContextSlot":null,"until":null}}]}}"#
        ),
        format!(
            r#"{{"method":"getSignaturesForAddress","params":["{ADDRESS}",{{"before":null,"limit":1,"minContextSlot":null,"until":null}}]}}"#
        ),
        format!(
            r#"{{"method":"simulateTransaction","params":["{LEGACY_BASE64}",{{"accounts":{{"addresses":["{ADDRESS}"],"encoding":"base64"}},"commitment":"confirmed","encoding":"base64","innerInstructions":true,"minContextSlot":null,"replaceRecentBlockhash":true,"sigVerify":false}}]}}"#
        ),
    ];
    assert_eq!(bodies, expected);
    // Nothing of a signature shows how a node names v2 transactions.
    assert_eq!(rpc.naming().accepted(), None);
}

/// A v2 transaction goes out as its own bytes in base64, with the options
/// any other is sent with, and whatever the node answers is not held
/// against its first signature. It is followed by the hash of its message.
#[tokio::test]
async fn a_v2_transaction_is_sent_as_its_bytes_and_followed_by_its_message_hash() {
    let wire = v2_wire([9; 32]);
    assert_eq!(parse_wire(&wire).unwrap().format, TxFormat::V2);
    let named = Named::of_wire(&wire).unwrap();
    let hex = solana_transaction::txid::to_hex(&named.hash);
    let reply = hex.clone();
    let (rpc, seen) = node(move |_, _| Answer::Result(json!(reply)));

    let id = rpc.send_transaction(&wire).await.unwrap();
    assert_eq!(id, TxId::MessageHash(named.hash));
    assert_eq!(Some(id), parse_wire(&wire).unwrap().id());
    assert_eq!(id.to_string(), hex);

    let sent = asked(&seen);
    assert_eq!(sent.len(), 1);
    assert_eq!(sent[0]["method"], "sendTransaction");
    assert_eq!(sent[0]["params"][0], json!(STANDARD.encode(&wire)));
    // The options are the ones a legacy transaction goes out with.
    assert_eq!(
        sent[0]["params"][1].to_string(),
        r#"{"encoding":"base64","maxRetries":null,"minContextSlot":null,"preflightCommitment":"confirmed","skipPreflight":false}"#
    );
    assert_eq!(sent[0]["params"].as_array().unwrap().len(), 2);
    // The node answered in a form that is known: it is the one it takes.
    assert_eq!(rpc.naming().accepted(), Some(TxNameForm::TxidHex));
    assert_eq!(rpc.naming().node_reply(&named.hash), None);
}

/// A node may answer a send with a name that is none of the guesses. The
/// transaction is still followed by its message hash, and the node's own
/// name is what it is asked with first.
#[tokio::test]
async fn what_the_node_answers_a_send_with_is_kept_and_asked_with_first() {
    let wire = v2_wire([9; 32]);
    let named = Named::of_wire(&wire).unwrap();
    let (rpc, seen) = node(move |method, params| match method {
        "sendTransaction" => Answer::Result(json!("a-name-of-the-node's-own")),
        _ if params[0][0] == "a-name-of-the-node's-own" => Answer::Result(confirmed(7)),
        _ => Answer::Refused("Invalid param: Invalid"),
    });
    let id = rpc.send_transaction(&wire).await.unwrap();
    assert_eq!(id, TxId::MessageHash(named.hash));
    assert_eq!(
        rpc.naming().node_reply(&named.hash).as_deref(),
        Some("a-name-of-the-node's-own")
    );
    asked(&seen);
    let status = rpc.get_signature_statuses(&[id]).await.unwrap();
    assert_eq!(status[0].as_ref().unwrap().slot, 7);
    let polls = asked(&seen);
    assert_eq!(polls.len(), 1, "{polls:?}");
    assert_eq!(polls[0]["params"], json!([["a-name-of-the-node's-own"]]));
}

/// Whatever form a node names a v2 transaction in, of the ones guessed, its
/// status is found: each form is asked with in the documented order until
/// one is known, and from then on that one alone.
#[tokio::test]
async fn a_status_is_found_by_whichever_form_the_node_takes() {
    for (at, form) in CANDIDATES.into_iter().enumerate() {
        let wire = v2_wire([at as u8 + 1; 32]);
        let named = Named::of_wire(&wire).unwrap();
        let names = named.candidates();
        let known = form.write(&named).unwrap();
        let node_knows = known.clone();
        let (rpc, seen) = node(move |method, params| match method {
            // The node answers a send with nothing that tells.
            "sendTransaction" => Answer::Result(Value::Null),
            _ => match params[0][0].as_str() {
                Some(name) if name == node_knows => Answer::Result(confirmed(11)),
                Some(name) => as_a_signature(name),
                None => Answer::Refused("Invalid param"),
            },
        });
        let id = rpc.send_transaction(&wire).await.unwrap();
        assert_eq!(rpc.naming().accepted(), None);
        asked(&seen);

        let status = rpc.get_signature_statuses(&[id]).await.unwrap();
        let status = status[0].clone().expect("found");
        assert_eq!(status.slot, 11);
        assert_eq!(status.err, None);
        assert_eq!(status.confirmation, Some(ConfirmationLevel::Confirmed));
        // Asked in order, one name a request, up to the one it knows.
        let tried: Vec<Value> = asked(&seen)
            .iter()
            .map(|request| {
                assert_eq!(request["method"], "getSignatureStatuses");
                request["params"].clone()
            })
            .collect();
        let expected: Vec<Value> = names[..=at]
            .iter()
            .map(|(_, name)| json!([[name]]))
            .collect();
        assert_eq!(tried, expected, "{form:?}");
        assert_eq!(rpc.naming().accepted(), Some(form));

        // From then on, that form alone.
        rpc.get_signature_statuses(&[id]).await.unwrap();
        assert_eq!(asked(&seen).len(), 1, "{form:?}");
    }
}

/// A node of today knows no v2 transaction: it refuses the names that are
/// not 64 bytes in base58 and has not seen the ones that are. That is a
/// transaction not seen yet, as one that never lands is. A node that refuses
/// every name is an error, and is asked again at the next poll.
#[tokio::test]
async fn a_node_that_knows_no_form_has_not_seen_it_and_one_that_refuses_all_says_so() {
    let id = TxId::of_v2_message(&[0x82, 1, 2, 3]);
    let (rpc, seen) = node(|_, params| as_a_signature(params[0][0].as_str().unwrap()));
    assert_eq!(rpc.get_signature_statuses(&[id]).await, Ok(vec![None]));
    // Not sent from here: the three forms its hash gives.
    assert_eq!(asked(&seen).len(), 3);

    let (rpc, _) = node(|_, _| Answer::Refused("Invalid param: Invalid"));
    let err = rpc.get_signature_statuses(&[id]).await.unwrap_err();
    assert!(
        matches!(&err, RpcError::Message(text) if text.contains("Invalid param")),
        "{err:?}"
    );
}

/// A search says at which slot the node has nothing of a transaction, which is
/// what one is called expired by. A node not known to take any name for a v2
/// transaction shows nothing by not finding it, so that is no slot.
#[tokio::test]
async fn a_v2_transaction_is_missing_only_from_a_node_that_takes_its_name() {
    let id = TxId::of_v2_message(&[0x82, 1, 2, 3]);
    let first = TxId::Signature(Signature::from([7u8; 64]));
    let (rpc, _) = node(|_, params| as_a_signature(params[0][0].as_str().unwrap()));
    let found = rpc.search_signature_statuses(&[id]).await;
    assert_eq!(found, Ok((0, vec![None])));
    let found = rpc.search_signature_statuses(&[first]).await;
    assert_eq!(found, Ok((1, vec![None])));

    let (known, seen) = node(|_, _| Answer::Result(unknown()));
    known.naming().found(TxNameForm::TxidHex);
    let found = known.search_signature_statuses(&[id]).await;
    assert_eq!(found, Ok((1, vec![None])));
    assert_eq!(
        asked(&seen)[0]["params"][1],
        json!({ "searchTransactionHistory": true })
    );
}

/// Signatures are asked about together in one request, as ever, and a v2
/// transaction beside them on its own. The answers keep the order asked.
#[tokio::test]
async fn signatures_and_message_hashes_are_asked_about_in_one_poll() {
    let first = Signature::from([7u8; 64]);
    let second = Signature::from([8u8; 64]);
    let v2 = TxId::of_v2_message(&[0x82, 1, 2, 3]);
    let hex = v2.to_string();
    let knows = hex.clone();
    let (rpc, seen) = node(move |_, params| {
        let names = params[0].as_array().unwrap();
        if names.len() == 2 {
            let mut both = confirmed(3);
            both["value"] = json!([null, both["value"][0]]);
            return Answer::Result(both);
        }
        match names[0].as_str() {
            Some(name) if name == knows => Answer::Result(confirmed(9)),
            _ => Answer::Result(unknown()),
        }
    });
    let statuses = rpc
        .get_signature_statuses(&[TxId::Signature(first), v2, TxId::Signature(second)])
        .await
        .unwrap();
    let slots: Vec<Option<u64>> = statuses
        .iter()
        .map(|status| status.as_ref().map(|status| status.slot))
        .collect();
    assert_eq!(slots, [None, Some(9), Some(3)]);
    let polls = asked(&seen);
    assert_eq!(
        polls[0]["params"],
        json!([[first.to_string(), second.to_string()]])
    );
    assert_eq!(polls[1]["params"], json!([[hex]]));
    assert_eq!(polls.len(), 2);
}

/// A failure on chain reads as it does for any transaction, and one this
/// build has no name for reads as the node wrote it.
#[tokio::test]
async fn a_v2_transaction_that_failed_says_why() {
    let id = TxId::of_v2_message(&[0x82, 1, 2, 3]);
    for (err, text) in [
        (
            json!({ "InstructionError": [0, { "Custom": 1 }] }),
            "custom program error: 0x1",
        ),
        (
            json!({ "TypedSignatureRefused": 3 }),
            r#"{"TypedSignatureRefused":3}"#,
        ),
    ] {
        let (rpc, _) = node(move |_, _| {
            let mut failed = confirmed(4);
            failed["value"][0]["err"] = err.clone();
            Answer::Result(failed)
        });
        let status = rpc.get_signature_statuses(&[id]).await.unwrap();
        let said = status[0].clone().unwrap().err.unwrap();
        assert!(said.contains(text), "{said}");
    }
}

/// `getTransaction` is told the app reads version 2 only when it asks about
/// a v2 transaction, and the answer's bytes are kept as they are: this
/// crate reads them as no transaction type. `wallet-core` reads them.
#[tokio::test]
async fn a_landed_v2_transaction_is_read_from_its_bytes() {
    let wire = v2_wire([9; 32]);
    let named = Named::of_wire(&wire).unwrap();
    let id = TxId::MessageHash(named.hash);
    // A `version` no type of this build reads, and one it does.
    for version in [json!(2), json!("v2")] {
        let blob = STANDARD.encode(&wire);
        let hex = solana_transaction::txid::to_hex(&named.hash);
        let (rpc, seen) = node(move |_, params| {
            if params[0] != json!(hex) {
                return Answer::Refused("Invalid param: Invalid");
            }
            Answer::Result(json!({
                "slot": 77,
                "blockTime": 1_800_000_000,
                "version": version,
                "transaction": [blob, "base64"],
                "meta": {
                    "err": null,
                    "status": { "Ok": null },
                    "fee": 5000,
                    "preBalances": [10_000, 0, 1],
                    "postBalances": [4_999, 1, 1],
                    "logMessages": ["Program 11111111111111111111111111111111 invoke [1]"],
                },
            }))
        });
        let landed = rpc.get_landed_transaction(&id).await.unwrap().unwrap();
        assert_eq!(landed.wire, wire);
        assert_eq!((landed.slot, landed.block_time), (77, Some(1_800_000_000)));
        assert_eq!((landed.fee, landed.err.clone()), (5000, None));
        assert_eq!(landed.pre_balances, [10_000, 0, 1]);
        assert_eq!(landed.post_balances, [4_999, 1, 1]);
        assert_eq!(landed.logs.len(), 1);
        let view = parse_wire(&landed.wire).unwrap();
        assert_eq!(view.format, TxFormat::V2);
        assert_eq!(view.id(), Some(id));

        let requests = asked(&seen);
        assert_eq!(
            requests[0].to_string(),
            format!(
                r#"{{"method":"getTransaction","params":["{}",{{"commitment":"confirmed","encoding":"base64","maxSupportedTransactionVersion":2}}]}}"#,
                solana_transaction::txid::to_hex(&named.hash)
            )
        );
        assert_eq!(rpc.naming().accepted(), Some(TxNameForm::TxidHex));
    }

    // A node that does not have it, by any name.
    let (rpc, _) = node(|_, _| Answer::Result(Value::Null));
    assert_eq!(rpc.get_landed_transaction(&id).await, Ok(None));
}

/// A page of an address's transactions may name some by a signature, some
/// by a message hash, and some in no way this build reads. The ones it
/// reads stand, in order.
#[tokio::test]
async fn a_page_of_history_keeps_every_entry_it_can_read() {
    let signature = Signature::from([7u8; 64]);
    let hash = TxId::of_v2_message(&[0x82, 1, 2, 3]);
    let padded = TxId::of_v2_message(&[0x82, 4, 5, 6]);
    let padded_name = TxNameForm::IndexKey
        .write(&Named::of_hash(padded.message_hash().unwrap()))
        .unwrap();
    let hex = hash.to_string();
    let (rpc, seen) = node(move |_, _| {
        let entry = |name: &str, slot: u64| {
            json!({
                "signature": name,
                "slot": slot,
                "err": null,
                "memo": null,
                "blockTime": 1_800_000_000 + slot,
                "confirmationStatus": "finalized",
            })
        };
        Answer::Result(json!([
            entry(SIGNATURE_BASE58, 9),
            entry(&hex, 8),
            entry("not a transaction's name", 7),
            entry(&padded_name, 6),
        ]))
    });
    let listed = rpc.get_address_history(&address(), 25, None).await.unwrap();
    let ids: Vec<(TxId, u64)> = listed
        .iter()
        .map(|entry| (entry.signature, entry.slot))
        .collect();
    assert_eq!(
        ids,
        [(TxId::Signature(signature), 9), (hash, 8), (padded, 6)]
    );
    assert_eq!(listed[1].block_time, Some(1_800_000_008));
    // The first form the node wrote is the one it is asked with.
    assert_eq!(rpc.naming().accepted(), Some(TxNameForm::TxidHex));
    let used = rpc.get_signatures_for_address(&address(), 4).await.unwrap();
    assert_eq!(used.len(), 3);
    asked(&seen);

    // Going back from a v2 transaction: it is named as the node names it.
    let older = rpc
        .get_address_history(&address(), 25, Some(&hash))
        .await
        .unwrap();
    assert_eq!(older.len(), 3);
    assert_eq!(
        asked(&seen)[0].to_string(),
        format!(
            r#"{{"method":"getSignaturesForAddress","params":["{ADDRESS}",{{"before":"{hash}","limit":25,"minContextSlot":null,"until":null}}]}}"#
        )
    );
}

/// A v2 transaction is simulated from its bytes, with the options any other
/// is. A node that cannot read it is said to be one that cannot simulate
/// v2, in those words, and not by what it failed to decode.
#[tokio::test]
async fn a_v2_transaction_is_simulated_from_its_bytes_or_the_node_is_said_not_to() {
    let wire = v2_wire([9; 32]);
    let request = SimulationRequest {
        wire: wire.clone(),
        replace_recent_blockhash: true,
        watched: vec![address()],
    };
    let (rpc, seen) = node(|_, _| Answer::Result(simulated()));
    let reply = rpc.simulate(&request).await.unwrap();
    assert_eq!(reply.units_consumed, Some(150));
    assert_eq!(reply.logs, ["ran"]);
    assert_eq!(reply.balances, [0]);
    assert_eq!(reply.err, None);
    let sent = asked(&seen);
    assert_eq!(sent[0]["method"], "simulateTransaction");
    assert_eq!(sent[0]["params"][0], json!(STANDARD.encode(&wire)));
    assert_eq!(
        sent[0]["params"][1].to_string(),
        format!(
            r#"{{"accounts":{{"addresses":["{ADDRESS}"],"encoding":"base64"}},"commitment":"confirmed","encoding":"base64","innerInstructions":true,"minContextSlot":null,"replaceRecentBlockhash":true,"sigVerify":false}}"#
        )
    );

    let (rpc, _) = node(|_, _| {
        Answer::Refused("failed to deserialize solana_transaction::versioned::VersionedTransaction: invalid transaction discriminator")
    });
    let err = rpc.simulate(&request).await.unwrap_err();
    assert_eq!(
        err,
        RpcError::Message("This node cannot simulate v2 transactions (SIMD-0759).".into())
    );
}

/// A node that refuses a v2 transaction has not taken it, and says why in
/// its own words.
#[tokio::test]
async fn a_node_that_refuses_a_v2_transaction_says_why() {
    let wire = v2_wire([9; 32]);
    let (rpc, _) = node(|_, _| Answer::Refused("invalid transaction discriminator"));
    let err = rpc.send_transaction(&wire).await.unwrap_err();
    assert!(
        matches!(&err, RpcError::Message(text) if text.contains("invalid transaction discriminator")
            && text.starts_with("This node does not take v2 transactions")),
        "{err:?}"
    );
    assert!(!err.may_have_gone_out());
}

/// A node that takes v2 transactions and refuses this one for its size is
/// not said to take none: what is said is the size, and its own words. So
/// edgenet's node (Agave 5.0.0-alpha.2) answered the 5,283 bytes that
/// create a Vector · ML-DSA-44 account paid by the key's own wallet.
#[tokio::test]
async fn a_node_that_refuses_a_v2_transaction_for_its_size_says_so() {
    const SAID: &str = "decoded data too large: 5283 bytes (max: 4096 bytes)";
    let wire = v2_wire([9; 32]);
    assert_eq!(wire.len(), 3_890);
    let size = "3,890 bytes";
    let (rpc, _) = node(|_, _| Answer::Refused(SAID));
    let err = rpc.send_transaction(&wire).await.unwrap_err();
    let RpcError::Message(text) = &err else {
        panic!("{err:?}");
    };
    assert!(
        text.starts_with(&format!(
            "This node does not take a transaction as large as this one, {size}. A v2 transaction (SIMD-0759) may hold 8,192 bytes"
        )),
        "{text}"
    );
    assert!(text.ends_with(SAID), "{text}");
    assert!(!text.contains("does not take v2 transactions"), "{text}");
    assert!(!err.may_have_gone_out());

    let request = SimulationRequest {
        wire,
        replace_recent_blockhash: true,
        watched: Vec::new(),
    };
    let err = rpc.simulate(&request).await.unwrap_err();
    assert_eq!(
        err,
        RpcError::Message(format!(
            "This node does not simulate a transaction as large as this one, {size}."
        ))
    );
}
