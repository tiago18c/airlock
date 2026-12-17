use super::*;
use crate::idl::builtin::builtin_idl;
use wallet_vault::store::MemoryStore;

fn pk(byte: u8) -> Pubkey {
    Pubkey::new_from_array([byte; 32])
}

fn codama(program: Pubkey, version: &str) -> Vec<u8> {
    format!(
        r#"{{
            "kind": "rootNode",
            "standard": "codama",
            "version": "1.0.0",
            "program": {{
                "kind": "programNode",
                "name": "myProgram",
                "publicKey": "{program}",
                "version": "{version}"
            }},
            "additionalPrograms": []
        }}"#
    )
    .into_bytes()
}

impl IdlStore<MemoryStore, MemoryBodies> {
    /// This catalog, which has nothing stored, on empty storage. The two
    /// share the clients either parses, by the checksum of their file.
    pub(crate) fn with_storage_of_its_own(&self) -> Self {
        Self {
            index_store: MemoryStore::new(),
            bodies: MemoryBodies::new(),
            network: self.network,
            records: self.records.clone(),
            elsewhere: Vec::new(),
            loaded: self.loaded.clone(),
            clients: self.clients.clone(),
            peeked: self.peeked.clone(),
            embedded: self.embedded.clone(),
            borrowed: Mutex::new(None),
            problem: None,
        }
    }
}

fn open() -> IdlStore<MemoryStore, MemoryBodies> {
    IdlStore::open(MemoryStore::new(), MemoryBodies::new())
}

#[test]
fn round_trip_keeps_the_original_bytes() {
    let mut store = open();
    let program = pk(4);
    let bytes = codama(program, "0.1.0");
    let record = store.import(&bytes, None).unwrap();
    assert_eq!(record.spec, IdlSpec::Codama);
    assert_eq!(record.sha256, sha256(&bytes));

    let again = IdlStore::open(store.index_store, store.bodies);
    assert_eq!(again.records().len(), 1);
    assert_eq!(again.body(&program), Some(bytes.as_slice()));
    assert_eq!(again.records()[0].sha256, record.sha256);
}

#[test]
fn replace_keeps_one_record_and_changes_the_checksum() {
    let mut store = open();
    let program = pk(4);
    let first = store.import(&codama(program, "0.1.0"), None).unwrap();
    let second = store.import(&codama(program, "0.2.0"), None).unwrap();
    assert_eq!(store.records().len(), 1);
    assert_ne!(first.sha256, second.sha256);
    assert_eq!(store.records()[0].sha256, second.sha256);
}

#[test]
fn anchor_without_an_address_uses_the_given_program_id() {
    let mut store = open();
    let program = pk(9);
    let bytes = br#"{"name":"tiny","instructions":[]}"#;
    let record = store.import(bytes, Some(program)).unwrap();
    assert_eq!(record.program_id, program);
    assert_eq!(record.spec, IdlSpec::Anchor);
    assert_eq!(record.name, "tiny");
    assert_eq!(store.body(&program), Some(bytes.as_slice()));
}

#[test]
fn corrupt_json_does_not_replace_a_stored_body() {
    let mut store = open();
    let program = pk(4);
    let bytes = codama(program, "0.1.0");
    store.import(&bytes, None).unwrap();
    let err = store.import(b"{", None).unwrap_err();
    assert!(matches!(err, IdlError::NotJson));
    assert_eq!(store.records().len(), 1);
    assert_eq!(store.body(&program), Some(bytes.as_slice()));
}

#[test]
fn bundle_round_trip_and_remove() {
    let mut store = open();
    let program = pk(4);
    store.import(&codama(program, "0.1.0"), None).unwrap();
    let anchor = br#"{"name":"tiny","instructions":[{"name":"ping","accounts":[],"args":[]}]}"#;
    let anchor_id = pk(9);
    store.import(anchor, Some(anchor_id)).unwrap();

    let files = store.export_files().unwrap();
    let borrowed: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let mut restored = open();
    let report = restored.import_bundle(&borrowed).unwrap();
    assert_eq!(report.imported.len(), 2);
    assert!(report.skipped.is_empty());
    assert_eq!(restored.body(&program), store.body(&program));

    let outline = outline_idl(anchor, anchor_id).unwrap();
    assert_eq!(outline.name, "tiny");
    assert_eq!(outline.instructions.len(), 1);
    assert_eq!(outline.instructions[0].name, "ping");

    restored.remove(&program).unwrap();
    assert_eq!(restored.records().len(), 1);
    assert!(restored.body(&program).is_none());
}

#[test]
fn bundle_skips_a_missing_body() {
    let mut source = open();
    let program = pk(4);
    source.import(&codama(program, "0.1.0"), None).unwrap();
    let mut files = source.export_files().unwrap();
    files.retain(|(name, _)| name == "index.json");
    let borrowed: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let mut store = open();
    let report = store.import_bundle(&borrowed).unwrap();
    assert!(report.imported.is_empty());
    assert_eq!(report.skipped.len(), 1);
    assert!(store.records().is_empty());
}

#[test]
fn check_compares_bytes_and_leaves_the_body_alone() {
    let mut store = open();
    let program = pk(4);
    let bytes = codama(program, "0.1.0");
    store.import(&bytes, None).unwrap();

    let same = store.record_check(&program, &bytes).unwrap();
    assert!(same.same);
    assert_eq!(same.remote_sha256, Some(sha256(&bytes)));
    assert_eq!(store.body(&program), Some(bytes.as_slice()));

    let other = codama(program, "9.9.9");
    let differs = store.record_check(&program, &other).unwrap();
    assert!(!differs.same);
    assert_eq!(store.body(&program), Some(bytes.as_slice()));
    assert_eq!(store.records()[0].sha256, sha256(&bytes));
}

