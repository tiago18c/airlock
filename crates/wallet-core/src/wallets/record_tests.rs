//! Tests of the wallet record and how it is stored.

use super::record::*;
use super::squads::{
    Squad, SquadChanges, SquadConfig, SquadsMember, SquadsProgram, PERMISSION_ALL, PERMISSION_VOTE,
};
use super::vector::SchemeId;
use crate::ids::WalletId;
use solana_pubkey::Pubkey;
use wallet_vault::SecretBytes;

#[test]
fn debug_does_not_print_secrets() {
    let wallet = WalletRecord::from_keypair_seed("hot", [0xab; 32]);
    let shown = format!("{wallet:?}");
    assert!(shown.contains("redacted"));
    assert!(!shown.contains("abab"));
}

/// A record made for the three signer programs kept the old nonce program's
/// account as `nonce`. The signer program holds its own, so that one is
/// dropped and Settings offers to create one again.
#[test]
fn a_nonce_account_of_the_signer_programs_before_is_not_read() {
    let key = Pubkey::new_from_array([1; 32]);
    let mut signer = WalletRecord::programmatic("Signer", key, None);
    signer
        .kind
        .set_signer_nonce(Some(Pubkey::new_from_array([7; 32])));
    let mut saved = serde_json::to_value(&signer).unwrap();
    let protocol = saved["kind"]["protocol"].as_object_mut().unwrap();
    let account = protocol.remove("signerNonce").unwrap();
    protocol.insert("nonce".into(), account);
    let loaded: WalletRecord = serde_json::from_value(saved).unwrap();
    assert_eq!(loaded.kind.signer_nonce(), None);
    assert_eq!(
        loaded.kind,
        WalletRecord::programmatic("Signer", key, None).kind
    );
}

#[test]
fn a_programmatic_signer_of_either_protocol_survives_being_stored() {
    let key = Pubkey::new_from_array([1; 32]);
    let hot = WalletId::new();
    let mut signer = WalletRecord::programmatic("Signer", key, Some(hot));
    signer
        .kind
        .set_signer_nonce(Some(Pubkey::new_from_array([7; 32])));
    let vector = WalletRecord::vector(
        "Quantum",
        SchemeId::MlDsa44,
        Pubkey::new_from_array([2; 32]),
        vec![9; 1312],
        Authority::Held {
            secret: SecretBytes(vec![0xab; 32]),
            next_leaf: 0,
        },
    );
    for wallet in [signer, vector] {
        let saved = serde_json::to_value(&wallet).unwrap();
        assert_eq!(saved["kind"]["type"], "programmatic");
        let loaded: WalletRecord = serde_json::from_value(saved).unwrap();
        assert_eq!(loaded, wallet);
    }
}

#[test]
fn a_key_kept_in_a_record_is_not_printed_and_a_long_public_key_is_not_dumped() {
    let vector = WalletRecord::vector(
        "Quantum",
        SchemeId::MlDsa44,
        Pubkey::new_from_array([2; 32]),
        vec![9; 1312],
        Authority::Held {
            secret: SecretBytes(vec![0xab; 32]),
            next_leaf: 0,
        },
    );
    let shown = format!("{vector:?}");
    assert!(shown.contains("redacted") && !shown.contains("abab"));
    assert!(shown.contains("PublicBytes(1312 bytes)"));
    assert_eq!(vector.summary(), "Vector wallet · ML-DSA-44");
    assert_eq!(vector.kind.class(), WalletClass::SmartContract);
    assert!(!vector.kind.can_sign());
}

fn multisig() -> WalletRecord {
    let squad = Squad {
        program: SquadsProgram::V4,
        address: Pubkey::new_from_array([4; 32]),
    };
    WalletRecord::squads("Team", squad, Vec::new(), 2)
}

fn approvers(wallet: &WalletRecord) -> (Option<WalletId>, Vec<WalletId>, Option<Pubkey>) {
    match &wallet.kind {
        WalletKind::Squads {
            member_wallet,
            approves_with,
            approval_nonce,
            ..
        } => (*member_wallet, approves_with.clone(), *approval_nonce),
        _ => panic!("a multisig"),
    }
}

#[test]
fn a_multisig_saved_before_combined_approvals_loads_with_none_and_writes_none() {
    let wallet = multisig();
    let saved = serde_json::to_value(&wallet).unwrap();
    assert!(saved["kind"].get("approvesWith").is_none());
    assert!(saved["kind"].get("approvalNonce").is_none());
    // What an earlier version wrote has neither field.
    let loaded: WalletRecord = serde_json::from_value(saved).unwrap();
    assert_eq!(approvers(&loaded), (None, Vec::new(), None));

    let mut set = wallet;
    let other = WalletId::new();
    let nonce = Pubkey::new_from_array([7; 32]);
    set.kind.set_approves_with(vec![other]);
    set.kind.set_approval_nonce(Some(nonce));
    let again: WalletRecord = serde_json::from_value(serde_json::to_value(&set).unwrap()).unwrap();
    assert_eq!(approvers(&again), (None, vec![other], Some(nonce)));
}

