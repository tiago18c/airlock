//! v2 transactions (SIMD-0759) sent to a node that takes them, through the
//! code the app sends and follows them with (`wallet-rpc`).
//!
//! Nothing here runs unless asked: the test is `#[ignore]`d and needs a
//! node's URL. No public cluster takes v2 transactions, and the test
//! refuses the genesis hashes of mainnet-beta, devnet and testnet.
//!
//! ```text
//! AIRLOCK_V2_RPC_URL=http://127.0.0.1:8899 \
//!   cargo test -p flow-tests --test v2_live -- --ignored --nocapture
//! ```
//!
//! `AIRLOCK_V2_FUNDER`, an Ed25519 secret key in base58 or the path of a
//! keypair file (the JSON array `solana-keygen` writes), pays for the test's
//! two wallets. Without it they are funded by airdrop.
//!
//! Every key the test signs with is derived from a seed written below, so
//! anyone can sign for them: fund them only where the SOL is worth nothing.
//!
//! For each transaction it prints the wire in base64, the id this app
//! computes in every form a node might name it by, what the node answered
//! the send with, and which form the node took when asked about it. How a
//! node names a v2 transaction is not settled (SIMD-0759, discussion 763):
//! what this prints is what `crates/wallet-rpc/src/naming.rs` should be set
//! to.

use std::time::Duration;

use base64::Engine;
use serde_json::{json, Value};
use solana_keypair::Keypair;
use solana_message::v1::{self, TransactionConfig};
use solana_message::VersionedMessage;
use solana_signer::Signer;
use solana_transaction::versioned::VersionedTransaction;
use solana_typed_signature::{TypedSigner, ML_DSA_44_PUBLIC_KEY_BYTES, ML_DSA_44_SIGNATURE_BYTES};
use wallet_core::{Cluster, ConfirmationLevel, MlDsa44Signer, SolanaRpc, TxId};
use wallet_rpc::naming::Named;
use wallet_rpc::Rpc;

/// The seed of the ML-DSA-44 key. Public: never fund it on a real network.
const ML_DSA_SEED: [u8; 32] = [0x4d; 32];
/// The seed of the Ed25519 key that pays in the mixed and Ed25519-only
/// transactions. Public as well.
const ED25519_SEED: [u8; 32] = [0x45; 32];
/// What each of the two is given.
const FUNDING: u64 = 100_000_000;
/// What each transfer moves.
const LAMPORTS: u64 = 1_000_000;
/// How long a transaction is waited for.
const WAIT: Duration = Duration::from_secs(60);
/// How long a transaction that must not land is watched.
const WAIT_REFUSED: Duration = Duration::from_secs(20);

fn b64(bytes: &[u8]) -> String {
    base64::engine::general_purpose::STANDARD.encode(bytes)
}

/// `AIRLOCK_V2_FUNDER`: a secret key in base58, or the path of a keypair
/// file.
fn funder() -> Option<Keypair> {
    let given = std::env::var("AIRLOCK_V2_FUNDER").ok()?;
    let given = given.trim();
    let bytes = match std::fs::read_to_string(given) {
        Ok(file) => serde_json::from_str::<Vec<u8>>(&file)
            .expect("AIRLOCK_V2_FUNDER names a file that is not a keypair's JSON array"),
        Err(_) => bs58::decode(given)
            .into_vec()
            .expect("AIRLOCK_V2_FUNDER is neither a file nor base58"),
    };
    Some(match bytes.len() {
        32 => Keypair::new_from_array(bytes.try_into().unwrap()),
        _ => Keypair::try_from(bytes.as_slice()).expect("AIRLOCK_V2_FUNDER is not a keypair"),
    })
}