#[test]
fn anchor_account_inflates_to_the_json() {
    let json = br#"{"name":"tiny","instructions":[]}"#;
    let mut compressed = Vec::new();
    {
        let mut encoder =
            flate2::write::ZlibEncoder::new(&mut compressed, flate2::Compression::default());
        std::io::Write::write_all(&mut encoder, json).unwrap();
        encoder.finish().unwrap();
    }
    let mut data = anchor_idl_discriminator().to_vec();
    data.extend_from_slice(&[7u8; 32]);
    data.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    data.extend_from_slice(&compressed);
    assert_eq!(idl_bytes_from_anchor_account(&data).unwrap(), json);

    data[0] ^= 0xff;
    assert!(idl_bytes_from_anchor_account(&data).is_err());
    let program = pk(3);
    let address = anchor_idl_address(&program).unwrap();
    assert_ne!(address, program);
}

#[test]
fn the_account_bytes_built_for_a_test_chain_read_back_as_the_json() {
    let json = br#"{"name":"tiny","instructions":[]}"#;
    let anchor = anchor_idl_account_data(json);
    assert_eq!(idl_bytes_from_anchor_account(&anchor).unwrap(), json);
    let metadata = program_metadata_account_data(json);
    assert_eq!(idl_bytes_from_program_metadata(&metadata).unwrap(), json);
    // Neither layout reads as the other.
    assert!(idl_bytes_from_anchor_account(&metadata).is_err());
    assert!(idl_bytes_from_program_metadata(&anchor).is_err());
}

#[test]
fn jupiter_anchor_idl_address_is_the_deployed_account() {
    let program = Pubkey::from_str("JUP6LkbZbjS1jKKwapdHNy74zcZ3tLUZoi5QNyVTaV4").unwrap();
    let expected = Pubkey::from_str("C88XWfp26heEmDkmfSzeXP7Fd7GQJ2j9dDTUsyiZbUTa").unwrap();
    assert_eq!(anchor_idl_address(&program).unwrap(), expected);
}

#[test]
fn an_import_replaces_an_embedded_idl_and_removing_it_brings_it_back() {
    let system = crate::ids::SYSTEM_PROGRAM_ID;
    let index = MemoryStore::new();
    let mut store = IdlStore::open(index, MemoryBodies::new()).with_builtins();
    assert_eq!(files(&store), builtins_on(IdlNetwork::Devnet));
    let embedded = store
        .records()
        .iter()
        .find(|r| r.program_id == system)
        .unwrap()
        .clone();
    assert_eq!(embedded.origin, IdlOrigin::Builtin);
    assert!(store.program_client(&system).is_some());

    // Embedded IDLs are neither exported nor removable.
    assert_eq!(store.export_files().unwrap().len(), 1);
    assert!(matches!(store.remove(&system), Err(IdlError::Builtin(_))));

    // The same file with different whitespace is a different, newer import.
    let newer = format!(
        "{}
",
        builtin_idl(IdlNetwork::Devnet, &system).unwrap().json
    );
    let imported = store.import(newer.as_bytes(), None).unwrap();
    assert_eq!(imported.origin, IdlOrigin::File);
    assert_ne!(imported.sha256, embedded.sha256);
    assert_eq!(files(&store), builtins_on(IdlNetwork::Devnet));
    assert_eq!(store.export_files().unwrap().len(), 2);

    store.remove(&system).unwrap();
    let back = store
        .records()
        .iter()
        .find(|r| r.program_id == system)
        .unwrap();
    assert_eq!(back, &embedded);
    assert_eq!(
        store.body(&system).unwrap(),
        builtin_idl(IdlNetwork::Devnet, &system)
            .unwrap()
            .json
            .as_bytes()
    );
}

#[test]
fn an_idl_that_inflates_past_the_limit_is_refused() {
    let mut compressed = Vec::new();
    {
        let mut encoder =
            flate2::write::ZlibEncoder::new(&mut compressed, flate2::Compression::best());
        let zeros = vec![0u8; 1 << 20];
        for _ in 0..8 {
            std::io::Write::write_all(&mut encoder, &zeros).unwrap();
        }
        encoder.finish().unwrap();
    }
    assert!(compressed.len() < 100_000);
    let mut data = anchor_idl_discriminator().to_vec();
    data.extend_from_slice(&[0u8; 32]);
    data.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    data.extend_from_slice(&compressed);
    let err = idl_bytes_from_anchor_account(&data).unwrap_err();
    assert!(err.to_string().contains("larger than 2 MB"), "{err}");
}

#[test]
fn internal_idl_discriminator_inflates() {
    let json = br#"{"name":"tiny","instructions":[]}"#;
    let mut compressed = Vec::new();
    {
        let mut encoder =
            flate2::write::ZlibEncoder::new(&mut compressed, flate2::Compression::default());
        std::io::Write::write_all(&mut encoder, json).unwrap();
        encoder.finish().unwrap();
    }
    let mut data = internal_idl_discriminator().to_vec();
    data.extend_from_slice(&[7u8; 32]);
    data.extend_from_slice(&(compressed.len() as u32).to_le_bytes());
    data.extend_from_slice(&compressed);
    assert_eq!(idl_bytes_from_anchor_account(&data).unwrap(), json);
    assert_eq!(
        internal_idl_discriminator(),
        [0x18, 0x46, 0x62, 0xbf, 0x3a, 0x90, 0x7b, 0x9e]
    );
}

#[test]
fn program_metadata_inflates_inline_zlib_utf8() {
    let json = br#"{"name":"tiny","instructions":[]}"#;
    let mut compressed = Vec::new();
    {
        let mut encoder =
            flate2::write::ZlibEncoder::new(&mut compressed, flate2::Compression::default());
        std::io::Write::write_all(&mut encoder, json).unwrap();
        encoder.finish().unwrap();
    }
    let mut data = vec![0u8; 96];
    data[0] = 2;
    data[83] = 1;
    data[84] = 2;
    data[87..91].copy_from_slice(&(compressed.len() as u32).to_le_bytes());
    data.extend_from_slice(&compressed);
    assert_eq!(idl_bytes_from_program_metadata(&data).unwrap(), json);

    data[86] = 1;
    assert!(idl_bytes_from_program_metadata(&data).is_err());
    let program = pk(9);
    let pda = program_metadata_idl_address(&program).unwrap();
    assert_ne!(pda, program);
    assert_ne!(pda, anchor_idl_address(&program).unwrap());
}