#[test]
fn the_wallets_that_approve_together_are_listed_once_and_never_the_acting_member() {
    let mut wallet = multisig();
    let (acting, a, b) = (WalletId::new(), WalletId::new(), WalletId::new());
    wallet.kind.set_member_wallet(Some(acting));
    wallet.kind.set_approves_with(vec![b, acting, a, b]);
    assert_eq!(approvers(&wallet).1, vec![b, a]);

    // A listed wallet that becomes the acting member leaves the list.
    wallet.kind.set_member_wallet(Some(a));
    assert_eq!(approvers(&wallet), (Some(a), vec![b], None));

    // Neither is the signer nonce a multisig's to have.
    let mut plain = multisig();
    plain
        .kind
        .set_signer_nonce(Some(Pubkey::new_from_array([7; 32])));
    assert_eq!(plain.kind.signer_nonce(), None);

    // These settings belong to a multisig only.
    let mut signer = WalletRecord::programmatic("Signer", Pubkey::new_from_array([1; 32]), None);
    let before = signer.clone();
    signer.kind.set_approves_with(vec![a]);
    signer.kind.set_member_wallet(Some(a));
    signer
        .kind
        .set_approval_nonce(Some(Pubkey::new_from_array([7; 32])));
    assert_eq!(signer, before);
}

#[test]
fn an_offline_wallet_keeps_its_nonce_and_path_and_one_from_before_still_loads() {
    let mut cold = WalletRecord::offline("Cold", Pubkey::new_from_array([1; 32]));
    let before = serde_json::to_value(&cold).unwrap();
    assert!(before["kind"].get("durable_nonce").is_none());
    assert!(before["kind"].get("default_path").is_none());
    let loaded: WalletRecord = serde_json::from_value(before).unwrap();
    assert_eq!(loaded, cold);

    cold.kind
        .set_durable_nonce(Some(Pubkey::new_from_array([2; 32])));
    cold.kind.set_default_path(Some(OfflinePath::DurableNonce));
    let saved = serde_json::to_value(&cold).unwrap();
    assert_eq!(saved["kind"]["default_path"], "durableNonce");
    let loaded: WalletRecord = serde_json::from_value(saved).unwrap();
    assert_eq!(loaded, cold);
}

#[test]
fn a_phrase_wallet_without_secrets_keeps_its_key_number_and_not_its_words() {
    let phrase = "legal winner thank year wave sausage worth useful legal winner thank yellow";
    let wallet = WalletRecord::vector_from_phrase(
        "Tree",
        SchemeId::Xmss,
        super::vector::PROGRAM_ID,
        phrase,
        true,
    )
    .unwrap();
    assert_eq!(wallet.vector_phrase().unwrap().words.0, phrase);
    let listed = wallet.without_secrets();
    let kept = listed.vector_phrase().unwrap();
    assert!(kept.words.0.is_empty());
    assert_eq!((kept.index, kept.restored), (0, true));
    assert!(!format!("{wallet:?}").contains("legal"));
    // Stored and read back whole.
    let json = serde_json::to_string(&wallet).unwrap();
    let back: WalletRecord = serde_json::from_str(&json).unwrap();
    assert_eq!(back, wallet);
}

#[test]
fn a_durable_nonce_is_used_on_the_network_it_was_made_on() {
    let nonce = Pubkey::new_from_array([7; 32]);
    let mut wallet = WalletRecord::offline("Cold", Pubkey::new_from_array([3; 32]));

    // A record from before networks were recorded reads, and its nonce is
    // offered wherever the chain has it.
    let mut old = serde_json::to_value(&wallet).unwrap();
    old["kind"]["durable_nonce"] = serde_json::to_value(nonce).unwrap();
    let read: WalletRecord = serde_json::from_value(old).unwrap();
    assert_eq!(read.kind.nonce_network(), None);
    assert_eq!(read.kind.durable_nonce_on("mainnet-beta"), Some(nonce));

    // One made on devnet is used there only, and is stored with it.
    wallet
        .kind
        .set_durable_nonce_on(Some(nonce), Some("devnet".into()));
    assert_eq!(wallet.kind.durable_nonce_on("devnet"), Some(nonce));
    assert_eq!(wallet.kind.durable_nonce_on("mainnet-beta"), None);
    let saved = serde_json::to_value(&wallet).unwrap();
    assert_eq!(saved["kind"]["nonce_network"], "devnet");
    let loaded: WalletRecord = serde_json::from_value(saved).unwrap();
    assert_eq!(loaded, wallet);

    // Clearing it clears its network too.
    wallet
        .kind
        .set_durable_nonce_on(None, Some("devnet".into()));
    assert_eq!(wallet.kind.nonce_network(), None);
}

