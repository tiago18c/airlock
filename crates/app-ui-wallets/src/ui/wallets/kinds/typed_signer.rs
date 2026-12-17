//! A typed signer wallet on the Wallets screen: an ML-DSA-44 key that is a
//! wallet of its own, at an address it signs for itself in v2 transactions
//! (SIMD-0759). What its row says where it cannot act, and the facts its
//! Settings list.
//!
//! No public network takes v2 transactions yet. There the wallet says so as
//! every wallet that cannot act does (`NotSetUp`): a note beside its chips,
//! no balance, and Send disabled.

use crate::state::session::Session;
use dioxus::prelude::*;
use wallet_core::vector::SchemeId;
use wallet_core::{cannot_act_note, Cluster, TypedKey, MAX_V2_TRANSACTION_SIZE};

/// The name of its row's note, for a screen reader.
pub(in crate::ui) const TYPED_CANNOT_ACT: &str = "Cannot act on this network";

/// Why Send is disabled.
pub(in crate::ui) const TYPED_CANNOT_SEND: &str =
    "This wallet cannot send on this network: it does not take ML-DSA-44 signatures yet (SIMD-0759).";

/// What is said wherever the wallet is made or its address is shown to be
/// sent to: its format is a proposal.
pub(in crate::ui) const TYPED_PROPOSAL_NOTE: &str =
    "SIMD-0759 is a proposal that may still change, the way this address is made from the key included. What is sent to it on a real network could stay there for good.";

/// The note of a typed signer's row on `cluster`: `None` for a wallet that
/// is no typed signer, and where the network takes its signatures.
pub(in crate::ui) fn typed_cannot_act(key: Option<&TypedKey>, cluster: &Cluster) -> Option<String> {
    let key = key?;
    (!cluster.takes_typed_signers()).then(|| cannot_act_note(key.scheme))
}

/// A number with its thousands apart: "2,420".
fn grouped(n: usize) -> String {
    wallet_core::group_thousands(&n.to_string())
}

/// The facts its Settings list, each a name and what it is. The address
/// and the SHA-256 are in monospace (`mono`).
#[derive(Clone, Debug, PartialEq, Eq)]
pub(in crate::ui) struct TypedFact {
    pub name: &'static str,
    pub value: String,
    pub mono: bool,
}

pub(in crate::ui) fn typed_facts(key: &TypedKey, cluster: &Cluster) -> Vec<TypedFact> {
    let facts = key.facts();
    let fact = |name, value: String, mono| TypedFact { name, value, mono };
    vec![
        fact("Scheme", key.scheme.label().to_string(), false),
        fact(
            "Address",
            facts
                .address()
                .map(|address| address.to_string())
                .unwrap_or_default(),
            true,
        ),
        fact("Bump", key.bump.to_string(), false),
        fact(
            "SHA-256 of its public key",
            hex::encode(SchemeId::key_hash(&key.key.0)),
            true,
        ),
        fact(
            "Key size",
            format!(
                "{} byte public key, {} byte signatures",
                grouped(key.key.0.len()),
                grouped(facts.signature_len())
            ),
            false,
        ),
        fact(
            "Signs",
            format!(
                "v2 transactions (SIMD-0759), up to {} bytes, of which its signature takes {}",
                grouped(MAX_V2_TRANSACTION_SIZE),
                grouped(facts.entry_len())
            ),
            false,
        ),
        fact(
            "This network",
            if cluster.takes_typed_signers() {
                "A custom network, taken to accept v2 transactions: the wallet can send here".into()
            } else {
                cannot_act_note(key.scheme)
            },
            false,
        ),
        fact(
            "Fees",
            "Pays its own, and can pay for the other wallets here, which then need no Ed25519 key"
                .into(),
            false,
        ),
        fact(
            "Sites",
            "Never offered to a site that connects: sites ask for Ed25519 signatures".into(),
            false,
        ),
    ]
}