/// Waits until the node says `id` is confirmed, through the app's own
/// status request. `Ok` with its slot, `Err` with what was last heard.
async fn wait_for(rpc: &Rpc, id: TxId, wait: Duration) -> Result<u64, String> {
    let started = std::time::Instant::now();
    let mut last = "the node never showed it".to_string();
    while started.elapsed() < wait {
        match rpc.get_signature_statuses(&[id]).await {
            Ok(statuses) => {
                if let Some(status) = statuses.into_iter().next().flatten() {
                    if let Some(err) = status.err {
                        return Err(format!("it failed in slot {}: {err}", status.slot));
                    }
                    if matches!(
                        status.confirmation,
                        Some(ConfirmationLevel::Confirmed | ConfirmationLevel::Finalized)
                    ) {
                        return Ok(status.slot);
                    }
                    last = format!("seen in slot {}, not confirmed", status.slot);
                }
            }
            Err(e) => last = format!("the status request failed: {e}"),
        }
        tokio::time::sleep(Duration::from_millis(500)).await;
    }
    Err(last)
}

/// Gives the test's two addresses their SOL: a legacy transfer from the
/// funder, or an airdrop to each.
async fn fund(rpc: &Rpc, to: &[solana_pubkey::Pubkey]) {
    match funder() {
        Some(funder) => {
            let instructions: Vec<_> = to
                .iter()
                .map(|to| {
                    solana_system_interface::instruction::transfer(&funder.pubkey(), to, FUNDING)
                })
                .collect();
            let blockhash = rpc.get_latest_blockhash().await.expect("a blockhash");
            let message = solana_message::Message::new_with_blockhash(
                &instructions,
                Some(&funder.pubkey()),
                &blockhash,
            );
            let transaction = solana_transaction::Transaction::new(&[&funder], message, blockhash);
            let wire = wincode::serialize(&transaction).expect("the funding transaction");
            let id = rpc.send_transaction(&wire).await.expect("funding is sent");
            println!("funded by {} in {id}", funder.pubkey());
            wait_for(rpc, id, WAIT).await.expect("funding lands");
        }
        None => {
            for to in to {
                let reply = rpc
                    .raw("requestAirdrop", json!([to.to_string(), FUNDING]))
                    .await
                    .expect("an airdrop (set AIRLOCK_V2_FUNDER where the node gives none)");
                let id: TxId = reply
                    .as_str()
                    .and_then(|s| s.parse().ok())
                    .expect("the airdrop's signature");
                println!("airdrop to {to} in {id}");
                wait_for(rpc, id, WAIT).await.expect("the airdrop lands");
            }
        }
    }
}

/// Prints what is known of `wire` before it is sent: its bytes and every
/// name the app can write for it.
fn print_wire(title: &str, wire: &[u8]) -> Named {
    println!("\n=== {title} ===");
    println!("wire ({} bytes, base64): {}", wire.len(), b64(wire));
    let named = Named::of_wire(wire).expect("a v2 transaction");
    println!("id the app follows it by: {}", named.hash);
    for (form, name) in named.candidates() {
        println!("  as {:<28} {name}", form.label());
    }
    named
}

/// Asks the node about `named` by each form in turn, with no help from
/// the app's memory, and prints what it answers to each.
async fn print_lookups(rpc: &Rpc, named: &Named) {
    let mut names = named.candidates();
    if let Some(reply) = rpc.naming().node_reply(&named.hash) {
        names.insert(0, (wallet_rpc::TxNameForm::NodeReply, reply));
    }
    for (form, name) in names {
        let statuses = rpc
            .raw(
                "getSignatureStatuses",
                json!([[name], { "searchTransactionHistory": true }]),
            )
            .await;
        let statuses = match statuses {
            Ok(reply) => reply.get("value").cloned().unwrap_or(reply).to_string(),
            Err(e) => format!("error: {e}"),
        };
        println!("  getSignatureStatuses by {:<28} {statuses}", form.label());
        let transaction = rpc
            .raw(
                "getTransaction",
                json!([name, {
                    "encoding": "base64",
                    "commitment": "confirmed",
                    "maxSupportedTransactionVersion": 2,
                }]),
            )
            .await;
        let transaction = match transaction {
            Ok(Value::Null) => "null".to_string(),
            Ok(reply) => {
                let text = reply.to_string();
                format!("found ({} bytes of JSON)", text.len())
            }
            Err(e) => format!("error: {e}"),
        };
        println!(
            "  getTransaction       by {:<28} {transaction}",
            form.label()
        );
    }
}