fn read(members: &[(u8, u8)], threshold: u16, time_lock: u32) -> SquadConfig {
    SquadConfig {
        members: members
            .iter()
            .map(|(n, permissions)| SquadsMember {
                key: Pubkey::new_from_array([*n; 32]),
                permissions: *permissions,
            })
            .collect(),
        threshold,
        time_lock,
        config_authority: None,
        rent_collector: None,
    }
}

fn key(n: u8) -> Pubkey {
    Pubkey::new_from_array([n; 32])
}

#[test]
fn a_reading_of_the_chain_is_kept_and_what_changed_is_told() {
    let mut wallet = multisig();
    let acting = WalletId::new();
    wallet.kind.set_member_wallet(Some(acting));

    // The first reading: nothing to compare with.
    let first = read(&[(1, PERMISSION_ALL), (2, PERMISSION_ALL)], 2, 0);
    let changes = wallet.kind.set_squad_config(&first);
    assert_eq!(
        changes,
        SquadChanges {
            first_read: true,
            ..SquadChanges::default()
        }
    );
    assert_eq!(
        wallet.kind.squad_members(),
        vec![
            (key(1), Some(PERMISSION_ALL)),
            (key(2), Some(PERMISSION_ALL))
        ]
    );
    assert_eq!(wallet.summary(), "Squads v4 · 2 of 2");

    // The same again changes nothing, and leaves the record as it was.
    let before = wallet.clone();
    assert!(wallet.kind.set_squad_config(&first).is_empty());
    assert_eq!(wallet, before);

    // A member left, one joined, one may only vote now, the threshold and
    // time lock moved, and an authority took over.
    let mut later = read(&[(2, PERMISSION_VOTE), (3, PERMISSION_ALL)], 1, 60);
    later.config_authority = Some(key(9));
    let changes = wallet.kind.set_squad_config(&later);
    assert_eq!(
        changes,
        SquadChanges {
            first_read: false,
            added: vec![key(3)],
            removed: vec![key(1)],
            permissions: vec![key(2)],
            threshold: Some((2, 1)),
            time_lock: Some((0, 60)),
            config_authority: Some((None, Some(key(9)))),
            rent_collector: None,
        }
    );
    // Whoever was chosen to act stays chosen.
    assert_eq!(approvers(&wallet).0, Some(acting));
    let saved = serde_json::to_value(&wallet).unwrap();
    assert_eq!(saved["kind"]["time_lock"], 60);
    let loaded: WalletRecord = serde_json::from_value(saved).unwrap();
    assert_eq!(loaded, wallet);
}

#[test]
fn a_multisig_saved_before_the_rest_of_its_config_was_kept_loads_and_is_filled_in_quietly() {
    let mut wallet = multisig();
    if let WalletKind::Squads { members, .. } = &mut wallet.kind {
        *members = vec![key(1), key(2)];
    }
    // What an earlier version wrote: members and threshold only.
    let saved = serde_json::to_value(&wallet).unwrap();
    for absent in [
        "permissions",
        "time_lock",
        "config_authority",
        "rent_collector",
    ] {
        assert!(saved["kind"].get(absent).is_none(), "{absent}");
    }
    let mut loaded: WalletRecord = serde_json::from_value(saved).unwrap();
    assert_eq!(
        loaded.kind.squad_members(),
        vec![(key(1), None), (key(2), None)]
    );

    // Read again: the members and threshold are what they were, so nothing
    // is reported, though the time lock and permissions are new to it.
    let mut now = read(&[(1, PERMISSION_ALL), (2, PERMISSION_VOTE)], 2, 3_600);
    now.rent_collector = Some(key(7));
    assert!(loaded.kind.set_squad_config(&now).is_empty());
    assert_ne!(loaded, wallet, "the record is filled in all the same");
    let WalletKind::Squads {
        time_lock,
        rent_collector,
        ..
    } = &loaded.kind
    else {
        panic!("a multisig");
    };
    assert_eq!((*time_lock, *rent_collector), (3_600, Some(key(7))));

    // Other wallets have no such config.
    let mut cold = WalletRecord::offline("Cold", key(1));
    let before = cold.clone();
    assert!(cold.kind.set_squad_config(&now).is_empty());
    assert_eq!(cold, before);
    assert!(cold.kind.squad_members().is_empty());
}