#[test]
fn file_program_id_must_match_the_one_given() {
    let mut store = open();
    let err = store
        .import(&codama(pk(4), "0.1.0"), Some(pk(5)))
        .unwrap_err();
    assert!(matches!(err, IdlError::ProgramIdMismatch { .. }));
    assert!(store.records().is_empty());
}

/// A Codama file for `program` carrying `extras` in `additionalPrograms`, each
/// with that many instructions.
fn with_additional(program: Pubkey, extras: &[(Pubkey, &str, usize)]) -> Vec<u8> {
    let instruction = |index: usize| {
        serde_json::json!({
            "kind": "instructionNode",
            "name": format!("ix{index}"),
            "accounts": [],
            "arguments": [],
        })
    };
    let additional: Vec<serde_json::Value> = extras
        .iter()
        .map(|(id, name, instructions)| {
            serde_json::json!({
                "kind": "programNode",
                "name": name,
                "publicKey": id.to_string(),
                "version": "1.0.0",
                "instructions": (0..*instructions).map(instruction).collect::<Vec<_>>(),
            })
        })
        .collect();
    serde_json::to_vec(&serde_json::json!({
        "kind": "rootNode",
        "standard": "codama",
        "version": "1.0.0",
        "program": {
            "kind": "programNode",
            "name": format!("host{}", program.to_bytes()[0]),
            "publicKey": program.to_string(),
            "version": "1.0.0",
        },
        "additionalPrograms": additional,
    }))
    .unwrap()
}

fn record(store: &IdlStore<MemoryStore, MemoryBodies>, program_id: Pubkey) -> Option<IdlRecord> {
    store
        .records()
        .iter()
        .find(|record| record.program_id == program_id)
        .cloned()
}

#[test]
fn an_additional_program_is_read_from_its_host_and_goes_with_it() {
    let mut store = open();
    let host = store
        .import(&with_additional(pk(1), &[(pk(2), "extra", 1)]), None)
        .unwrap();
    let extra = record(&store, pk(2)).unwrap();
    assert_eq!(extra.name, "extra");
    assert_eq!(extra.host, Some(pk(1)));
    assert_eq!(extra.sha256, host.sha256);
    assert_eq!(extra.origin, IdlOrigin::File);
    assert_eq!(store.body(&pk(2)), store.body(&pk(1)));
    let client = store.program_client(&pk(2)).unwrap();
    assert_eq!(client.program_address(), pk(2));
    assert_eq!(client.instruction_names(), vec!["ix0"]);
    assert_eq!(store.outline(&pk(2)).unwrap().name, "extra");

    // Neither stored nor exported, and found again when the store is opened.
    assert_eq!(store.export_files().unwrap().len(), 2);
    assert!(matches!(
        store.remove(&pk(2)),
        Err(IdlError::Companion { .. })
    ));
    let mut store = IdlStore::open(store.index_store, store.bodies);
    assert_eq!(record(&store, pk(2)), Some(extra));

    store.remove(&pk(1)).unwrap();
    assert!(store.records().is_empty());
    assert!(store.program_client(&pk(2)).is_none());
}

#[test]
fn a_file_of_its_own_wins_over_an_additional_program() {
    let mut store = open();
    store
        .import(&with_additional(pk(1), &[(pk(2), "extra", 3)]), None)
        .unwrap();
    let own = store.import(&codama(pk(2), "0.2.0"), None).unwrap();
    assert_eq!(record(&store, pk(2)), Some(own));
    assert!(store
        .program_client(&pk(2))
        .unwrap()
        .instruction_names()
        .is_empty());

    store.remove(&pk(2)).unwrap();
    assert_eq!(record(&store, pk(2)).unwrap().host, Some(pk(1)));
    assert_eq!(
        store
            .program_client(&pk(2))
            .unwrap()
            .instruction_names()
            .len(),
        3
    );
}

#[test]
fn the_fullest_entry_wins_when_several_files_carry_a_program() {
    let mut store = open();
    store
        .import(&with_additional(pk(1), &[(pk(3), "short", 1)]), None)
        .unwrap();
    store
        .import(&with_additional(pk(2), &[(pk(3), "full", 2)]), None)
        .unwrap();
    assert_eq!(record(&store, pk(3)).unwrap().host, Some(pk(2)));
    assert_eq!(
        store
            .program_client(&pk(3))
            .unwrap()
            .instruction_names()
            .len(),
        2
    );

    // The fuller one is replaced by a shorter one: the other file wins now.
    store
        .import(&with_additional(pk(2), &[(pk(3), "full", 0)]), None)
        .unwrap();
    assert_eq!(record(&store, pk(3)).unwrap().host, Some(pk(1)));
    assert_eq!(
        store
            .program_client(&pk(3))
            .unwrap()
            .instruction_names()
            .len(),
        1
    );
}

/// Whoever controls a program writes its on-chain IDL, and controls no other
/// program: what that file says of another one is not taken, so its author
/// cannot word the Vote program's instructions.
#[test]
fn an_idl_read_from_the_chain_carries_no_other_program() {
    for origin in [IdlOrigin::ProgramMetadata, IdlOrigin::Anchor] {
        let mut store = open();
        let bytes = with_additional(pk(1), &[(pk(2), "extra", 3)]);
        store.import_with_origin(&bytes, None, origin).unwrap();
        assert!(record(&store, pk(1)).is_some());
        assert_eq!(record(&store, pk(2)), None, "{origin:?}");
        assert!(store.program_client(&pk(2)).is_none());
        assert!(store.body(&pk(2)).is_none());

        // Opened again from what was stored, it still carries nothing.
        let store = IdlStore::open(store.index_store, store.bodies);
        assert_eq!(record(&store, pk(2)), None, "{origin:?}");

        // The same file, imported by the person, does.
        let mut store = open();
        store.import(&bytes, None).unwrap();
        assert_eq!(record(&store, pk(2)).unwrap().host, Some(pk(1)));
    }
}

