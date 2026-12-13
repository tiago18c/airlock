//! What the vault holds: the wallets of this device, which one is in use,
//! and the accounts they are made from.

use crate::ids::WalletId;
use crate::wallets::record::WalletRecord;
use crate::wallets::seeds::SeedRecord;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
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

/// Format 1 held these fields bare, with a programmatic signer's settings
/// flat in its record and the offline wallet under another name. Format 2 is
/// the first with a number: it gave the programmatic signer a protocol.
/// Format 3 writes secret bytes as base64 instead of a list of numbers.
/// Format 4 adds accounts: its shape is format 3's with fields that default,
/// so this shape reads both, and a format 3 vault is grouped into accounts
/// once, as it is brought up (see `seed_adopt`).
impl wallet_vault::Document for VaultData {
    const FORMAT: u32 = 4;
    const READS: u32 = 3;

    fn upgrade(&mut self, from: u32) {
        if from == 3 {
            crate::wallets::seed_adopt::adopt_seeds(self);
        }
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
    fn a_format_3_vault_is_grouped_on_unlock_and_saved_as_format_4() {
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
                found: 4,
                expected: 3
            })
        ));
        let mut saved: wallet_vault::Vault<_, Written<4>> = wallet_vault::Vault::new(store);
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
                Err(wallet_vault::VaultError::OtherFormat { found: f, expected: 4 }) if f == found
            ));
            assert_eq!(store.load().unwrap(), file);
        }
    }
}
