//! Files written by the app before `app-core` existed open, and a vault of
//! an older format is brought up to the current one.
//!
//! `fixtures/` was written by `cargo run --example seed_data` on the commit
//! before this crate (password `fixture-password`): 20 wallets, a workspace with
//! 200 contacts and a nonce, and a holdings file. The vault was sealed again
//! when it became JSON (format 3), with the same wallets. Five of them are
//! seed wallets of one phrase, at accounts 0 to 4.
//!
//! `fixtures/format-4/vault.json` is that vault as the build of format 4
//! upgraded it, with the same password, and `fixtures/format-5/vault.json`
//! is that one as this build upgraded it. Format 5 has the shape of format
//! 4 and one more kind of wallet, so its upgrade changes only the number.

use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use app_core::runtime::{TokioClock, TokioSpawner};
use app_core::storage::FileStorage;
use app_core::{Core, NoLinks, NoNotifier, Ports, VaultState};
use serde::{Deserialize, Serialize};
use solana_pubkey::Pubkey;
use wallet_core::{AddressKind, Cluster, VaultData, WalletId, WalletKind};
use wallet_vault::{Document, FileStore, Vault, VaultError};

const FILES: [&str; 3] = ["vault.json", "workspace.json", "holdings.json"];
const PASSWORD: &str = "fixture-password";

fn fixtures() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures")
}

fn core_on(dir: &Path) -> Core {
    Core::open(Ports {
        spawner: Arc::new(TokioSpawner::current()),
        clock: Arc::new(TokioClock),
        notifier: Arc::new(NoNotifier),
        storage: Arc::new(FileStorage::new(dir)),
        links: Arc::new(NoLinks),
        devices: None,
    })
}

/// A decrypted document as a build of format `N` reads it, nothing more.
#[derive(Clone, Default, Serialize, Deserialize)]
struct Written<const N: u32>(serde_json::Value);

impl<const N: u32> Document for Written<N> {
    const FORMAT: u32 = N;
}

/// The document of the vault at `path`, as a build of format `N` opens it.
/// Opened from a copy, so that nothing it does reaches `path`.
fn decrypted<const N: u32>(path: &Path) -> Result<serde_json::Value, VaultError> {
    let dir = tempfile::tempdir().unwrap();
    let copy = dir.path().join("vault.json");
    std::fs::copy(path, &copy).unwrap();
    let mut vault: Vault<_, Written<N>> = Vault::new(FileStore::new(&copy));
    vault.unlock(PASSWORD)?;
    Ok(vault.data()?.0.clone())
}

/// Every wallet's address, by id.
fn addresses(data: &VaultData) -> BTreeMap<WalletId, Option<Pubkey>> {
    data.wallets
        .iter()
        .map(|wallet| (wallet.id, wallet.address()))
        .collect()
}

