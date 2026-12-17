//! The browser's client against nodes on a local port, and beside the
//! desktop's, Agave's: both must ask the same and read the same answers.

use crate::backend::tests::{answering, local_node, read_body, LONG};
use crate::naming::TxNaming;
use crate::v2::Raw;
use crate::{backend, web};
use base64::engine::general_purpose::STANDARD;
use base64::Engine;
use serde_json::{json, Value};
use solana_hash::Hash;
use solana_message::{Message, VersionedMessage};
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use solana_transaction::versioned::VersionedTransaction;
use std::io::Write;
use std::net::TcpListener;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::Duration;
use wallet_core::simulate::SimulationRequest;
use wallet_core::{KeypairSigner, RpcError, WalletSigner, TOKEN_PROGRAM_ID};

const HASH: &str = "EkSnNWid2cvwEVnVx9aBqawnmiCNiDgp3gUdkDPTKN1N";

fn key(byte: u8) -> Pubkey {
    Pubkey::new_from_array([byte; 32])
}

fn signature(byte: u8) -> Signature {
    Signature::from([byte; 64])
}

type Asked = Arc<Mutex<Vec<(String, Value)>>>;

/// A node that gives each request the `result` that `answer` has for its
/// method, and keeps what it was asked.
fn node(answer: impl Fn(&str) -> Value + Send + 'static) -> (String, Asked) {
    let asked = Asked::default();
    let seen = asked.clone();
    let url = local_node(move |mut stream| {
        let request: Value = serde_json::from_str(&read_body(&mut stream)).unwrap_or_default();
        let method = request["method"].as_str().unwrap_or_default().to_owned();
        let result = answer(&method);
        seen.lock()
            .unwrap()
            .push((method, request["params"].clone()));
        let reply = json!({ "jsonrpc": "2.0", "id": request["id"], "result": result }).to_string();
        let _ = stream.write_all(
            format!(
                "HTTP/1.1 200 OK\r\ncontent-type: application/json\r\ncontent-length: {}\r\nconnection: close\r\n\r\n{reply}",
                reply.len()
            )
            .as_bytes(),
        );
    });
    (url, asked)
}

fn account(data: &[u8], lamports: u64) -> Value {
    json!({
        "data": [STANDARD.encode(data), "base64"],
        "executable": false,
        "lamports": lamports,
        "owner": key(9).to_string(),
        "rentEpoch": u64::MAX,
        "space": 200,
    })
}