/// The associated-token program is read from the Token IDL that ships, and
/// no other file takes it by saying more: not one read from the chain, and
/// not one the person imported for another program.
#[test]
fn a_program_a_shipped_file_carries_is_not_taken_by_a_fuller_file() {
    let ata = crate::ids::ASSOCIATED_TOKEN_PROGRAM_ID;
    let fuller = with_additional(pk(1), &[(ata, "associatedToken", 5_000)]);
    for origin in [
        IdlOrigin::ProgramMetadata,
        IdlOrigin::Anchor,
        IdlOrigin::File,
    ] {
        let mut store = open().with_builtins();
        let shipped = record(&store, ata).unwrap();
        assert_eq!(shipped.host, Some(crate::ids::TOKEN_PROGRAM_ID));
        store.import_with_origin(&fuller, None, origin).unwrap();
        assert_eq!(record(&store, ata), Some(shipped), "{origin:?}");
        assert_ne!(
            store
                .program_client(&ata)
                .unwrap()
                .instruction_names()
                .len(),
            5_000
        );
    }

    // Its own file, imported, is still its own.
    let mut store = open().with_builtins();
    let own = store.import(&codama(ata, "9.9.9"), None).unwrap();
    assert_eq!(record(&store, ata), Some(own));
}

/// Someone met a program before the app shipped an IDL for it, so its
/// on-chain IDL is cached. The version that ships one reads the shipped file
/// from then on, and the cached copy is gone from what is stored. A file the
/// person imported is theirs and stays.
#[test]
fn a_shipped_idl_takes_its_slot_from_a_copy_cached_from_the_chain() {
    let program = crate::fixtures::REALMS_GOVERNANCE_PROGRAM_ID;
    let shipped = crate::idl::pack::shipped_idls;
    for origin in [IdlOrigin::ProgramMetadata, IdlOrigin::Anchor] {
        // Before the pack held it: read from the chain and stored.
        let mut store = open().with_builtins();
        store
            .import_with_origin(&codama(program, "0.0.1"), None, origin)
            .unwrap();
        assert_eq!(record(&store, program).unwrap().origin, origin);

        // The app is updated: the same stored files, and a pack that has it.
        let mut store = IdlStore::open(store.index_store, store.bodies).with_builtins();
        assert_eq!(record(&store, program).unwrap().origin, origin);
        assert!(store.add_embedded(shipped()).is_empty());
        let now = record(&store, program).unwrap();
        assert_eq!(now.origin, IdlOrigin::Builtin, "{origin:?}");
        assert!(!store
            .program_client(&program)
            .unwrap()
            .instruction_names()
            .is_empty());

        // And it stays so when the app is opened again: nothing is stored
        // for the program any more.
        let mut store = IdlStore::open(store.index_store, store.bodies).with_builtins();
        assert_eq!(record(&store, program), None);
        store.add_embedded(shipped());
        assert_eq!(record(&store, program), Some(now));
    }

    // An imported file is the person's choice, and keeps the slot.
    let mut store = open().with_builtins();
    let own = store.import(&codama(program, "0.0.1"), None).unwrap();
    store.add_embedded(shipped());
    assert_eq!(record(&store, program), Some(own));
}

#[test]
fn checking_an_additional_program_checks_its_host() {
    let mut store = open();
    let bytes = with_additional(pk(1), &[(pk(2), "extra", 1)]);
    store.import(&bytes, None).unwrap();
    let check = store.record_check(&pk(2), &bytes).unwrap();
    assert!(check.same);
    assert_eq!(record(&store, pk(1)).unwrap().check, Some(check.clone()));
    assert_eq!(record(&store, pk(2)).unwrap().check, Some(check));
}

/// Token and Token-2022 carry the same associated-token program, apart from
/// the token program default. Neither is fuller, so Token, listed first in
/// [`BUILTIN_IDLS`], is the one read.
#[test]
fn the_associated_token_program_is_read_from_the_token_idl() {
    let entry = |program_id: &Pubkey| {
        let json = builtin_idl(IdlNetwork::Devnet, program_id).unwrap().json;
        let value: serde_json::Value = serde_json::from_str(json).unwrap();
        value["additionalPrograms"][0].clone()
    };
    let token = entry(&crate::ids::TOKEN_PROGRAM_ID);
    let token_2022 = entry(&crate::ids::TOKEN_2022_PROGRAM_ID);
    assert_eq!(token["publicKey"], token_2022["publicKey"]);
    assert_eq!(
        companions::completeness(&token),
        companions::completeness(&token_2022)
    );

    let store = open().with_builtins();
    let ata = record(&store, crate::ids::ASSOCIATED_TOKEN_PROGRAM_ID).unwrap();
    assert_eq!(ata.name, "associatedToken");
    assert_eq!(ata.host, Some(crate::ids::TOKEN_PROGRAM_ID));
    assert_eq!(ata.origin, IdlOrigin::Builtin);
    // Embedded files and the programs they carry are still not exported.
    assert_eq!(store.export_files().unwrap().len(), 1);
}

#[test]
fn each_network_reads_the_embedded_files_of_the_programs_that_run_there() {
    use crate::fixtures::{
        shipped_catalog, ORCA_WHIRLPOOL_PROGRAM_ID, RAYDIUM_CLMM_MAINNET_PROGRAM_ID,
        RAYDIUM_CLMM_PROGRAM_ID, REALMS_GOVERNANCE_PROGRAM_ID,
    };
    let mut store = shipped_catalog(IdlNetwork::Devnet);
    let has = |store: &IdlStore<MemoryStore, MemoryBodies>, id| record(store, id).is_some();
    assert!(has(&store, RAYDIUM_CLMM_PROGRAM_ID));
    assert!(!has(&store, RAYDIUM_CLMM_MAINNET_PROGRAM_ID));
    assert!(has(&store, ORCA_WHIRLPOOL_PROGRAM_ID));
    assert!(has(&store, REALMS_GOVERNANCE_PROGRAM_ID));
    assert!(has(&store, crate::idl::builtin::ED25519_SIGNER_PROGRAM_ID));

    store.set_network(IdlNetwork::Mainnet);
    assert_eq!(store.network(), IdlNetwork::Mainnet);
    assert!(!has(&store, RAYDIUM_CLMM_PROGRAM_ID));
    assert!(has(&store, RAYDIUM_CLMM_MAINNET_PROGRAM_ID));
    assert!(has(&store, ORCA_WHIRLPOOL_PROGRAM_ID));
    assert!(has(&store, REALMS_GOVERNANCE_PROGRAM_ID));
    assert!(!has(&store, crate::idl::builtin::ED25519_SIGNER_PROGRAM_ID));
    assert!(has(&store, crate::ids::ASSOCIATED_TOKEN_PROGRAM_ID));
    assert!(store
        .program_client(&RAYDIUM_CLMM_MAINNET_PROGRAM_ID)
        .is_some());

    store.set_network(IdlNetwork::Localnet);
    assert!(has(&store, crate::ids::SYSTEM_PROGRAM_ID));
    assert!(!has(&store, ORCA_WHIRLPOOL_PROGRAM_ID));
    assert!(!has(&store, REALMS_GOVERNANCE_PROGRAM_ID));
}

