//! What the vault holds: the wallets of this device, which one is in use,
//! and the accounts they are made from.

use crate::cluster::Cluster;
use crate::ids::WalletId;
use crate::wallets::record::WalletRecord;
use crate::wallets::seeds::SeedRecord;
use crate::wallets::squads::SquadNetwork;
use serde::{Deserialize, Deserializer, Serialize};
use std::borrow::Cow;
use zeroize::Zeroize;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase", from = "Read")]
pub struct VaultData {
    pub wallets: Vec<WalletRecord>,
    /// The wallet the app is currently acting as.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub selected: Option<WalletId>,
    /// The accounts: recovery phrases kept once, that wallets are made from.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub seeds: Vec<SeedRecord>,
}

impl VaultData {
    /// The wallets as they are on `cluster`: a smart account that is on
    /// another network has no address there. For showing them only: what
    /// this answers is never saved.
    pub fn on(&self, cluster: &Cluster) -> Cow<'_, VaultData> {
        let here = SquadNetwork::of(cluster);
        let away = |wallet: &WalletRecord| {
            wallet
                .kind
                .squad_network()
                .is_some_and(|network| !network.is(&here))
        };
        if !self.wallets.iter().any(away) {
            return Cow::Borrowed(self);
        }
        let mut data = self.clone();
        for wallet in &mut data.wallets {
            if away(wallet) {
                wallet.kind.set_squad_elsewhere();
            }
        }
        Cow::Owned(data)
    }

    /// Every wallet and account with no secret in it, and the one chosen.
    pub fn without_secrets(&self) -> VaultData {
        // Every field is named, with no `..`: a field added here has to be
        // sorted into secret or not before this builds.
        let VaultData {
            wallets,
            selected,
            seeds,
        } = self;
        VaultData {
            wallets: wallets.iter().map(WalletRecord::without_secrets).collect(),
            selected: *selected,
            seeds: seeds.iter().map(SeedRecord::without_secret).collect(),
        }
    }
}

/// [`VaultData`] as it is read: the wallets this build keeps, and the ids of
/// the records it no longer reads.
#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Read {
    #[serde(deserialize_with = "read_wallets")]
    wallets: (Vec<WalletRecord>, Vec<WalletId>),
    #[serde(default)]
    selected: Option<WalletId>,
    #[serde(default)]
    seeds: Vec<SeedRecord>,
}

impl From<Read> for VaultData {
    /// A record this build no longer reads is gone, and so is every setting
    /// of another wallet that pointed at it, as when a wallet is removed.
    fn from(read: Read) -> Self {
        let Read {
            wallets: (wallets, retired),
            selected,
            seeds,
        } = read;
        let mut data = VaultData {
            wallets,
            selected,
            seeds,
        };
        for id in retired {
            data.remove_wallet(id);
        }
        data
    }
}

/// The wallet records, without those of a kind this build no longer has,
/// whose ids come back beside them. Any other record that cannot be read
/// fails the whole read, as it always has.
fn read_wallets<'de, D: Deserializer<'de>>(
    deserializer: D,
) -> Result<(Vec<WalletRecord>, Vec<WalletId>), D::Error> {
    use serde::de::Error;
    let mut kept = Vec::new();
    let mut retired = Vec::new();
    for mut record in Vec::<serde_json::Value>::deserialize(deserializer)? {
        if is_retired(&record) {
            let id = WalletId::deserialize(&record["id"]).map_err(D::Error::custom);
            wipe(&mut record);
            retired.push(id?);
        } else {
            kept.push(WalletRecord::deserialize(record).map_err(D::Error::custom)?);
        }
    }
    Ok((kept, retired))
}

/// A Vector wallet of the Winternitz scheme, which Airlock had until the
/// fork it deploys dropped its verifier. Such a record is not read, and it
/// is gone from the vault at the next save: its key could sign for nothing.
fn is_retired(record: &serde_json::Value) -> bool {
    let protocol = &record["kind"]["protocol"];
    record["kind"]["type"] == "programmatic"
        && protocol["name"] == "vector"
        && protocol["scheme"] == "winternitz"
}