/// What a node answers each method with. The shapes are those of Agave 4.
fn as_a_node_does(method: &str) -> Value {
    let context = json!({ "slot": 341_197_053, "apiVersion": "4.0.1" });
    let at = |value: Value| json!({ "context": context, "value": value });
    match method {
        "getGenesisHash" => json!(HASH),
        "getLatestBlockhash" => {
            at(json!({ "blockhash": HASH, "lastValidBlockHeight": 319_185_402 }))
        }
        "getBlockHeight" => json!(319_185_252),
        "isBlockhashValid" => at(json!(true)),
        "getBalance" => at(json!(1_500_000)),
        "getAccountInfo" => at(account(&[1, 2, 3], 7)),
        "getMultipleAccounts" => at(json!([account(&[4, 5], 8), null])),
        "getTokenAccountsByOwner" => at(json!([{
            "pubkey": key(5).to_string(),
            "account": {
                "data": {
                    "program": "spl-token",
                    "parsed": {
                        "type": "account",
                        "info": {
                            "isNative": false,
                            "mint": key(6).to_string(),
                            "owner": key(1).to_string(),
                            "state": "initialized",
                            "tokenAmount": {
                                "amount": "1234567",
                                "decimals": 6,
                                "uiAmount": 1.234567,
                                "uiAmountString": "1.234567",
                            },
                        },
                    },
                    "space": 165,
                },
                "executable": false,
                "lamports": 2_039_280,
                "owner": TOKEN_PROGRAM_ID.to_string(),
                "rentEpoch": u64::MAX,
                "space": 165,
            },
        }])),
        "getProgramAccounts" => {
            json!([{ "pubkey": key(7).to_string(), "account": account(&[6], 9) }])
        }
        "sendTransaction" => json!(SIGNED.1.to_string()),
        "getSignatureStatuses" => at(json!([
            {
                "slot": 72,
                "confirmations": 10,
                "err": { "InstructionError": [0, { "Custom": 1 }] },
                "status": { "Err": { "InstructionError": [0, { "Custom": 1 }] } },
                "confirmationStatus": "confirmed",
            },
            null,
        ])),
        "getSignaturesForAddress" => json!([
            {
                "signature": signature(3).to_string(),
                "slot": 114,
                "err": null,
                "memo": null,
                "blockTime": 1_760_000_000,
                "confirmationStatus": "finalized",
            },
            {
                "signature": signature(4).to_string(),
                "slot": 113,
                "err": { "InstructionError": [2, "MissingRequiredSignature"] },
                "memo": "[4] text",
                "blockTime": null,
                "confirmationStatus": "finalized",
            },
        ]),
        "getTransaction" => json!({
            "slot": 430,
            "blockTime": 1_760_000_001,
            "version": "legacy",
            "transaction": [STANDARD.encode([1, 2, 3, 4]), "base64"],
            "meta": {
                "err": null,
                "status": { "Ok": null },
                "fee": 5000,
                "preBalances": [10_000, 0],
                "postBalances": [4_000, 1_000],
                "innerInstructions": [],
                "logMessages": ["Program 11111111111111111111111111111111 success"],
                "preTokenBalances": [],
                "postTokenBalances": [{
                    "accountIndex": 1,
                    "mint": key(6).to_string(),
                    "owner": key(1).to_string(),
                    "programId": TOKEN_PROGRAM_ID.to_string(),
                    "uiTokenAmount": {
                        "amount": "42",
                        "decimals": 6,
                        "uiAmount": 0.000042,
                        "uiAmountString": "0.000042",
                    },
                }],
                "rewards": [],
                "loadedAddresses": { "writable": [key(8).to_string()], "readonly": [] },
                "computeUnitsConsumed": 150,
            },
        }),
        "simulateTransaction" => at(json!({
            "err": { "InstructionError": [0, { "Custom": 6001 }] },
            "logs": ["Program log: Error: 6001"],
            "accounts": [account(&[], 77), null],
            "unitsConsumed": 2366,
            "loadedAccountsDataSize": 413,
            "returnData": {
                "programId": key(9).to_string(),
                "data": [STANDARD.encode([42]), "base64"],
            },
            "innerInstructions": [{
                "index": 0,
                "instructions": [
                    { "programIdIndex": 2, "accounts": [0, 1], "data": "3Bxs4h", "stackHeight": 2 },
                ],
            }],
            "replacementBlockhash": null,
        })),
        "getEpochInfo" => json!({
            "absoluteSlot": 166_598,
            "blockHeight": 166_500,
            "epoch": 27,
            "slotIndex": 2790,
            "slotsInEpoch": 8192,
            "transactionCount": 22_661_093,
        }),
        "getMinimumBalanceForRentExemption" => json!(2_282_880),
        "getStakeMinimumDelegation" => at(json!(1_000_000_000)),
        "getInflationReward" => json!([
            {
                "epoch": 849,
                "effectiveSlot": 224,
                "amount": 2500,
                "postBalance": 499_999_442_500u64,
                "commission": 5,
            },
            null,
        ]),
        _ => Value::Null,
    }
}

macro_rules! ask {
    ($out:ident, $node:ident . $method:ident ( $($arg:expr),* )) => {
        $out.push((
            stringify!($method),
            format!("{:?}", $node.$method($($arg),*).await),
        ))
    };
}