#[test]
fn an_import_is_kept_for_the_network_it_was_made_on() {
    let program = pk(4);
    let on_devnet = codama(program, "0.1.0");
    let on_mainnet = codama(program, "0.2.0");
    let mut store = open();
    store.import(&on_devnet, None).unwrap();

    store.set_network(IdlNetwork::Mainnet);
    assert!(record(&store, program).is_none());
    assert!(store.program_client(&program).is_none());
    store.import(&on_mainnet, None).unwrap();
    assert_eq!(store.body(&program), Some(on_mainnet.as_slice()));

    // Each network keeps its own file across a restart.
    let mut store = IdlStore::open_on(store.index_store, store.bodies, IdlNetwork::Mainnet);
    assert_eq!(store.body(&program), Some(on_mainnet.as_slice()));
    store.set_network(IdlNetwork::Devnet);
    assert_eq!(store.body(&program), Some(on_devnet.as_slice()));

    // Removing one leaves the other.
    store.remove(&program).unwrap();
    store.set_network(IdlNetwork::Mainnet);
    assert_eq!(store.body(&program), Some(on_mainnet.as_slice()));
}

#[test]
fn an_import_for_another_network_is_stored_without_showing() {
    let mut store = open();
    let bytes = codama(pk(4), "0.1.0");
    let saved = store.import_for(IdlNetwork::Mainnet, &bytes, None).unwrap();
    assert_eq!(saved.program_id, pk(4));
    assert!(record(&store, pk(4)).is_none());
    store.set_network(IdlNetwork::Mainnet);
    assert_eq!(store.body(&pk(4)), Some(bytes.as_slice()));
}

#[test]
fn an_index_from_before_networks_moves_under_the_network_in_use() {
    let program = pk(4);
    let bytes = codama(program, "0.1.0");
    let legacy = format!(
        r#"{{"records":[{{"programId":"{program}","name":"myProgram","sha256":"{}","spec":"codama","origin":"programMetadata"}}]}}"#,
        hex::encode(sha256(&bytes))
    );
    let index = MemoryStore::new();
    index.save(legacy.as_bytes()).unwrap();
    let bodies = MemoryBodies::new();
    bodies
        .inner
        .lock()
        .unwrap()
        .insert(program.to_string(), bytes.clone());

    let store = IdlStore::open_on(index, bodies, IdlNetwork::Mainnet);
    assert_eq!(store.body(&program), Some(bytes.as_slice()));
    assert_eq!(
        record(&store, program).unwrap().origin,
        IdlOrigin::ProgramMetadata
    );
    assert_eq!(
        store.bodies.load(IdlNetwork::Mainnet, &program).unwrap(),
        Some(bytes.clone())
    );
    assert_eq!(store.bodies.load_unscoped(&program).unwrap(), None);
    let written: serde_json::Value =
        serde_json::from_slice(&store.index_store.load().unwrap().unwrap()).unwrap();
    assert_eq!(written["records"][0]["network"], "mainnet");

    let mut store = IdlStore::open(store.index_store, store.bodies);
    assert!(record(&store, program).is_none());
    store.set_network(IdlNetwork::Mainnet);
    assert_eq!(store.body(&program), Some(bytes.as_slice()));
}

/// The chain publishes C2, the file was made from C2 and is C1: the file is
/// current, and says so, though the bytes differ.
#[test]
fn a_check_that_finds_what_the_file_was_made_from_says_it_is_current() {
    let mut store = open();
    let ours = codama(pk(1), "0.1.0");
    let theirs = br#"{"name":"theirs","instructions":[]}"#;
    store.import(&ours, None).unwrap();
    store.records[0].source = Some(IdlChainSource {
        network: IdlNetwork::Devnet,
        account: IdlOrigin::ProgramMetadata,
        sha256: sha256(theirs),
    });
    assert_eq!(
        store.records[0].compared_account(),
        IdlOrigin::ProgramMetadata
    );

    let check = store.record_check(&pk(1), theirs).unwrap();
    assert!(!check.same && check.source && check.current());
    assert_eq!(store.body(&pk(1)), Some(ours.as_slice()));

    let check = store.record_check(&pk(1), b"{}").unwrap();
    assert!(!check.same && !check.source && !check.current());
    let check = store.record_check(&pk(1), &ours).unwrap();
    assert!(check.same && !check.source && check.current());
}

#[test]
fn embedded_files_made_from_the_chain_carry_their_source() {
    let store = crate::fixtures::shipped_catalog(IdlNetwork::Devnet);
    let clmm = record(&store, crate::fixtures::RAYDIUM_CLMM_PROGRAM_ID).unwrap();
    let source = clmm.source.unwrap();
    assert_eq!(source.account, IdlOrigin::ProgramMetadata);
    assert_ne!(source.sha256, clmm.sha256);
    assert_eq!(clmm.compared_account(), IdlOrigin::ProgramMetadata);
    // A file taken from a repository has no on-chain source.
    let system = record(&store, crate::ids::SYSTEM_PROGRAM_ID).unwrap();
    assert_eq!(system.source, None);
    assert_eq!(system.compared_account(), IdlOrigin::Anchor);
    // The companions of a file share its source, as they share its checks.
    let token = record(&store, crate::ids::TOKEN_PROGRAM_ID).unwrap();
    let ata = record(&store, crate::ids::ASSOCIATED_TOKEN_PROGRAM_ID).unwrap();
    assert_eq!(ata.source, token.source);
}