#[tokio::test]
async fn old_files_load() {
    // Work on a copy, so a write would show instead of changing the fixtures.
    let dir = tempfile::tempdir().unwrap();
    for name in FILES {
        std::fs::copy(fixtures().join(name), dir.path().join(name)).unwrap();
    }
    let before: VaultData =
        serde_json::from_value(decrypted::<3>(&fixtures().join("vault.json")).unwrap()).unwrap();
    let phrases: Vec<String> = before
        .wallets
        .iter()
        .filter_map(|wallet| match &wallet.kind {
            WalletKind::Seed { mnemonic, .. } => Some(mnemonic.0.clone()),
            _ => None,
        })
        .collect();
    assert_eq!(phrases.len(), 5, "the fixture's seed wallets");
    let core = core_on(dir.path());
    let slices = core.slices();

    assert_eq!(*slices.vault.get(), VaultState::Locked);
    assert!(
        slices.wallets.get().summaries.is_empty(),
        "locked shows no wallets"
    );

    let network = slices.network.get();
    assert_eq!(network.cluster, Cluster::Devnet);
    let contacts = slices
        .book
        .get()
        .iter()
        .filter(|entry| entry.kind == AddressKind::Account)
        .count();
    assert!(contacts >= 200, "{contacts} contacts");
    let nonces = slices
        .book
        .get()
        .iter()
        .filter(|entry| entry.kind == AddressKind::NonceAccount)
        .count();
    assert_eq!(nonces, 1);

    assert!(core.unlock("wrong").is_err());
    core.unlock(PASSWORD).unwrap();
    assert_eq!(*slices.vault.get(), VaultState::Unlocked);
    let wallets = slices.wallets.get();
    assert_eq!(wallets.summaries.len(), 20);
    let holdings = slices.holdings.get();
    assert!(
        wallets
            .local_signer_pubkeys
            .iter()
            .any(|owner| holdings.summary(owner).total > 0),
        "the first hot wallet has token accounts"
    );

    // The seed wallets are one account now, and every address is what it was.
    core.with_vault(|vault| {
        let data = vault.data().unwrap();
        assert_eq!(addresses(data), addresses(&before));
        assert_eq!(data.selected, before.selected);
        assert_eq!(data.seeds.len(), 1);
        let subs: Vec<u32> = data.seeds[0].subs.iter().map(|sub| sub.index).collect();
        assert_eq!(subs, [0, 1, 2, 3, 4]);
        let taken = data.wallets.iter().filter(|wallet| wallet.source.is_some());
        assert_eq!(taken.count(), 5);
        assert!(data
            .wallets
            .iter()
            .all(|wallet| !matches!(wallet.kind, WalletKind::Seed { .. })));
    });
    for summary in &wallets.summaries {
        assert_eq!(Some(&summary.address), addresses(&before).get(&summary.id));
    }

    core.lock();
    // Locked, the wallets are still listed, from the copy the unlock wrote.
    assert_eq!(slices.wallets.get().summaries, wallets.summaries);
    core.flush();
    for name in ["workspace.json", "holdings.json"] {
        assert_eq!(
            std::fs::read(dir.path().join(name)).unwrap(),
            std::fs::read(fixtures().join(name)).unwrap(),
            "{name} was rewritten"
        );
    }
    // The vault was saved in format 5, which a build of format 3 or 4
    // refuses, with no word of the phrase left in it.
    let saved = dir.path().join("vault.json");
    assert!(matches!(
        decrypted::<3>(&saved),
        Err(VaultError::OtherFormat {
            found: 5,
            expected: 3
        })
    ));
    assert!(matches!(
        decrypted::<4>(&saved),
        Err(VaultError::OtherFormat {
            found: 5,
            expected: 4
        })
    ));
    let text = decrypted::<5>(&saved).unwrap().to_string();
    for word in phrases.iter().flat_map(|phrase| phrase.split_whitespace()) {
        assert!(!text.contains(word), "{word} is left in the vault");
    }
    assert!(!text.contains("mnemonic"));
    let mut left: Vec<_> = std::fs::read_dir(dir.path())
        .unwrap()
        .map(|entry| entry.unwrap().file_name().to_string_lossy().into_owned())
        .collect();
    left.sort();
    // Locking pushes a VaultLocked notice (phase 3), and unlocking copies the
    // wallets without their keys. The upgrade's save keeps the format 3 file
    // as the store's backup.
    assert_eq!(
        left,
        [
            "holdings.json",
            "notices.json",
            "vault.json",
            "vault.json.bak",
            "wallets.json",
            "workspace.json"
        ]
    );
}

/// Format 5 reads format 4 as it is: the upgrade changes the number and
/// nothing in the document, and keeps the format 4 file as the backup.
#[tokio::test]
async fn a_format_4_vault_is_brought_to_format_5_with_nothing_else_changed() {
    let fixture = fixtures().join("format-4/vault.json");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.json");
    std::fs::copy(&fixture, &path).unwrap();
    let document = decrypted::<4>(&fixture).unwrap();

    let core = core_on(dir.path());
    core.unlock(PASSWORD).unwrap();
    assert_eq!(core.slices().wallets.get().summaries.len(), 20);
    core.lock();
    core.flush();

    assert_eq!(decrypted::<5>(&path).unwrap(), document);
    // A build from before the typed signer no longer opens it.
    assert!(matches!(
        decrypted::<4>(&path),
        Err(VaultError::OtherFormat {
            found: 5,
            expected: 4
        })
    ));
    assert_eq!(
        std::fs::read(dir.path().join("vault.json.bak")).unwrap(),
        std::fs::read(&fixture).unwrap()
    );
}

#[tokio::test]
async fn a_format_5_vault_is_not_upgraded_or_saved_on_unlock() {
    let fixture = fixtures().join("format-5/vault.json");
    let dir = tempfile::tempdir().unwrap();
    let path = dir.path().join("vault.json");
    std::fs::copy(&fixture, &path).unwrap();
    let document = decrypted::<5>(&fixture).unwrap();
    // The same wallets as the format 4 vault it was upgraded from.
    assert_eq!(
        document,
        decrypted::<4>(&fixtures().join("format-4/vault.json")).unwrap()
    );

    let core = core_on(dir.path());
    core.unlock(PASSWORD).unwrap();
    assert_eq!(core.slices().wallets.get().summaries.len(), 20);
    core.lock();
    core.flush();

    assert_eq!(
        std::fs::read(&path).unwrap(),
        std::fs::read(&fixture).unwrap()
    );
    assert_eq!(decrypted::<5>(&path).unwrap(), document);
    assert!(!dir.path().join("vault.json.bak").exists());
}