/// Zero every string of a record not read, its secrets among them, before
/// it is dropped.
fn wipe(value: &mut serde_json::Value) {
    match value {
        serde_json::Value::String(text) => text.zeroize(),
        serde_json::Value::Array(items) => items.iter_mut().for_each(wipe),
        serde_json::Value::Object(fields) => fields.values_mut().for_each(wipe),
        serde_json::Value::Null | serde_json::Value::Bool(_) | serde_json::Value::Number(_) => {}
    }
}

/// Format 1 held these fields bare, with a programmatic signer's settings
/// flat in its record and the offline wallet under another name. Format 2 is
/// the first with a number: it gave the programmatic signer a protocol.
/// Format 3 writes secret bytes as base64 instead of a list of numbers.
/// Format 4 adds accounts: its shape is format 3's with fields that default,
/// so this shape reads both, and a format 3 vault is grouped into accounts
/// once, as it is brought up (see `seed_adopt`).
/// Format 5 adds a kind of wallet, the typed signer (`WalletKind::TypedSigner`,
/// and `SeedKind::TypedSigner` among an account's kinds). Its shape reads
/// format 4 as it is, so that upgrade changes nothing but the number: the
/// number is what keeps a build from before, which cannot read such a
/// record, from opening a vault that may hold one.
/// Since then an ML-DSA-44 key is kept with its typed signer wallet. That
/// changes no shape, so the number stays: a vault with such a key and no
/// wallet, of any format read here, is given the wallet as it is unlocked
/// (`VaultData::give_typed_signers`, called by `app-core`'s unlock), and a
/// build of format 5 from before reads what that leaves.
impl wallet_vault::Document for VaultData {
    const FORMAT: u32 = 5;
    const READS: u32 = 3;

    fn upgrade(&mut self, from: u32) {
        if from == 3 {
            crate::wallets::seed_adopt::adopt_seeds(self);
        }
    }

    fn opened(&mut self) {
        self.wallets.iter_mut().for_each(WalletRecord::check_key);
    }
}

/// The encrypted store of this device's wallets.
pub type Vault<S> = wallet_vault::Vault<S, VaultData>;

#[cfg(test)]
mod tests {
    use super::*;
    use solana_pubkey::Pubkey;
    use wallet_vault::MemoryStore;

    #[test]
    fn wallets_survive_a_lock_and_nothing_else_is_stored() {
        let mut vault: Vault<_> = Vault::new(MemoryStore::new());
        vault.create("pw").unwrap();
        vault
            .data_mut()
            .unwrap()
            .wallets
            .push(WalletRecord::offline(
                "Bob",
                Pubkey::new_from_array([9; 32]),
            ));
        vault.save().unwrap();
        let json = serde_json::to_string(vault.data().unwrap()).unwrap();
        assert!(json.contains("wallets"));
        assert!(!json.contains("book"));
        vault.lock();
        vault.unlock("pw").unwrap();
        assert_eq!(vault.data().unwrap().wallets[0].label, "Bob");
    }

    /// A format 3 document as a build before accounts wrote it: a hot
    /// wallet, a seed wallet, a Vector wallet with its phrase, an offline one.
    const FORMAT_3: &str = r#"{"wallets":[{"id":"0b16c8e94180f7b3301ab09519f33dd3","label":"Hot","tags":[],"kind":{"type":"keypair","secret_seed":"q6urq6urq6urq6urq6urq6urq6urq6urq6urq6urq6s=","pubkey":[36,138,203,219,175,158,5,1,150,222,112,75,234,45,104,119,14,81,145,80,209,3,181,135,218,226,217,202,213,61,217,48]}},{"id":"0bed5c2adfe02dbbcdc847f61ff6b73f","label":"Seed","tags":[],"kind":{"type":"seed","mnemonic":"abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about","passphrase":"pass","path":"m/44'/501'/0'/0'","pubkey":[3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3,3]}},{"id":"0d626b04b26f639173d090e980128a62","label":"Quantum","tags":[],"kind":{"type":"programmatic","protocol":{"name":"vector","scheme":"xmss","program":[2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2,2],"key":"CQkJCQkJCQk=","phrase":{"words":"zoo zoo","index":2}},"authority":{"at":"held","secret":"zc3Nzc3Nzc0=","next_leaf":4}}},{"id":"69e8f94562c0c7a42917d3b9bfd7d747","label":"Cold","tags":[],"kind":{"type":"offline","pubkey":[1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1,1]}}],"selected":"0bed5c2adfe02dbbcdc847f61ff6b73f"}"#;