#[test]
fn a_bundle_carries_every_network() {
    let mut store = open();
    let on_devnet = codama(pk(4), "0.1.0");
    let on_mainnet = codama(pk(4), "0.2.0");
    store.import(&on_devnet, None).unwrap();
    store
        .import_for(IdlNetwork::Mainnet, &on_mainnet, None)
        .unwrap();
    let files = store.export_files().unwrap();
    let names: Vec<&str> = files.iter().map(|(name, _)| name.as_str()).collect();
    assert_eq!(names[0], "index.json");
    assert!(names.contains(&format!("devnet.{}.json", pk(4)).as_str()));
    assert!(names.contains(&format!("mainnet.{}.json", pk(4)).as_str()));

    let borrowed: Vec<(&str, &[u8])> = files
        .iter()
        .map(|(name, bytes)| (name.as_str(), bytes.as_slice()))
        .collect();
    let mut other = open();
    let report = other.import_bundle(&borrowed).unwrap();
    assert_eq!(report.imported.len(), 2, "{:?}", report.skipped);
    assert_eq!(other.body(&pk(4)), Some(on_devnet.as_slice()));
    other.set_network(IdlNetwork::Mainnet);
    assert_eq!(other.body(&pk(4)), Some(on_mainnet.as_slice()));
}

#[test]
fn a_bundle_from_before_networks_is_imported_for_the_network_shown() {
    let bytes = codama(pk(4), "0.1.0");
    let index = format!(
        r#"{{"records":[{{"programId":"{}","name":"myProgram","sha256":"{}","spec":"codama","origin":"file"}}]}}"#,
        pk(4),
        hex::encode(sha256(&bytes))
    );
    let name = format!("{}.json", pk(4));
    let mut store = open();
    store.set_network(IdlNetwork::Mainnet);
    let report = store
        .import_bundle(&[("index.json", index.as_bytes()), (&name, &bytes)])
        .unwrap();
    assert_eq!(report.imported.len(), 1, "{:?}", report.skipped);
    assert_eq!(store.body(&pk(4)), Some(bytes.as_slice()));
}

/// Records with a file of their own.
fn files(store: &IdlStore<MemoryStore, MemoryBodies>) -> usize {
    store
        .records()
        .iter()
        .filter(|record| record.host.is_none())
        .count()
}

fn builtins_on(network: IdlNetwork) -> usize {
    BUILTIN_IDLS
        .iter()
        .filter(|idl| idl.runs_on(network))
        .count()
}

/// The IDL pack cannot take a program's slot from the core on a network the
/// core already covers.
#[test]
fn an_embedded_idl_that_claims_a_core_program_is_refused() {
    let mut store = open().with_builtins();
    let system = crate::ids::SYSTEM_PROGRAM_ID;
    let impostor = crate::idl::builtin::EmbeddedIdl {
        program_id: system,
        name: "notSystem".into(),
        json: std::sync::Arc::from(codama(system, "9.9.9")),
        networks: vec![IdlNetwork::Devnet],
        source: crate::idl::builtin::IdlSource::Hand,
        changes: String::new(),
    };
    let elsewhere = crate::idl::builtin::EmbeddedIdl {
        program_id: pk(7),
        name: "myProgram".into(),
        json: std::sync::Arc::from(codama(pk(7), "0.1.0")),
        networks: vec![IdlNetwork::Devnet],
        source: crate::idl::builtin::IdlSource::Hand,
        changes: "made up".into(),
    };
    let refused = store.add_embedded(vec![impostor, elsewhere]);
    assert_eq!(refused, vec!["notSystem".to_string()]);
    assert_eq!(record(&store, system).unwrap().name, "system");
    let added = record(&store, pk(7)).unwrap();
    assert_eq!(added.origin, IdlOrigin::Builtin);
    assert_eq!(store.embedded(&pk(7)).unwrap().changes, "made up");
    assert!(store.remove(&pk(7)).is_err());
    store.set_network(IdlNetwork::Mainnet);
    assert!(record(&store, pk(7)).is_none());
}

fn numbered(n: u32) -> Pubkey {
    let mut bytes = [7u8; 32];
    bytes[..4].copy_from_slice(&n.to_le_bytes());
    Pubkey::new_from_array(bytes)
}

#[test]
fn a_view_reads_what_the_catalog_reads_and_can_go_to_another_thread() {
    fn sends<T: Send + Sync + 'static>(_: &T) {}
    let mut store = open();
    let program = pk(4);
    store.import(&codama(program, "0.1.0"), None).unwrap();

    let view = store.view();
    sends(&view);
    assert_eq!(view.records(), store.records());
    let from_view = std::thread::spawn(move || view.program_client(&program).unwrap())
        .join()
        .unwrap();
    // What it parsed is there for the catalog.
    let from_store = store.program_client(&program).unwrap();
    assert!(Arc::ptr_eq(&from_view, &from_store));
    assert!(NoIdls.records().is_empty());
    assert!(NoIdls.program_client(&program).is_none());
}

#[test]
fn a_view_made_before_a_change_cannot_put_the_old_idl_back() {
    let mut store = open();
    let program = pk(4);
    store.import(&codama(program, "0.1.0"), None).unwrap();
    let late = store.view();

    store.import(&codama(program, "0.2.0"), None).unwrap();
    // It reads what it was made with, and leaves that in the shared cache.
    let old = late.program_client(&program).unwrap();
    assert_eq!(
        old.root().program.version.as_str(),
        "0.1.0",
        "a view keeps what it was made with"
    );
    let new = store.program_client(&program).unwrap();
    assert_eq!(new.root().program.version.as_str(), "0.2.0");
}

#[test]
fn a_view_is_not_changed_by_what_comes_after_it() {
    let mut store = open();
    let view = store.view();
    store.import(&codama(pk(4), "0.1.0"), None).unwrap();
    assert!(view.records().is_empty());
    assert!(view.program_client(&pk(4)).is_none());
}