/// The facts of a typed signer in its Settings, then that its format is a
/// proposal.
#[component]
pub(in crate::ui) fn TypedSignerFacts(typed: TypedKey) -> Element {
    let session = use_context::<Session>();
    let cluster = session.cluster();
    rsx! {
        div { class: "settings-grid wallet-facts typed-signer-facts",
            for fact in typed_facts(&typed, &cluster) {
                div { class: "setting-row", key: "{fact.name}",
                    span { class: "setting-label", "{fact.name}" }
                    div { class: "setting-value",
                        if fact.mono {
                            span { class: "mono key-hash-text", "{fact.value}" }
                        } else {
                            span { "{fact.value}" }
                        }
                    }
                }
            }
        }
        p { class: "warn", role: "note", "{TYPED_PROPOSAL_NOTE}" }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use wallet_core::{typed_signer_address, PublicBytes, WalletClass, WalletId, WalletSummary};

    fn key() -> TypedKey {
        let public = vec![7u8; 1312];
        let (_, bump) = typed_signer_address(SchemeId::MlDsa44, &public).unwrap();
        TypedKey {
            scheme: SchemeId::MlDsa44,
            key: PublicBytes(public),
            bump,
        }
    }

    fn custom() -> Cluster {
        Cluster::Custom {
            name: "Local".into(),
            rpc_url: "http://127.0.0.1:8899".into(),
            known: None,
        }
    }

    #[test]
    fn it_says_it_cannot_act_on_every_public_network_and_nothing_on_a_custom_one() {
        let key = key();
        for cluster in [Cluster::MainnetBeta, Cluster::Devnet, Cluster::Testnet] {
            assert_eq!(
                typed_cannot_act(Some(&key), &cluster).as_deref(),
                Some("This network does not take ML-DSA-44 signatures yet (SIMD-0759). Nothing sent to this address can be moved until it does."),
                "{cluster:?}"
            );
        }
        assert_eq!(typed_cannot_act(Some(&key), &custom()), None);
        // Any other wallet has no such note.
        assert_eq!(typed_cannot_act(None, &Cluster::MainnetBeta), None);
        assert!(TYPED_CANNOT_SEND.contains("cannot send"));
    }

    fn wallet(label: &str, class: WalletClass, typed: Option<TypedKey>) -> WalletSummary {
        WalletSummary {
            id: WalletId::new(),
            label: label.into(),
            tags: Vec::new(),
            class,
            summary: String::new(),
            address: None,
            contract: None,
            typed_signer: typed,
            fee_payer: None,
            source: None,
            seed_kind: None,
            derivation_path: None,
            durable_nonce: None,
            nonce_network: None,
            default_path: None,
            on_device: None,
            device: None,
            offered: true,
            refill_fees: false,
            wrong_key: false,
        }
    }

    /// A key's own wallet pays with a v2 transaction: it is offered as a
    /// fee payer only where the network takes one. One already chosen
    /// elsewhere is said, in the words Review and Sign refuses with.
    #[test]
    fn it_is_offered_as_a_fee_payer_only_where_the_network_takes_it() {
        let wallets = [
            wallet("Main", WalletClass::Hot, None),
            wallet("Quantum", WalletClass::Hot, Some(key())),
            wallet("Cold", WalletClass::Offline, None),
            wallet("Signer", WalletClass::SmartContract, None),
        ];
        let labels = |offline_app: bool, cluster: &Cluster| -> Vec<String> {
            super::super::payers(&wallets, offline_app, cluster)
                .into_iter()
                .map(|wallet| wallet.label)
                .collect()
        };
        for cluster in [Cluster::MainnetBeta, Cluster::Devnet, Cluster::Testnet] {
            assert_eq!(labels(false, &cluster), ["Main"], "{cluster:?}");
            assert_eq!(labels(true, &cluster), ["Main", "Cold"], "{cluster:?}");
        }
        assert_eq!(labels(false, &custom()), ["Main", "Quantum"]);
        assert_eq!(labels(true, &custom()), ["Main", "Quantum", "Cold"]);

        let chosen = Some(wallets[1].id);
        let (kept, why) =
            super::super::settings::payer_not_taken(&wallets, chosen, &Cluster::Devnet)
                .expect("said");
        assert_eq!(kept.label, "Quantum");
        assert_eq!(
            why,
            "Quantum pays the fees here, and it cannot on this network, which does not take ML-DSA-44 signatures yet (SIMD-0759). Choose another fee payer in the wallet's Settings."
        );
        assert!(super::super::settings::payer_not_taken(&wallets, chosen, &custom()).is_none());
        let main = Some(wallets[0].id);
        assert!(
            super::super::settings::payer_not_taken(&wallets, main, &Cluster::Devnet).is_none()
        );
        assert!(
            super::super::settings::payer_not_taken(&wallets, None, &Cluster::Devnet).is_none()
        );
    }

    /// An account's ML-DSA-44 key and its own wallet are one thing: the
    /// wallet's menu copies the key, and removing it is removing the key,
    /// which waits for the key's Vector wallet to go first.
    #[test]
    fn the_wallet_of_an_accounts_key_is_removed_as_its_key_is() {
        use crate::ui::wallets::row::OwnKey;
        use wallet_core::{SeedId, SeedKind, SeedMark, SeedRecord, SeedSource, SubAccount};

        let key = key();
        let typed = SeedKind::TypedSigner {
            scheme: SchemeId::MlDsa44,
        };
        let mut one = SubAccount::from_key(1, Default::default());
        one.keep_key(SchemeId::MlDsa44, key.key.0.clone());
        let account = SeedRecord {
            id: SeedId::new(),
            label: "Treasury".into(),
            mark: SeedMark([0xa1; 16]),
            secret: None,
            made_here: false,
            subs: vec![SubAccount::from_key(0, Default::default()), one],
        };
        let source = SeedSource {
            seed: account.id,
            sub: 1,
            path: None,
        };
        let mut own = wallet(
            "Treasury 1 · ML-DSA-44",
            WalletClass::Hot,
            Some(key.clone()),
        );
        own.source = Some(source.clone());
        own.seed_kind = Some(typed);
        let seeds = [account.clone()];

        let found = OwnKey::of(&own, std::slice::from_ref(&own), &seeds).expect("its key");
        assert_eq!(
            (found.seed, found.sub, found.scheme),
            (account.id, 1, SchemeId::MlDsa44)
        );
        assert_eq!(found.public, key.key.0);
        assert_eq!(found.remove_blocked(), None);
        let lede = found.remove_lede();
        assert!(
            lede.starts_with("This removes the ML-DSA-44 key and its wallet from this device."),
            "{lede}"
        );
        assert!(lede.contains("the same key at the same address"), "{lede}");

        // Its Vector wallet here: that one goes first, in the vault's words.
        let mut vector = wallet("Cold vault", WalletClass::SmartContract, None);
        vector.source = Some(source.clone());
        vector.seed_kind = Some(SeedKind::Vector {
            scheme: SchemeId::MlDsa44,
        });
        let both = [own.clone(), vector.clone()];
        let found = OwnKey::of(&own, &both, &seeds).expect("its key");
        assert_eq!(
            found.remove_blocked().as_deref(),
            Some(
                "Cold vault is the Vector wallet of this ML-DSA-44 key. Remove that wallet first."
            )
        );
        // A Vector wallet of another number, or of another scheme, is not
        // in the way.
        vector.source = Some(SeedSource { sub: 0, ..source });
        let elsewhere = [own.clone(), vector];
        assert_eq!(
            OwnKey::of(&own, &elsewhere, &seeds)
                .unwrap()
                .remove_blocked(),
            None
        );

        // A wallet kept after its account was removed, one whose number
        // keeps another key, and any other wallet are removed as wallets.
        let mut standalone = own.clone();
        standalone.source = None;
        assert_eq!(OwnKey::of(&standalone, &both, &seeds), None);
        assert_eq!(OwnKey::of(&own, &both, &[]), None);
        let mut other = account.clone();
        other.subs[1].keep_key(SchemeId::MlDsa44, vec![9; 1312]);
        assert_eq!(OwnKey::of(&own, &both, &[other]), None);
        let hot = wallet("Main", WalletClass::Hot, None);
        assert_eq!(OwnKey::of(&hot, &both, &seeds), None);
    }

    /// Wherever a Vector wallet or a picker names an ML-DSA-44 key, it is
    /// by the address the key signs for itself, and any other
    /// post-quantum key by its hash as before.
    #[test]
    fn a_key_is_named_by_its_address_in_details_and_pickers() {
        use crate::ui::wallets::kinds::vector_migrate::key_tip;
        use crate::ui::wallets::kinds::vector_row::key_fact_name;

        let key = key();
        let (address, _) = typed_signer_address(SchemeId::MlDsa44, &key.key.0).unwrap();
        assert_eq!(key_fact_name(SchemeId::MlDsa44), "Key's own address");
        assert_eq!(
            key_tip(SchemeId::MlDsa44, &key.key.0),
            format!("The address its key signs for itself: {address}")
        );
        for scheme in [SchemeId::Falcon512, SchemeId::Xmss, SchemeId::Mayo2] {
            assert_eq!(key_fact_name(scheme), "Key's SHA-256");
            let tip = key_tip(scheme, &[3; 40]);
            assert_eq!(
                tip,
                format!(
                    "SHA-256 of its public key: {}",
                    hex::encode(SchemeId::key_hash(&[3; 40]))
                )
            );
        }
        assert_eq!(key_fact_name(SchemeId::Ed25519), "Key");
        assert!(key_tip(SchemeId::Ed25519, &[1; 32]).starts_with("Its address: "));
    }

    #[test]
    fn its_settings_list_its_address_bump_hash_and_sizes() {
        let key = key();
        let facts = typed_facts(&key, &Cluster::Devnet);
        let of = |name: &str| {
            facts
                .iter()
                .find(|fact| fact.name == name)
                .unwrap_or_else(|| panic!("{name}"))
                .value
                .clone()
        };
        assert_eq!(of("Scheme"), "ML-DSA-44");
        let (address, bump) = typed_signer_address(SchemeId::MlDsa44, &key.key.0).unwrap();
        assert_eq!(of("Address"), address.to_string());
        assert_eq!(of("Bump"), bump.to_string());
        assert_eq!(of("SHA-256 of its public key").len(), 64);
        assert_eq!(
            of("Key size"),
            "1,312 byte public key, 2,420 byte signatures"
        );
        assert_eq!(
            of("Signs"),
            "v2 transactions (SIMD-0759), up to 8,192 bytes, of which its signature takes 3,734"
        );
        assert!(of("This network").contains("does not take ML-DSA-44 signatures yet"));
        assert!(typed_facts(&key, &custom())
            .iter()
            .any(|fact| fact.name == "This network" && fact.value.contains("can send here")));
        assert!(of("Sites").contains("Never offered to a site"));
        assert_eq!(grouped(7), "7");
        assert_eq!(grouped(1000), "1,000");
        assert_eq!(grouped(1234567), "1,234,567");
    }
}