/// Sends `wire` as the app does and follows it to confirmed, printing
/// every step. `Err` with why it did not land.
async fn send_and_follow(rpc: &Rpc, title: &str, wire: &[u8]) -> Result<(), String> {
    let named = print_wire(title, wire);
    let id = match rpc.send_transaction(wire).await {
        Ok(id) => id,
        Err(e) => {
            println!("the node refused the send: {e}");
            return Err(format!("{title}: the node refused the send: {e}"));
        }
    };
    println!(
        "the node answered the send with: {}",
        rpc.naming()
            .node_reply(&named.hash)
            .unwrap_or_else(|| "(nothing that is text)".into())
    );
    assert_eq!(id, TxId::MessageHash(named.hash), "the app's id of it");
    let landed = wait_for(rpc, id, WAIT).await;
    match &landed {
        Ok(slot) => println!("confirmed in slot {slot}"),
        Err(why) => println!("NOT confirmed: {why}"),
    }
    match rpc.naming().accepted() {
        Some(form) => println!("the node took the lookup by: {}", form.label()),
        None => println!("the node took no form of lookup"),
    }
    print_lookups(rpc, &named).await;
    match rpc.get_landed_transaction(&id).await {
        Ok(Some(_)) => println!("getTransaction through the app: read"),
        Ok(None) => println!("getTransaction through the app: not found"),
        Err(e) => println!("getTransaction through the app: {e}"),
    }
    landed.map(|_| ()).map_err(|why| format!("{title}: {why}"))
}

/// Sends `wire`, which no node may take, and says so if it lands.
async fn must_be_refused(rpc: &Rpc, title: &str, wire: &[u8]) -> Result<(), String> {
    let named = print_wire(title, wire);
    // Preflight would refuse it in simulation: the question is whether the
    // node's signature verification does.
    let sent = rpc
        .raw(
            "sendTransaction",
            json!([b64(wire), { "encoding": "base64", "skipPreflight": true }]),
        )
        .await;
    match sent {
        Err(e) => {
            println!("refused at the send, as it must be: {e}");
            Ok(())
        }
        Ok(reply) => {
            println!("the node answered the send with: {reply}");
            if let Some(reply) = reply.as_str() {
                rpc.naming().sent(wire, reply);
            }
            match wait_for(rpc, TxId::MessageHash(named.hash), WAIT_REFUSED).await {
                Ok(slot) => {
                    println!("IT LANDED, in slot {slot}");
                    Err(format!("{title}: it landed in slot {slot}"))
                }
                Err(why) => {
                    println!("it did not land, as it must not: {why}");
                    Ok(())
                }
            }
        }
    }
}

/// A v2 transfer of [`LAMPORTS`] from each of `signers` to `to`, paid by
/// the first, signed by all of them.
async fn v2_transfer(
    rpc: &Rpc,
    signers: &[&dyn TypedSigner],
    to: &solana_pubkey::Pubkey,
) -> VersionedTransaction {
    let payer = signers[0].try_address().expect("the payer's address");
    let instructions: Vec<_> = signers
        .iter()
        .map(|signer| {
            let from = signer.try_address().expect("a signer's address");
            solana_system_interface::instruction::transfer(&from, to, LAMPORTS)
        })
        .collect();
    let blockhash = rpc.get_latest_blockhash().await.expect("a blockhash");
    let message = v1::Message::try_compile_with_config(
        &payer,
        &instructions,
        blockhash,
        // A v1 body's limits default to nothing: a node refuses a
        // transaction that names no loaded accounts data size with
        // "exceeded max loaded accounts data size cap".
        TransactionConfig::empty()
            .with_compute_unit_limit(10_000)
            .with_loaded_accounts_data_size_limit(128 * 1024),
    )
    .expect("a message");
    let transaction = VersionedTransaction::try_new_typed(VersionedMessage::V2(message), signers)
        .expect("signed");
    assert!(
        transaction.verify_and_hash_message().is_ok(),
        "the SDK's own verifier takes it"
    );
    transaction
}