    #[test]
    fn a_format_3_document_reads_as_this_shape_and_writes_back_as_it_was() {
        let data: VaultData = serde_json::from_str(FORMAT_3).unwrap();
        assert_eq!(data.wallets.len(), 4);
        assert!(data.seeds.is_empty());
        assert!(data.wallets.iter().all(|wallet| wallet.source.is_none()));
        assert_eq!(serde_json::to_string(&data).unwrap(), FORMAT_3);
    }

    #[test]
    fn an_account_without_its_secret_keeps_its_name_mark_and_keys() {
        use crate::ids::SeedId;
        use crate::wallets::record::PublicBytes;
        use crate::wallets::seeds::{SchemeKey, SeedMark, SeedRecord, SeedSource, SubAccount};
        use crate::wallets::vector::SchemeId;
        use wallet_vault::SecretBytes;

        let mut data: VaultData = serde_json::from_str(FORMAT_3).unwrap();
        let sub = SubAccount {
            index: 0,
            label: None,
            ed25519: Pubkey::new_from_array([3; 32]),
            keys: vec![SchemeKey {
                scheme: SchemeId::MlDsa44,
                key: PublicBytes(vec![0x42; 1312]),
            }],
            opened: Vec::new(),
            closed: Vec::new(),
            default: None,
            key_defaults: Vec::new(),
        };
        let account = SeedRecord {
            id: SeedId([0x11; 16]),
            label: "Treasury".into(),
            mark: SeedMark([0xa1; 16]),
            secret: Some(SecretBytes(vec![0x5e; 64])),
            made_here: false,
            subs: vec![sub],
        };
        data.wallets[0].source = Some(SeedSource {
            seed: account.id,
            sub: 0,
            path: None,
        });
        data.seeds.push(account.clone());

        let copy = data.without_secrets();
        assert_eq!(copy.seeds, [account.without_secret()]);
        assert_eq!(copy.wallets[0].source, data.wallets[0].source);
        let text = serde_json::to_string(&copy).unwrap();
        let seed = serde_json::to_string(&SecretBytes(vec![0x5e; 64])).unwrap();
        assert!(!text.contains(seed.trim_matches('"')), "{text}");
        assert!(text.contains("Treasury") && text.contains("a1a1a1a1"));
        // The words of the Vector wallet are gone, and with them the key.
        assert!(!text.contains("zoo"), "{text}");
        let back: VaultData = serde_json::from_str(&text).unwrap();
        assert_eq!(back.seeds, copy.seeds);
    }

    #[test]
    fn the_upgrade_leaves_a_record_it_cannot_check_as_it_was() {
        // Its seed wallet's address is not its words', and its Vector
        // wallet's words are not a phrase.
        let mut data: VaultData = serde_json::from_str(FORMAT_3).unwrap();
        wallet_vault::Document::upgrade(&mut data, 3);
        assert!(data.seeds.is_empty());
        assert_eq!(serde_json::to_string(&data).unwrap(), FORMAT_3);
    }

    /// The document of a vault as Airlock 0.6.1 saved it, with every kind of
    /// wallet. Its wallets "Spaced" and "Blank" were added with the
    /// passphrases `"pass "` and `"  "`, whose spaces that version dropped.
    const SAVED_0_6_1: &str = include_str!("../../tests/fixtures/vault-0.6.1.json");