#[test]
fn inspecting_and_storing_is_importing_and_is_not_read_twice() {
    let program = pk(4);
    let bytes = codama(program, "0.1.0");
    let inspected = inspect_idl(&bytes, None).unwrap();
    let parsed = inspected.client.clone();

    let mut store = open();
    let record = store
        .import_inspected(&bytes, inspected, IdlOrigin::Anchor)
        .unwrap();
    assert_eq!(record.program_id, program);
    assert_eq!(record.origin, IdlOrigin::Anchor);
    assert_eq!(store.body(&program), Some(bytes.as_slice()));
    assert!(Arc::ptr_eq(
        &store.program_client(&program).unwrap(),
        &parsed
    ));

    // What is not an IDL is told before there is anything to store.
    assert!(inspect_idl(b"not json", None).is_err());
    assert!(inspect_idl(&bytes, Some(pk(5))).is_err());

    let again = IdlStore::open(store.index_store, store.bodies);
    assert_eq!(again.records().len(), 1);
    assert_eq!(again.body(&program), Some(bytes.as_slice()));
}

#[test]
fn what_is_read_from_the_chain_is_a_cache_and_the_oldest_goes_first() {
    let mut store = open();
    let read = |store: &mut IdlStore<MemoryStore, MemoryBodies>, n: u32| {
        let program = numbered(n);
        store
            .import_with_origin(&codama(program, "0.1.0"), None, IdlOrigin::ProgramMetadata)
            .unwrap();
        program
    };
    // A file the user imported, older than all of them.
    let imported = pk(200);
    store.import(&codama(imported, "0.1.0"), None).unwrap();

    let first = read(&mut store, 0);
    for n in 1..MAX_READ_FROM_CHAIN as u32 {
        read(&mut store, n);
    }
    assert!(store.body(&first).is_some());
    assert_eq!(store.records().len(), MAX_READ_FROM_CHAIN + 1);

    // One more, and the oldest read goes, and only that.
    let last = read(&mut store, MAX_READ_FROM_CHAIN as u32);
    assert!(store.body(&first).is_none());
    assert!(store.body(&numbered(1)).is_some());
    assert!(store.body(&last).is_some());
    assert!(store.body(&imported).is_some());
    assert_eq!(store.records().len(), MAX_READ_FROM_CHAIN + 1);

    // Read again, it is the newest.
    let again = read(&mut store, 1);
    assert_eq!(again, numbered(1));
    read(&mut store, 1000);
    assert!(store.body(&numbered(1)).is_some());
    assert!(store.body(&numbered(2)).is_none());

    // What was let go is gone from the file, and the rest stays after a restart.
    let reopened = IdlStore::open(store.index_store, store.bodies);
    assert!(reopened.body(&first).is_none());
    assert!(reopened.body(&imported).is_some());
    assert_eq!(reopened.records().len(), MAX_READ_FROM_CHAIN + 1);
}

#[test]
fn what_is_read_from_the_chain_is_held_to_a_size_as_well() {
    let mut store = open();
    let big = |program: Pubkey| -> Vec<u8> {
        let text = String::from_utf8(codama(program, "0.1.0")).unwrap();
        let padding = " ".repeat(MAX_READ_FROM_CHAIN_BYTES / 4);
        format!("{text}{padding}").into_bytes()
    };
    let (a, b, c, d) = (pk(1), pk(2), pk(3), pk(4));
    for program in [a, b, c] {
        store
            .import_with_origin(&big(program), None, IdlOrigin::Anchor)
            .unwrap();
    }
    assert!(store.body(&a).is_some());
    store
        .import_with_origin(&big(d), None, IdlOrigin::Anchor)
        .unwrap();
    assert!(store.body(&a).is_none());
    assert!(store.body(&d).is_some());
}

#[test]
fn a_file_of_its_own_is_never_let_go_however_many_there_are() {
    let mut store = open();
    for n in 0..MAX_READ_FROM_CHAIN as u32 + 5 {
        store.import(&codama(numbered(n), "0.1.0"), None).unwrap();
    }
    assert_eq!(store.records().len(), MAX_READ_FROM_CHAIN + 5);
}

#[test]
fn a_record_from_before_turns_were_kept_reads_as_the_oldest() {
    let record: IdlRecord = serde_json::from_value(serde_json::json!({
        "programId": pk(1).to_string(),
        "name": "old",
        "sha256": hex::encode([1u8; 32]),
        "spec": "codama",
        "origin": "anchor",
    }))
    .unwrap();
    assert_eq!(record.read_turn, 0);
    let written = serde_json::to_value(&record).unwrap();
    assert!(written.get("readTurn").is_none());
}

#[test]
fn a_one_byte_number_has_no_byte_order() {
    let number = |format: &str| serde_json::json!({ "kind": "numberTypeNode", "format": format, "endian": "le" });
    assert_eq!(outline::type_text(&number("u8")), "u8");
    assert_eq!(outline::type_text(&number("i8")), "i8");
    assert_eq!(outline::type_text(&number("u64")), "u64 le");
}

#[test]
fn an_omitted_default_is_a_fixed_argument_with_its_value() {
    let arg = |extra: serde_json::Value| {
        let mut node = serde_json::json!({
            "kind": "instructionArgumentNode",
            "name": "discriminator",
            "type": { "kind": "numberTypeNode", "format": "u8", "endian": "le" },
        });
        node.as_object_mut()
            .unwrap()
            .extend(extra.as_object().unwrap().clone());
        outline::argument_outline(&node)
    };
    let number = arg(serde_json::json!({
        "defaultValue": { "kind": "numberValueNode", "number": 12 },
        "defaultValueStrategy": "omitted",
    }));
    assert!(number.fixed);
    assert_eq!(number.fixed_value.as_deref(), Some("12"));

    let bytes = arg(serde_json::json!({
        "defaultValue": { "kind": "bytesValueNode", "encoding": "base16", "data": "e445a52e51cb9a1d" },
        "defaultValueStrategy": "omitted",
    }));
    assert_eq!(bytes.fixed_value.as_deref(), Some("0xe445a52e51cb9a1d"));

    // A default the caller may replace is not fixed, nor is a value the
    // outline cannot put in words given one.
    let optional = arg(serde_json::json!({
        "defaultValue": { "kind": "numberValueNode", "number": 1 },
        "defaultValueStrategy": "optional",
    }));
    assert!(!optional.fixed);
    let linked = arg(serde_json::json!({
        "defaultValue": { "kind": "argumentValueNode", "name": "amount" },
        "defaultValueStrategy": "omitted",
    }));
    assert!(linked.fixed);
    assert_eq!(linked.fixed_value, None);
    assert!(!arg(serde_json::json!({})).fixed);
}