fn serialize(transaction: &VersionedTransaction) -> Vec<u8> {
    wincode::serialize(transaction).expect("a wire")
}

#[tokio::test]
#[ignore = "needs AIRLOCK_V2_RPC_URL, a node that takes v2 transactions"]
async fn v2_transactions_land_on_a_node_that_takes_them() {
    let url = std::env::var("AIRLOCK_V2_RPC_URL")
        .expect("set AIRLOCK_V2_RPC_URL to a node that takes v2 transactions (SIMD-0759)");
    let genesis = Rpc::probe(&url).await.expect("the node answers");
    // Mainnet-beta, devnet and testnet, by what the node itself says it is.
    assert!(
        Cluster::from_genesis_hash(&genesis).is_none(),
        "this is a public cluster (genesis {genesis}): the test signs with public keys and is not run there"
    );
    let rpc = Rpc::connect(&url);
    println!("node: genesis {genesis}");
    match rpc.raw("getVersion", json!([])).await {
        Ok(version) => println!("node: version {version}"),
        Err(e) => println!("node: getVersion failed: {e}"),
    }

    let ml_dsa = MlDsa44Signer::from_seed(&ML_DSA_SEED).expect("the ML-DSA-44 key");
    let ed25519 = Keypair::new_from_array(ED25519_SEED);
    let typed = ml_dsa.try_address().expect("its address");
    let to = Keypair::new_from_array([0x54; 32]).pubkey();
    println!(
        "ML-DSA-44 typed signer: {typed} (bump {})\nEd25519: {}\nto: {to}",
        ml_dsa.bump(),
        ed25519.pubkey()
    );
    fund(&rpc, &[typed, ed25519.pubkey()]).await;

    let mut failures = Vec::new();
    let mut note = |result: Result<(), String>| {
        if let Err(why) = result {
            failures.push(why);
        }
    };

    // 1. Paid and signed by the ML-DSA-44 typed signer alone.
    let alone = v2_transfer(&rpc, &[&ml_dsa], &to).await;
    note(send_and_follow(&rpc, "1. ML-DSA-44 pays and signs", &serialize(&alone)).await);

    // 2. An Ed25519 fee payer, the ML-DSA-44 key second.
    let mixed = v2_transfer(&rpc, &[&ed25519, &ml_dsa], &to).await;
    note(
        send_and_follow(
            &rpc,
            "2. Ed25519 pays, ML-DSA-44 signs second",
            &serialize(&mixed),
        )
        .await,
    );

    // 3. Ed25519 signers only.
    let plain = v2_transfer(&rpc, &[&ed25519], &to).await;
    note(send_and_follow(&rpc, "3. Ed25519 only", &serialize(&plain)).await);

    // 4. What must be refused. A transaction the ML-DSA-44 key pays ends
    // with that key's entry: scheme, bump, public key, signature.
    let fresh = serialize(&v2_transfer(&rpc, &[&ml_dsa], &to).await);
    let entry = fresh.len() - (2 + ML_DSA_44_PUBLIC_KEY_BYTES + ML_DSA_44_SIGNATURE_BYTES);
    assert_eq!(fresh[entry], 0x01, "the entry's scheme byte");
    assert_eq!(fresh[entry + 1], ml_dsa.bump(), "the entry's bump");

    let mut tampered = fresh.clone();
    *tampered.last_mut().unwrap() ^= 0x01;
    note(must_be_refused(&rpc, "4a. A tampered ML-DSA-44 signature", &tampered).await);

    let mut wrong_bump = fresh.clone();
    wrong_bump[entry + 1] = ml_dsa.bump().wrapping_sub(1);
    note(must_be_refused(&rpc, "4b. A wrong bump", &wrong_bump).await);

    assert!(failures.is_empty(), "\n{}", failures.join("\n"));
}