    #[test]
    fn a_vault_airlock_0_6_1_saved_opens_with_everything_and_marks_what_cannot_sign() {
        let saved: serde_json::Value = serde_json::from_str(SAVED_0_6_1).unwrap();
        let store = std::sync::Arc::new(MemoryStore::new());
        let mut old: wallet_vault::Vault<_, Written<4>> = wallet_vault::Vault::new(store.clone());
        old.create("pw").unwrap();
        old.change(|data| data.0 = saved.clone()).unwrap();
        let file = wallet_vault::VaultStore::load(&store).unwrap();

        let mut vault: Vault<_> = Vault::new(store.clone());
        vault.unlock("pw").unwrap();
        let data = vault.data().unwrap();
        let wrong: Vec<&str> = data
            .wallets
            .iter()
            .filter(|wallet| wallet.kind.wrong_key())
            .map(|wallet| wallet.label.as_str())
            .collect();
        assert_eq!(wrong, ["Spaced", "Blank"]);
        // They are shown where they were, and nothing takes them for a key.
        let spaced = data
            .wallets
            .iter()
            .find(|w| w.label == "Spaced")
            .unwrap()
            .clone();
        let address = spaced.address().unwrap();
        assert!(!data.local_signer_pubkeys().contains(&address));
        assert!(crate::signing_route(&data.wallets, spaced.id).is_err());
        assert!(data.without_secrets().summaries()[2].wrong_key);
        // Opening it saved it in the format of now.
        assert_ne!(wallet_vault::VaultStore::load(&store).unwrap(), file);

        // Added again with the exact passphrase, it signs, beside the old one.
        let seed = crate::keys::derive::derive_batch(PHRASE, "pass ", "m/44'/501'/0'/0'", 0, 1);
        let again = crate::NewSigner::from_seed_accounts("Again", PHRASE, "pass ", &seed.unwrap());
        assert_eq!(again[0].pubkey, address);
        vault
            .change(|data| data.add_signers(&again).unwrap())
            .unwrap();
        assert!(vault
            .data()
            .unwrap()
            .local_signer_pubkeys()
            .contains(&address));

        // Saved again, all that was there is there as it was, and the marks.
        vault.lock();
        let mut read: wallet_vault::Vault<_, Written<5>> = wallet_vault::Vault::new(store);
        read.unlock("pw").unwrap();
        let mut now = read.data().unwrap().0.clone();
        let wallets = now["wallets"].as_array_mut().unwrap();
        assert_eq!(wallets.pop().unwrap()["label"], "Again");
        for wallet in wallets {
            if let Some(mark) = wallet["kind"].as_object_mut().unwrap().remove("wrong_key") {
                assert_eq!(mark, true);
            }
        }
        assert_eq!(now, saved);
    }

    /// A document of format `N` as a build of that format wrote it.
    #[derive(Clone, Default, Serialize, Deserialize)]
    struct Written<const N: u32>(serde_json::Value);

    impl<const N: u32> wallet_vault::Document for Written<N> {
        const FORMAT: u32 = N;
    }

    const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    /// A store holding a vault of format `N`, with one seed wallet of `PHRASE`.
    fn written<const N: u32>() -> (std::sync::Arc<MemoryStore>, Pubkey) {
        let seed = crate::keys::derive::Bip39Seed::from_phrase(PHRASE, "").unwrap();
        let (_, pubkey) = seed.ed25519_at("m/44'/501'/0'/0'").unwrap();
        let wallet =
            WalletRecord::from_seed_phrase("Seed", PHRASE, None, "m/44'/501'/0'/0'", pubkey);
        let store = std::sync::Arc::new(MemoryStore::new());
        let mut vault: wallet_vault::Vault<_, Written<N>> = wallet_vault::Vault::new(store.clone());
        vault.create("pw").unwrap();
        let document = serde_json::json!({ "wallets": [wallet], "selected": wallet.id });
        vault.change(|data| data.0 = document).unwrap();
        (store, pubkey)
    }

    #[test]
    fn a_format_3_vault_is_grouped_on_unlock_and_saved_as_format_5() {
        let (store, pubkey) = written::<3>();
        let mut vault: Vault<_> = Vault::new(store.clone());
        vault.unlock("pw").unwrap();
        let data = vault.data().unwrap();
        assert_eq!(data.seeds.len(), 1);
        assert!(matches!(
            data.wallets[0].kind,
            crate::WalletKind::Keypair { .. }
        ));
        assert_eq!(data.wallets[0].address(), Some(pubkey));
        assert_eq!(data.selected, Some(data.wallets[0].id));
        vault.lock();

        let mut older: wallet_vault::Vault<_, Written<3>> = wallet_vault::Vault::new(store.clone());
        assert!(matches!(
            older.unlock("pw"),
            Err(wallet_vault::VaultError::OtherFormat {
                found: 5,
                expected: 3
            })
        ));
        let mut saved: wallet_vault::Vault<_, Written<5>> = wallet_vault::Vault::new(store);
        saved.unlock("pw").unwrap();
        let text = saved.data().unwrap().0.to_string();
        assert!(
            !text.contains("abandon") && !text.contains("about"),
            "{text}"
        );
    }

