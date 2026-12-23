//! History slice: what the tracker finds reaches it, and it is kept on disk.

use app_core::testing::{kit, kit_on};
use app_core::{NoticeKind, Outcome, TxStatus};
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use wallet_core::{AddressSignature, Cluster, TxId};

fn sig(byte: u8) -> TxId {
    TxId::Signature(Signature::from([byte; 64]))
}

fn sent(kit: &app_core::testing::Kit, signature: TxId) {
    kit.core.notices_push(NoticeKind::Transaction {
        flow: 1,
        signature,
        cluster: Cluster::Devnet,
        label: "Sign".into(),
        status: TxStatus::Sent,
    });
    kit.core.public().history_deferred("sent", |history| {
        history.record_sent(
            signature,
            &Cluster::Devnet,
            &[1, 2, 3],
            vec![Pubkey::new_from_array([1; 32])],
            "Sign",
            10,
        );
        true
    });
}

#[tokio::test]
async fn what_the_tracker_finds_moves_a_sent_transaction_on() {
    let kit = kit();
    sent(&kit, sig(1));
    sent(&kit, sig(2));
    let history = kit.core.slices().history.get();
    assert_eq!(history.get(&sig(1)).unwrap().outcome, Outcome::Pending);

    assert!(kit
        .core
        .notices_set_tx_status(sig(1), TxStatus::Confirmed { slot: 77 }));
    assert!(kit.core.notices_set_tx_status(sig(2), TxStatus::Expired));

    let history = kit.core.slices().history.get();
    let landed = history.get(&sig(1)).unwrap();
    assert_eq!(landed.outcome, Outcome::Succeeded);
    assert_eq!(landed.slot, Some(77));
    // It never landed, so it is not history.
    assert!(history.get(&sig(2)).is_none());
}

#[tokio::test]
async fn history_is_kept_across_a_restart() {
    let kit = kit();
    kit.core.public().history_deferred("listed", |history| {
        history.merge_listed(
            &Cluster::Devnet,
            Pubkey::new_from_array([1; 32]),
            &[AddressSignature {
                signature: sig(3),
                slot: 5,
                block_time: Some(1_700_000_000),
                err: None,
            }],
            10,
        )
    });
    kit.core.flush();
    assert!(kit.storage.read("history.json").is_some());

    let again = kit_on(kit.storage.clone());
    let history = again.core.slices().history.get();
    assert_eq!(history.get(&sig(3)).unwrap().slot, Some(5));
}

/// `fixtures/before-v2/history.json` is a history written before the app
/// knew of v2 transactions: every transaction named by its signature, in
/// base58. It reads as it did, and is written back under the same names, the
/// same bytes every time.
#[tokio::test]
async fn a_history_written_before_v2_reads_and_keeps_its_names() {
    let fixture = std::path::Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("tests/fixtures/before-v2/history.json");
    let written = std::fs::read(&fixture).unwrap();
    let storage = app_core::testing::MemoryStorage::default();
    storage.put("history.json", &written);

    let kit = kit_on(storage.clone());
    let history = kit.core.slices().history.get();
    assert_eq!(history.entries().len(), 3);
    assert_eq!(history.get(&sig(1)).unwrap().outcome, Outcome::Succeeded);
    assert_eq!(history.get(&sig(1)).unwrap().slot, Some(77));
    assert_eq!(history.get(&sig(2)).unwrap().outcome, Outcome::Pending);
    assert!(matches!(
        history.get(&sig(3)).unwrap().outcome,
        Outcome::Failed { .. }
    ));
    assert!(history
        .entries()
        .iter()
        .all(|entry| entry.signature.signature().is_some()));

    let save = || {
        kit.core.public().history_deferred("touched", |_| true);
        kit.core.flush();
        storage.read("history.json").unwrap()
    };
    let names = |bytes: &[u8]| -> Vec<String> {
        let saved: serde_json::Value = serde_json::from_slice(bytes).unwrap();
        let entries = saved["entries"].as_array().unwrap();
        entries
            .iter()
            .map(|entry| entry["signature"].as_str().unwrap().to_owned())
            .collect()
    };
    let saved = save();
    assert_eq!(names(&saved), names(&written));
    assert_eq!(save(), saved);
}

/// A v2 transaction is kept by the hash of its message, in hexadecimal,
/// beside the ones kept by a signature, and reads back as the same id.
#[tokio::test]
async fn a_v2_transaction_is_kept_in_the_history_by_its_message_hash() {
    let kit = kit();
    let v2 = TxId::of_v2_message(&[0x82, 1, 2, 3]);
    sent(&kit, sig(1));
    sent(&kit, v2);
    assert!(kit
        .core
        .notices_set_tx_status(v2, TxStatus::Confirmed { slot: 9 }));
    kit.core.flush();

    let saved: serde_json::Value =
        serde_json::from_slice(&kit.storage.read("history.json").unwrap()).unwrap();
    let kept: Vec<&str> = saved["entries"]
        .as_array()
        .unwrap()
        .iter()
        .map(|entry| entry["signature"].as_str().unwrap())
        .collect();
    assert!(kept.contains(&v2.to_string().as_str()), "{kept:?}");
    assert!(kept.contains(&sig(1).to_string().as_str()), "{kept:?}");
    assert_eq!(v2.to_string().len(), 64);

    let again = kit_on(kit.storage.clone());
    let history = again.core.slices().history.get();
    let entry = history.get(&v2).unwrap();
    assert_eq!(entry.signature, v2);
    assert_eq!(entry.outcome, Outcome::Succeeded);
    assert_eq!(entry.slot, Some(9));
    assert_eq!(history.get(&sig(1)).unwrap().outcome, Outcome::Pending);
}