/// The outcome of every method of a backend, by name, as text.
macro_rules! every_method {
    ($node:expr) => {{
        let node = $node;
        let naming = TxNaming::of_node("every method");
        let pair = [key(1), key(2)];
        let signatures = [signature(3), signature(4)];
        let simulated = SimulationRequest {
            wire: SIGNED.0.clone(),
            replace_recent_blockhash: true,
            watched: pair.to_vec(),
        };
        let mut out: Vec<(&str, String)> = Vec::new();
        ask!(out, node.genesis_hash());
        ask!(out, node.latest_blockhash());
        ask!(out, node.latest_blockhash_with_height());
        ask!(out, node.block_height());
        ask!(out, node.blockhash_valid(&Hash::new_from_array([1; 32])));
        ask!(out, node.balance(&key(1)));
        ask!(out, node.account(&key(1)));
        ask!(out, node.accounts(&pair));
        ask!(out, node.account_heads(&pair, 2));
        ask!(out, node.lamports(&pair, 0));
        ask!(out, node.lamports(&pair, 77));
        ask!(out, node.token_accounts(&key(1), TOKEN_PROGRAM_ID, 0));
        ask!(out, node.token_accounts(&key(1), TOKEN_PROGRAM_ID, 78));
        ask!(out, node.program_accounts(&key(9), 200, 44, &key(1)));
        ask!(out, node.send(&SIGNED.0));
        ask!(out, node.signature_statuses(&signatures));
        ask!(out, node.search_signature_statuses(&signatures));
        ask!(out, node.signatures_for_address(&naming, &key(1), 25));
        ask!(out, node.address_history(&naming, &key(1), 25, None));
        ask!(
            out,
            node.address_history(&naming, &key(1), 25, Some(&signature(3)))
        );
        ask!(out, node.landed_transaction(&signature(3)));
        ask!(out, node.simulate(&simulated));
        ask!(out, node.epoch_info());
        ask!(out, node.rent_exemption(200));
        ask!(out, node.stake_minimum_delegation());
        ask!(out, node.inflation_rewards(&pair, 849));
        out
    }};
}

/// A signed transaction, and its signature.
static SIGNED: LazyLock<(Vec<u8>, Signature)> = LazyLock::new(|| {
    let payer = KeypairSigner::new_random();
    let message = VersionedMessage::Legacy(Message::new(&[], Some(&payer.pubkey())));
    let signature = payer.try_sign_message(&message.serialize()).unwrap();
    let wire = wincode::serialize(&VersionedTransaction {
        signatures: vec![signature].into(),
        message,
    });
    (wire.unwrap(), signature)
});

/// `asked` without what says nothing (a null, a false that is the default),
/// and with the two things the clients word differently worded one way: the
/// desktop asks for account data compressed, and gives an address to look for
/// as bytes where the browser gives it in base58.
fn plain(asked: &Value) -> Value {
    match asked {
        Value::Array(items) => items.iter().map(plain).collect(),
        Value::Object(fields) if fields.contains_key("bytes") => {
            let bytes = match &fields["bytes"] {
                Value::Array(_) => {
                    let bytes: Vec<u8> = serde_json::from_value(fields["bytes"].clone()).unwrap();
                    json!(bs58::encode(bytes).into_string())
                }
                text => text.clone(),
            };
            json!({ "offset": fields["offset"], "bytes": bytes })
        }
        Value::Object(fields) => fields
            .iter()
            .filter(|(_, value)| !value.is_null() && **value != json!(false))
            .map(|(name, value)| (name.clone(), plain(value)))
            .collect(),
        Value::String(text) if text == "base64+zstd" => json!("base64"),
        Value::Null => json!([]),
        other => other.clone(),
    }
}

#[tokio::test]
async fn both_clients_ask_the_same_and_read_the_same() {
    let (url, desktop_asked) = node(as_a_node_does);
    let desktop = every_method!(backend::Backend::new(&url, LONG));
    let (url, web_asked) = node(as_a_node_does);
    let web = every_method!(web::Backend::new(&url, LONG));
    for (desktop, web) in desktop.iter().zip(&web) {
        assert!(web.1.starts_with("Ok("), "{web:?}");
        assert_eq!(web, desktop);
    }
    let (desktop_asked, web_asked) = (desktop_asked.lock().unwrap(), web_asked.lock().unwrap());
    assert_eq!(web_asked.len(), web.len());
    assert_eq!(desktop_asked.len(), desktop.len());
    for (desktop, web) in desktop_asked.iter().zip(web_asked.iter()) {
        assert_eq!(web.0, desktop.0);
        assert_eq!(plain(&web.1), plain(&desktop.1), "{}", web.0);
    }
}