    #[test]
    fn a_format_it_refused_before_is_still_refused_and_left_as_it_is() {
        use wallet_vault::VaultStore;
        for (store, found) in [(written::<1>().0, 1), (written::<2>().0, 2)] {
            let file = store.load().unwrap();
            let mut vault: Vault<_> = Vault::new(store.clone());
            assert!(matches!(
                vault.unlock("pw"),
                Err(wallet_vault::VaultError::OtherFormat { found: f, expected: 5 }) if f == found
            ));
            assert_eq!(store.load().unwrap(), file);
        }
    }

    /// A Vector wallet of the Winternitz scheme as a build that had it wrote
    /// it: an XMSS record under the other scheme's name.
    fn winternitz_record(label: &str, fee_payer: Option<WalletId>) -> serde_json::Value {
        use crate::wallets::record::Authority;
        use crate::wallets::vector::{SchemeId, PROGRAM_ID};
        let mut record = WalletRecord::vector(
            label,
            SchemeId::Xmss,
            PROGRAM_ID,
            vec![3; 41],
            Authority::Held {
                secret: wallet_vault::SecretBytes(vec![0x5a; 32]),
                next_leaf: 0,
            },
        );
        record.kind.set_fee_payer(fee_payer);
        let mut json = serde_json::to_value(&record).unwrap();
        json["kind"]["protocol"]["scheme"] = "winternitz".into();
        json
    }

    #[test]
    fn a_vault_with_a_winternitz_wallet_opens_without_it_and_keeps_the_others() {
        use crate::wallets::record::Authority;
        use crate::wallets::vector::{SchemeId, PROGRAM_ID};
        let hot = WalletRecord::from_keypair_seed("Hot", [1; 32]);
        let once = winternitz_record("Once", Some(hot.id));
        let once_id: WalletId = serde_json::from_value(once["id"].clone()).unwrap();
        // A wallet whose fees the Winternitz wallet paid.
        let mut tree = WalletRecord::vector(
            "Tree",
            SchemeId::Xmss,
            PROGRAM_ID,
            vec![4; 41],
            Authority::Outside,
        );
        tree.kind.set_fee_payer(Some(once_id));
        let document = serde_json::json!({
            "wallets": [hot, once, tree],
            "selected": once_id,
        });

        let store = std::sync::Arc::new(MemoryStore::new());
        let mut written: wallet_vault::Vault<_, Written<4>> =
            wallet_vault::Vault::new(store.clone());
        written.create("pw").unwrap();
        written.change(|data| data.0 = document.clone()).unwrap();

        // The locked list reads it too.
        let locked: VaultData = serde_json::from_value(document).unwrap();
        assert_eq!(locked.wallets.len(), 2);

        let mut vault: Vault<_> = Vault::new(store.clone());
        vault.unlock("pw").unwrap();
        let data = vault.data().unwrap();
        let labels: Vec<_> = data.wallets.iter().map(|w| w.label.as_str()).collect();
        assert_eq!(labels, ["Hot", "Tree"]);
        assert_eq!(data.wallets[0], hot);
        // What pointed at it is cleared, as when a wallet is removed.
        assert_eq!(data.selected, None);
        assert_eq!(data.wallets[1].kind.fee_payer(), None);

        // The next save leaves it out.
        vault.save().unwrap();
        vault.lock();
        let mut saved: wallet_vault::Vault<_, Written<5>> = wallet_vault::Vault::new(store);
        saved.unlock("pw").unwrap();
        let text = saved.data().unwrap().0.to_string();
        assert!(
            !text.contains("winternitz") && !text.contains("Once"),
            "{text}"
        );
    }

    #[test]
    fn a_record_of_any_other_unknown_scheme_still_fails_the_read() {
        let mut record = winternitz_record("Unknown", None);
        record["kind"]["protocol"]["scheme"] = "secp256k1".into();
        let document = serde_json::json!({ "wallets": [record] });
        assert!(serde_json::from_value::<VaultData>(document).is_err());
    }
}