#[test]
fn an_import_says_which_shipped_idls_it_would_replace() {
    let store = crate::fixtures::shipped_catalog(IdlNetwork::Devnet);
    let token = crate::ids::TOKEN_PROGRAM_ID;
    let shipped = builtin_idl(IdlNetwork::Devnet, &token).unwrap();
    let replaced = store.shipped_replaced_by_file(shipped.json.as_bytes());
    assert_eq!(replaced.len(), 1, "{replaced:?}");
    assert_eq!((replaced[0].0, replaced[0].2), (token, IdlNetwork::Devnet));
    // Nothing ships for this program, so nothing is replaced.
    assert!(store
        .shipped_replaced_by_file(&codama(pk(9), "1.0.0"))
        .is_empty());

    // A bundle names each file with its network.
    let index = format!(
        r#"{{"records":[
            {{"network":"devnet","programId":"{token}","name":"token","sha256":"{zero}","spec":"codama","origin":"file"}},
            {{"network":"devnet","programId":"{other}","name":"mine","sha256":"{zero}","spec":"codama","origin":"file"}}
        ]}}"#,
        other = pk(9),
        zero = "00".repeat(32),
    );
    let files = [("index.json", index.as_bytes())];
    assert_eq!(store.shipped_replaced_by_bundle(&files), replaced);
}

/// The developer setting "IDLs from": another network's shipped IDLs explain
/// a program this network has none for, marked as borrowed, and the catalog
/// itself stays as it was.
#[test]
fn a_view_borrows_the_idls_another_network_ships_and_marks_them() {
    use crate::wallets::vector::PROGRAM_ID as VECTOR;
    let local = IdlStore::open_on(
        MemoryStore::new(),
        MemoryBodies::new(),
        IdlNetwork::Localnet,
    )
    .with_builtins();
    let has = |view: &CatalogView, program: &Pubkey| {
        view.records()
            .iter()
            .find(|record| record.program_id == *program)
            .map(|record| record.origin)
    };
    // Vector ships for devnet only, so a local network reads it raw.
    assert_eq!(has(&local.view(), &VECTOR), None);
    let before = local.records().to_vec();

    let borrowing = local.view_borrowing(IdlNetwork::Devnet);
    assert_eq!(
        has(&borrowing, &VECTOR),
        Some(IdlOrigin::Borrowed(IdlNetwork::Devnet))
    );
    assert!(borrowing.program_client(&VECTOR).is_some());
    // What ships for every network is the same file here: not borrowed.
    assert_eq!(
        has(&borrowing, &crate::ids::SYSTEM_PROGRAM_ID),
        Some(IdlOrigin::Builtin)
    );
    assert_eq!(
        has(&borrowing, &crate::ids::TOKEN_PROGRAM_ID),
        Some(IdlOrigin::Builtin)
    );
    // The catalog is not changed, and nothing was stored.
    assert_eq!(local.records(), &before[..]);
    assert_eq!(local.network(), IdlNetwork::Localnet);
    assert!(local.index_store.load().unwrap().is_none());
    // A network with nothing more to give borrows nothing.
    let testnet = local.view_borrowing(IdlNetwork::Testnet);
    assert!(testnet
        .records()
        .iter()
        .all(|record| record.origin.borrowed_from().is_none()));
    // Its own network's are its own.
    assert_eq!(
        local.view_borrowing(IdlNetwork::Localnet).records(),
        &before[..]
    );
    let devnet = IdlStore::open_on(MemoryStore::new(), MemoryBodies::new(), IdlNetwork::Devnet)
        .with_builtins();
    assert_eq!(
        devnet.view_borrowing(IdlNetwork::Devnet).records(),
        devnet.records()
    );
}

/// The files imported for the other network come with it and win over this
/// network's own; what was read from either chain does not move.
#[test]
fn a_view_borrows_the_files_imported_for_that_network_and_no_chain_read() {
    let mut store = IdlStore::open_on(MemoryStore::new(), MemoryBodies::new(), IdlNetwork::Mainnet);
    let (both, only_here, read_here, read_there) = (pk(4), pk(5), pk(6), pk(7));
    store.import(&codama(both, "0.1.0"), None).unwrap();
    store.import(&codama(only_here, "0.1.0"), None).unwrap();
    store
        .import_with_origin(
            &codama(read_here, "0.1.0"),
            None,
            IdlOrigin::ProgramMetadata,
        )
        .unwrap();
    // Devnet's: a newer file for one program, and something its chain said.
    store.set_network(IdlNetwork::Devnet);
    let theirs = store.import(&codama(both, "0.2.0"), None).unwrap();
    store
        .import_with_origin(&codama(read_there, "0.1.0"), None, IdlOrigin::Anchor)
        .unwrap();
    store.set_network(IdlNetwork::Mainnet);

    let view = store.view_borrowing(IdlNetwork::Devnet);
    let of = |program: Pubkey| {
        view.records()
            .iter()
            .find(|record| record.program_id == program)
            .map(|record| (record.origin, record.sha256))
    };
    assert_eq!(
        of(both),
        Some((IdlOrigin::Borrowed(IdlNetwork::Devnet), theirs.sha256))
    );
    assert_eq!(
        view.program_client(&both).unwrap().root().program.version,
        "0.2.0"
    );
    assert_eq!(
        of(only_here).map(|(origin, _)| origin),
        Some(IdlOrigin::File)
    );
    assert_eq!(
        of(read_here).map(|(origin, _)| origin),
        Some(IdlOrigin::ProgramMetadata)
    );
    assert_eq!(of(read_there), None);
    // The catalog still reads its own file for the program.
    assert_eq!(
        store.program_client(&both).unwrap().root().program.version,
        "0.1.0"
    );

    // A file imported for the other network since is in the next view.
    store
        .import_for(IdlNetwork::Devnet, &codama(read_there, "0.3.0"), None)
        .unwrap();
    let view = store.view_borrowing(IdlNetwork::Devnet);
    assert!(view.program_client(&read_there).is_some());
}