/// What `v2` writes its requests with, on either client.
#[tokio::test]
async fn both_clients_ask_a_raw_request_alike() {
    let (url, desktop_asked) = node(as_a_node_does);
    let desktop = backend::Backend::new(&url, LONG);
    let (url, web_asked) = node(as_a_node_does);
    let web = web::Backend::new(&url, LONG);
    let request = SimulationRequest {
        wire: SIGNED.0.clone(),
        replace_recent_blockhash: true,
        watched: vec![key(1)],
    };
    assert_eq!(web.commitment(), desktop.commitment());
    assert_eq!(plain(&web.send_config()), plain(&desktop.send_config()));
    assert_eq!(
        plain(&web.simulate_config(&request)),
        plain(&desktop.simulate_config(&request))
    );
    let params = json!([["a name"]]);
    assert_eq!(
        web.raw(Raw::Statuses, params.clone()).await.unwrap(),
        desktop.raw(Raw::Statuses, params).await.unwrap()
    );
    assert_eq!(*web_asked.lock().unwrap(), *desktop_asked.lock().unwrap());
    // A send cut off by a proxy may have gone out.
    let url = answering("502 Bad Gateway", "<html>Bad gateway</html>");
    let (web, desktop) = (
        web::Backend::new(&url, LONG)
            .raw(Raw::Send, json!([]))
            .await,
        backend::Backend::new(&url, LONG)
            .raw(Raw::Send, json!([]))
            .await,
    );
    assert!(web.unwrap_err().may_have_gone_out());
    assert!(desktop.unwrap_err().may_have_gone_out());
}

#[tokio::test]
async fn the_options_that_matter_are_asked_for() {
    let (url, asked) = node(as_a_node_does);
    let web = web::Backend::new(&url, LONG);
    web.send(&SIGNED.0).await.unwrap();
    web.search_signature_statuses(&[signature(3), signature(4)])
        .await
        .unwrap();
    web.lamports(&[key(1), key(2)], 77).await.unwrap();
    web.token_accounts(&key(1), TOKEN_PROGRAM_ID, 78)
        .await
        .unwrap();
    let asked = asked.lock().unwrap();
    assert_eq!(
        asked[0].1,
        json!([
            STANDARD.encode(&SIGNED.0),
            { "encoding": "base64", "preflightCommitment": "confirmed" }
        ])
    );
    assert_eq!(asked[1].1[1], json!({ "searchTransactionHistory": true }));
    assert_eq!(asked[2].1[1]["minContextSlot"], 77);
    assert_eq!(asked[3].1[2]["minContextSlot"], 78);
}

#[tokio::test]
async fn an_answer_of_another_shape_is_an_error() {
    for (what, result) in [
        ("null", Value::Null),
        ("a number", json!(-1)),
        ("a text", json!("text")),
        ("a list", json!([[]])),
        ("an object", json!({ "unexpected": true })),
    ] {
        let null = result.is_null();
        let (url, _) = node(move |_| result.clone());
        for (method, outcome) in every_method!(web::Backend::new(&url, LONG)) {
            if null && method == "landed_transaction" {
                assert_eq!(outcome, "Ok(None)");
            } else {
                assert!(outcome.starts_with("Err("), "{method}, {what}: {outcome}");
            }
            if method == "send" {
                assert!(outcome.contains("NoAnswer"), "{what}: {outcome}");
            }
        }
    }
    // Fewer answers than were asked for would be read as another's.
    let (url, _) = node(|_| json!({ "context": { "slot": 1 }, "value": [] }));
    let web = web::Backend::new(&url, LONG);
    assert!(web.accounts(&[key(1)]).await.is_err());
    assert!(web.signature_statuses(&[signature(1)]).await.is_err());
}

/// An error with its text left out.
fn kind(err: &RpcError) -> std::mem::Discriminant<RpcError> {
    std::mem::discriminant(err)
}

