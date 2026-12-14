//! Where each kind of wallet a sub-account can have would be: the addresses
//! a screen reads to say what the chain has there before the kind is added.
//!
//! Nothing here asks a node: `wallet_flows::seeds::read_status` reads what
//! [`candidates`] lists.

use crate::wallets::programmatic::programmatic_signer_address;
use crate::wallets::seeds::{SeedKind, SubAccount};
use crate::wallets::vector::{address, scheme_offered, system_pda_under, SchemeId, VectorError};
use solana_pubkey::Pubkey;

/// One kind a sub-account can have, and where it would be.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Candidate {
    pub kind: SeedKind,
    /// The wallet's address: where its funds are.
    pub address: Pubkey,
    /// A Vector kind's account, which has to be initialized before the
    /// wallet signs. `None` for the Key and the Signer.
    pub account: Option<Pubkey>,
}

/// Every kind sub-account `sub` can have under the Vector program at
/// `program`, from the public keys it keeps.
///
/// The order is fixed: the Key, its Signer, then a Vector kind per scheme in
/// [`SchemeId::ALL`]'s order. Vector · Ed25519 is the Key's own key, so it is
/// always there. Every other scheme is listed only when its key is added at
/// `sub` and [`scheme_offered`] offers it: a Vector wallet is of a key, and a
/// key not added has none to offer. An Ed25519 entry in `keys` is not
/// read: the Key is.
///
/// This expands each key into its account's address, and an ML-DSA-44 key
/// is 20 KB to expand, which takes a moment. Run it once per sub-account and
/// keep what it gives, never on every repaint. Each address is derived once.
pub fn candidates(sub: &SubAccount, program: &Pubkey) -> Result<Vec<Candidate>, VectorError> {
    let mut out = vec![
        Candidate {
            kind: SeedKind::Key,
            address: sub.ed25519,
            account: None,
        },
        Candidate {
            kind: SeedKind::Signer,
            address: programmatic_signer_address(&sub.ed25519),
            account: None,
        },
    ];
    for scheme in SchemeId::ALL {
        if !scheme_offered(scheme) {
            continue;
        }
        let key = match scheme {
            SchemeId::Ed25519 => Some(sub.ed25519.as_ref()),
            SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Winternitz | SchemeId::Xmss => sub
                .keys
                .iter()
                .find(|kept| kept.scheme == scheme)
                .map(|kept| kept.key.0.as_slice()),
        };
        let Some(key) = key else {
            continue;
        };
        let account = address(program, scheme, key)?;
        out.push(Candidate {
            kind: SeedKind::Vector { scheme },
            address: system_pda_under(program, &account),
            account: Some(account),
        });
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::keys::{sub_account_path, Bip39Seed};
    use crate::wallets::programmatic::programmatic_signer_address;
    use crate::wallets::record::PublicBytes;
    use crate::wallets::seeds::SchemeKey;
    use crate::wallets::vector::{tree_key, wallet_address, winternitz_from_seed, PROGRAM_ID};

    const PHRASE: &str = "abandon abandon abandon abandon abandon abandon abandon abandon \
        abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon \
        abandon abandon abandon abandon abandon art";

    fn winternitz_key() -> Vec<u8> {
        winternitz_from_seed(&[7; 32])
            .unwrap()
            .verifying_key()
            .to_bytes()
            .to_vec()
    }

    /// Sub-account `n` of the test phrase with a key of every scheme, and the
    /// keys by scheme.
    fn sub(n: u32) -> (SubAccount, Vec<(SchemeId, Vec<u8>)>) {
        let seed = Bip39Seed::from_phrase(PHRASE, "").unwrap();
        let (_, ed25519) = seed.ed25519_at(&sub_account_path(n)).unwrap();
        let mut keys = vec![(SchemeId::Ed25519, ed25519.to_bytes().to_vec())];
        for scheme in SchemeId::ALL {
            match scheme {
                SchemeId::Ed25519 => {}
                SchemeId::Winternitz => keys.push((scheme, winternitz_key())),
                SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Xmss => {
                    keys.push((scheme, tree_key(&seed, scheme, n, 0).unwrap().0))
                }
            }
        }
        // Kept out of order, to show the order is not theirs.
        let kept = keys
            .iter()
            .rev()
            .filter(|(scheme, _)| *scheme != SchemeId::Ed25519)
            .map(|(scheme, key)| SchemeKey {
                scheme: *scheme,
                key: PublicBytes(key.clone()),
            })
            .collect();
        let sub = SubAccount {
            index: n,
            label: None,
            ed25519,
            keys: kept,
            opened: Vec::new(),
            closed: Vec::new(),
            default: None,
            key_defaults: Vec::new(),
        };
        (sub, keys)
    }

    #[test]
    fn every_kind_is_where_it_is_made_directly() {
        for n in [0, 1] {
            let (sub, keys) = sub(n);
            let mut expected = vec![
                Candidate {
                    kind: SeedKind::Key,
                    address: sub.ed25519,
                    account: None,
                },
                Candidate {
                    kind: SeedKind::Signer,
                    address: programmatic_signer_address(&sub.ed25519),
                    account: None,
                },
            ];
            for (scheme, key) in &keys {
                expected.push(Candidate {
                    kind: SeedKind::Vector { scheme: *scheme },
                    address: wallet_address(&PROGRAM_ID, *scheme, key).unwrap(),
                    account: Some(address(&PROGRAM_ID, *scheme, key).unwrap()),
                });
            }
            assert_eq!(candidates(&sub, &PROGRAM_ID).unwrap(), expected, "sub {n}");
        }
        // Different sub-accounts are different wallets, but for the
        // Winternitz key, which is the same test key in both.
        let zero = candidates(&sub(0).0, &PROGRAM_ID).unwrap();
        let one = candidates(&sub(1).0, &PROGRAM_ID).unwrap();
        let winternitz = SeedKind::Vector {
            scheme: SchemeId::Winternitz,
        };
        for (a, b) in zero.iter().zip(&one).filter(|(a, _)| a.kind != winternitz) {
            assert_ne!(a.address, b.address);
        }
    }

    #[test]
    fn the_order_is_key_signer_then_schemes() {
        let (sub, _) = sub(0);
        let kinds: Vec<SeedKind> = candidates(&sub, &PROGRAM_ID)
            .unwrap()
            .into_iter()
            .map(|candidate| candidate.kind)
            .collect();
        assert_eq!(
            kinds,
            vec![
                SeedKind::Key,
                SeedKind::Signer,
                SeedKind::Vector {
                    scheme: SchemeId::Ed25519
                },
                SeedKind::Vector {
                    scheme: SchemeId::Falcon512
                },
                SeedKind::Vector {
                    scheme: SchemeId::MlDsa44
                },
                SeedKind::Vector {
                    scheme: SchemeId::Winternitz
                },
                SeedKind::Vector {
                    scheme: SchemeId::Xmss
                },
            ]
        );
    }

    #[test]
    fn a_scheme_with_no_key_kept_is_left_out() {
        let (mut sub, _) = sub(1);
        sub.keys
            .retain(|kept| kept.scheme != SchemeId::MlDsa44 && kept.scheme != SchemeId::Winternitz);
        let kinds: Vec<SeedKind> = candidates(&sub, &PROGRAM_ID)
            .unwrap()
            .into_iter()
            .map(|candidate| candidate.kind)
            .collect();
        assert_eq!(
            kinds,
            vec![
                SeedKind::Key,
                SeedKind::Signer,
                SeedKind::Vector {
                    scheme: SchemeId::Ed25519
                },
                SeedKind::Vector {
                    scheme: SchemeId::Falcon512
                },
                SeedKind::Vector {
                    scheme: SchemeId::Xmss
                },
            ]
        );

        sub.keys.clear();
        assert_eq!(candidates(&sub, &PROGRAM_ID).unwrap().len(), 3);
    }

    #[test]
    fn a_kept_key_that_is_no_key_is_an_error() {
        let (mut sub, _) = sub(0);
        sub.keys[0].key = PublicBytes(vec![1, 2, 3]);
        assert!(candidates(&sub, &PROGRAM_ID).is_err());
    }
}