#[test]
fn a_wallet_of_an_account_names_it_and_a_standalone_one_writes_nothing_new() {
    use super::seeds::SeedSource;
    use crate::ids::SeedId;

    let standalone = WalletRecord::from_keypair_seed("hot", [0xab; 32]);
    assert_eq!(standalone.source, None);
    let saved = serde_json::to_value(&standalone).unwrap();
    assert!(saved.get("source").is_none(), "{saved}");

    let mut made = standalone.clone();
    made.source = Some(SeedSource {
        seed: SeedId([0x22; 16]),
        sub: 1,
        path: None,
    });
    let saved = serde_json::to_value(&made).unwrap();
    assert_eq!(
        saved["source"],
        serde_json::json!({ "seed": "22222222222222222222222222222222", "sub": 1 })
    );
    let loaded: WalletRecord = serde_json::from_value(saved).unwrap();
    assert_eq!(loaded, made);
    assert_eq!(made.without_secrets().source, made.source);
}

#[test]
fn a_key_phrase_with_no_words_writes_none_and_reads_back_empty() {
    let phrase = KeyPhrase {
        words: wallet_vault::SecretString(String::new()),
        index: 3,
        restored: true,
        recovery_spent: Default::default(),
    };
    let saved = serde_json::to_value(&phrase).unwrap();
    assert_eq!(saved, serde_json::json!({ "index": 3, "restored": true }));
    let loaded: KeyPhrase = serde_json::from_value(saved).unwrap();
    assert_eq!(loaded, phrase);
}

/// A phrase written before the vault counted recovery leaves reads as none
/// spent; one that spent some writes them by key number and reads them
/// back.
#[test]
fn recovery_leaves_spent_read_as_none_from_a_phrase_written_before_them() {
    let before: KeyPhrase =
        serde_json::from_value(serde_json::json!({ "index": 3, "restored": true })).unwrap();
    assert!(before.recovery_spent.is_empty());
    assert_eq!(before.recovery_spent_now(), 0);

    let mut phrase = before;
    phrase.set_recovery_spent_now(2);
    phrase.index = 4;
    phrase.set_recovery_spent_now(1);
    phrase.index = 3;
    phrase.set_recovery_spent_now(3);
    let saved = serde_json::to_value(&phrase).unwrap();
    assert_eq!(
        saved,
        serde_json::json!({
            "index": 3,
            "restored": true,
            "recoverySpent": [{ "key": 3, "spent": 3 }, { "key": 4, "spent": 1 }]
        })
    );
    let loaded: KeyPhrase = serde_json::from_value(saved).unwrap();
    assert_eq!(loaded, phrase);
    assert_eq!(loaded.recovery_spent_now(), 3);
}

/// D29: a record written before the refill tick reads with it off, one
/// written with it off does not name it, and one with it on keeps it,
/// with and without its secrets.
#[test]
fn the_refill_tick_reads_as_off_from_a_record_written_before_it() {
    let wallet = WalletRecord::from_keypair_seed("Fees", [7; 32]);
    let json = serde_json::to_string(&wallet).unwrap();
    assert!(!json.contains("refillFees") && !json.contains("refill_fees"));
    let back: WalletRecord = serde_json::from_str(&json).unwrap();
    assert!(!back.refill_fees);

    let mut on = wallet.clone();
    on.refill_fees = true;
    let json = serde_json::to_string(&on).unwrap();
    assert!(json.contains("\"refillFees\":true"));
    let back: WalletRecord = serde_json::from_str(&json).unwrap();
    assert!(back.refill_fees);
    assert!(on.without_secrets().refill_fees);
}

#[test]
fn a_nonce_made_on_a_custom_rpc_before_its_path_was_left_out_is_still_there() {
    let on = |url| crate::Cluster::custom("", url).unwrap().network_key();
    let mut wallet = WalletRecord::offline("Cold", Pubkey::new_from_array([1; 32]));
    let nonce = Pubkey::new_from_array([2; 32]);
    let stored = "custom https://sol.example/v2/SMOKE-KEY";
    wallet
        .kind
        .set_durable_nonce_on(Some(nonce), Some(stored.into()));
    let kind = &wallet.kind;
    assert_eq!(
        kind.durable_nonce_on(&on("https://sol.example/v2/SMOKE-KEY")),
        Some(nonce)
    );
    assert_eq!(
        kind.durable_nonce_on(&on("https://sol.example/v2/OTHER-KEY")),
        None
    );
    // The copy that is not encrypted holds no key of the path.
    let plain = serde_json::to_string(&wallet.without_secrets()).unwrap();
    assert!(!plain.contains("SMOKE-KEY"), "{plain}");
}