#[tokio::test]
async fn both_clients_tell_a_refusal_from_no_answer() {
    let refused = RpcError::Message(String::new());
    let no_answer = RpcError::NoAnswer(String::new());
    let page = "<html>Bad gateway</html>";
    let internal = r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32603,"message":"Internal"}}"#;
    // The logs of a program can say anything.
    let preflight = r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32002,"message":"Transaction simulation failed: Error processing Instruction 0: custom program error: 0x1","data":{"accounts":null,"err":{"InstructionError":[0,{"Custom":1}]},"innerInstructions":null,"logs":["Program log: request timed out","Program failed"],"returnData":null,"unitsConsumed":150}}}"#;
    let behind = r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32016,"message":"Minimum context slot has not been reached","data":{"contextSlot":5}}}"#;
    let limited = r#"{"jsonrpc":"2.0","id":1,"error":{"code":-32429,"message":"Slow down"}}"#;
    let no_result = r#"{"jsonrpc":"2.0","id":1,"result":null}"#;
    // The status and body, then what a send and a read make of them.
    for (status, body, send, read) in [
        ("502 Bad Gateway", page, &no_answer, &refused),
        ("504 Gateway Timeout", page, &no_answer, &RpcError::Timeout),
        ("500 Internal Server Error", internal, &no_answer, &refused),
        ("200 OK", page, &no_answer, &refused),
        ("200 OK", no_result, &no_answer, &refused),
        ("400 Bad Request", "", &refused, &refused),
        ("200 OK", internal, &refused, &refused),
        ("200 OK", preflight, &refused, &refused),
        ("200 OK", behind, &RpcError::Behind, &RpcError::Behind),
        (
            "200 OK",
            limited,
            &RpcError::RateLimited,
            &RpcError::RateLimited,
        ),
    ] {
        let url = answering(status, body);
        let desktop = backend::Backend::new(&url, LONG);
        let web = web::Backend::new(&url, LONG);
        for (what, expected, desktop, web) in [
            (
                "send",
                send,
                desktop.send(&SIGNED.0).await.unwrap_err(),
                web.send(&SIGNED.0).await.unwrap_err(),
            ),
            (
                "read",
                read,
                desktop.balance(&key(1)).await.unwrap_err(),
                web.balance(&key(1)).await.unwrap_err(),
            ),
        ] {
            let case = format!("{what}, {status}, {body}: {desktop:?}, {web:?}");
            assert_eq!(kind(&desktop), kind(expected), "{case}");
            assert_eq!(kind(&web), kind(expected), "{case}");
            if body == preflight {
                assert_eq!(web.to_string().trim(), desktop.to_string().trim());
            }
        }
    }
}

#[tokio::test]
async fn being_asked_too_often_is_told_by_the_status() {
    for body in ["Too many requests", "", "{}"] {
        let web = web::Backend::new(&answering("429 Too Many Requests", body), LONG);
        let sent = web.send(&SIGNED.0).await.unwrap_err();
        assert_eq!(sent, RpcError::RateLimited);
        let read = web.balance(&key(1)).await.unwrap_err();
        assert_eq!(read, RpcError::RateLimited);
    }
}

#[tokio::test]
async fn a_send_named_as_another_transaction_may_have_gone_out() {
    let (url, _) = node(|_| json!(signature(5).to_string()));
    let err = web::Backend::new(&url, LONG)
        .send(&SIGNED.0)
        .await
        .unwrap_err();
    assert!(err.may_have_gone_out(), "{err:?}");
}

#[tokio::test]
async fn a_send_cut_off_may_have_gone_out_and_no_error_names_the_node() {
    const SECRET: &str = "my-api-key";
    let closed = {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        format!("http://{}", listener.local_addr().unwrap())
    };
    let dropped = local_node(|mut stream| {
        read_body(&mut stream);
    });
    let cut_short = local_node(|mut stream| {
        read_body(&mut stream);
        let _ = stream.write_all(b"HTTP/1.1 200 OK\r\ncontent-length: 500\r\n\r\n{\"jsonrpc\"");
    });
    let silent = local_node(|mut stream| {
        read_body(&mut stream);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_secs(5));
            drop(stream);
        });
    });
    for (what, url, timeout) in [
        // The browser does not say whether a connection was made.
        ("closed", closed, LONG),
        ("dropped", dropped, LONG),
        ("cut short", cut_short, LONG),
        ("silent", silent, Duration::from_millis(300)),
        ("an error", answering("502 Bad Gateway", ""), LONG),
        ("unreadable", answering("200 OK", "<html>"), LONG),
    ] {
        let host = url.trim_start_matches("http://").to_owned();
        let web = web::Backend::new(&format!("{url}/{SECRET}?api-key={SECRET}"), timeout);
        let err = web.send(&SIGNED.0).await.unwrap_err();
        assert!(err.may_have_gone_out(), "{what}: {err:?}");
        assert_eq!(what == "silent", err == RpcError::Timeout, "{err:?}");
        let text = err.to_string();
        assert!(!text.contains(SECRET) && !text.contains(&host), "{text}");
    }
    // Not a URL at all, so nothing is sent.
    let web = web::Backend::new(&format!("{SECRET} not a url"), LONG);
    let err = web.send(&SIGNED.0).await.unwrap_err();
    assert!(!err.may_have_gone_out(), "{err:?}");
    assert!(!err.to_string().contains(SECRET), "{err}");
}
