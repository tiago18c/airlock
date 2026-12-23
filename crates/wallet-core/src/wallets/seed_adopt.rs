//! Grouping the wallets of a format 3 vault into accounts, once, as the
//! vault is brought up to format 4.
//!
//! Before accounts, every wallet made from a recovery phrase kept its own
//! copy of the words. [`adopt_seeds`] makes each phrase an account that keeps
//! its seed, and takes into it the wallets made from it, each of which then
//! keeps its own key and a `source`, as a wallet added from an account does.
//!
//! Nothing is taken on trust. A wallet is taken in only when the key the
//! account makes for it is the key it has: its address, or for a Vector
//! wallet the key it signs with. Any other record is left exactly as it was,
//! words and all, and still signs as before. So the upgrade never fails and
//! never loses a key: at worst a wallet stays standalone.
//!
//! Wallet ids do not change, so whatever names a wallet by its id (fee
//! payers, members, authorities, the selection, the address book) holds.

use crate::ids::{SeedId, WalletId};
use crate::keys::derive::{sub_account_of, sub_account_path, Bip39Seed};
use crate::wallets::record::{Authority, KeyPhrase, Protocol, WalletKind, WalletRecord};
use crate::wallets::seed_status::candidates;
use crate::wallets::seeds::{SeedKind, SeedMark, SeedRecord, SeedSource, SubAccount};
use crate::wallets::vault::VaultData;
use crate::wallets::vector::{mend_falcon512, tree_key, SchemeId};
use std::collections::HashMap;
use wallet_vault::{SecretBytes, SecretString};
use zeroize::Zeroizing;

/// The path a seed wallet with none was made at, as its signer reads it.
const FIRST_PATH: &str = "m/44'/501'/0'/0'";

/// Group the wallets made from recovery phrases into accounts. See the
/// module's documentation. Run once, on a vault read from format 3.
pub(crate) fn adopt_seeds(data: &mut VaultData) {
    let VaultData { wallets, seeds, .. } = data;
    let mut grouping = Grouping {
        seeds,
        keys: HashMap::new(),
    };
    for wallet in wallets.iter_mut() {
        if wallet.source.is_some() {
            continue;
        }
        let adopted = match &wallet.kind {
            WalletKind::Seed { .. } => grouping.adopt_seed_wallet(wallet),
            WalletKind::Programmatic { .. } => grouping.adopt_phrase_vector(wallet),
            WalletKind::Offline { .. }
            | WalletKind::Keypair { .. }
            | WalletKind::Hardware { .. }
            | WalletKind::TypedSigner { .. }
            | WalletKind::Squads { .. } => None,
        };
        if let Some(source) = adopted {
            wallet.source = Some(source);
        }
    }
    // The Key's signer and Vector · Ed25519 wallet, once every Key is known.
    for wallet in wallets.iter_mut() {
        if wallet.source.is_some() {
            continue;
        }
        if let Some(source) = grouping.adopt_key_contract(wallet) {
            wallet.source = Some(source);
        }
    }
}

/// The accounts as they are being made, and the wallets that became a Key.
struct Grouping<'a> {
    seeds: &'a mut Vec<SeedRecord>,
    /// Each wallet that became the Key of an account, with where.
    keys: HashMap<WalletId, (SeedId, u32)>,
}

impl Grouping<'_> {
    /// A `WalletKind::Seed` record whose words make its own address becomes
    /// a key of its account, with no words: the Key of its number when its
    /// path is `m/44'/501'/n'/0'`, a wallet of that number that keeps its
    /// path at the other two presets, and at any other path a wallet of the
    /// account and of no number, that keeps its path (D23). Answers its
    /// source when it did.
    fn adopt_seed_wallet(&mut self, wallet: &mut WalletRecord) -> Option<SeedSource> {
        let WalletKind::Seed {
            mnemonic,
            passphrase,
            path,
            pubkey: _,
            wrong_key: _,
        } = &wallet.kind
        else {
            return None;
        };
        let pass = passphrase
            .as_ref()
            .map(|value| value.0.as_str())
            .unwrap_or("");
        let seed = Bip39Seed::from_phrase(&mnemonic.0, pass).ok()?;
        let path = if path.is_empty() {
            FIRST_PATH.to_string()
        } else {
            path.trim().to_string()
        };
        let (secret, derived) = seed.ed25519_at(&path).ok()?;
        let secret = Zeroizing::new(secret);
        if wallet.address() != Some(derived) {
            return None;
        }
        let Some(sub) = sub_account_of(&path) else {
            let account = self.account_of(&seed)?;
            keep_key(wallet, &secret, derived);
            return Some(SeedSource::other_path(account, path));
        };
        // The Key of a number is the key at `m/44'/501'/n'/0'`. A wallet at
        // another path of that number is taken in with its path, beside the
        // Key and not in its place.
        let own_path = (path != sub_account_path(sub)).then_some(path);
        let account = self.account_of(&seed)?;
        if own_path.is_none() {
            if self.taken(account, sub, SeedKind::Key) {
                return None;
            }
            self.open(account, &seed, sub, Some(SeedKind::Key))?;
            self.keys.insert(wallet.id, (account, sub));
        } else {
            self.open(account, &seed, sub, None)?;
        }
        keep_key(wallet, &secret, derived);
        Some(SeedSource {
            seed: account,
            sub,
            path: own_path,
        })
    }

    /// A Vector wallet that keeps the words its keys are made from, whose
    /// key now is the one those words make at its number, becomes a wallet
    /// of the account at number 0. XMSS keeps its phrase with no words, for
    /// its number and whether it was restored; any other scheme drops it.
    fn adopt_phrase_vector(&mut self, wallet: &mut WalletRecord) -> Option<SeedSource> {
        let WalletKind::Programmatic {
            protocol:
                Protocol::Vector {
                    scheme,
                    key,
                    phrase: Some(phrase),
                    ..
                },
            authority: Authority::Held { secret, .. },
            ..
        } = &wallet.kind
        else {
            return None;
        };
        let scheme = *scheme;
        if phrase.words.0.is_empty() {
            return None;
        }
        // Where a phrase wallet's keys sit in the tree: at number 0 with no
        // passphrase, key `index` for a scheme whose key moves on. Ed25519's
        // only key is 0.
        let index = match scheme {
            SchemeId::Ed25519 => (phrase.index == 0).then_some(0)?,
            SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => {
                phrase.index
            }
        };
        let seed = Bip39Seed::from_phrase(&phrase.words.0, "").ok()?;
        let (now_public, now_secret) = tree_key(&seed, scheme, 0, index).ok()?;
        // An earlier version could keep a Falcon-512 key written wrong, which
        // the words no longer make.
        let mended = match scheme {
            SchemeId::Falcon512 => Some(mend_falcon512(&now_public, &secret.0)?),
            SchemeId::Ed25519 | SchemeId::MlDsa44 | SchemeId::Xmss | SchemeId::Mayo2 => None,
        };
        let kept = mended.as_deref().unwrap_or(&secret.0);
        if now_secret.as_slice() != kept.as_slice() {
            return None;
        }
        // The key the account was made with, which names it for life.
        let first = if index == 0 {
            now_public
        } else {
            tree_key(&seed, scheme, 0, 0).ok()?.0
        };
        if first != key.0 {
            return None;
        }
        let kind = SeedKind::Vector { scheme };
        let account = self.account_of(&seed)?;
        if self.taken(account, 0, kind) {
            return None;
        }
        self.open(account, &seed, 0, Some(kind))?;
        if scheme != SchemeId::Ed25519 {
            if let Some(open) = self.sub_mut(account, 0) {
                open.keep_key(scheme, first);
            }
        }
        if let WalletKind::Programmatic {
            protocol: Protocol::Vector { phrase, .. },
            ..
        } = &mut wallet.kind
        {
            *phrase = match scheme {
                SchemeId::Xmss => phrase.take().map(|kept| KeyPhrase {
                    words: SecretString(String::new()),
                    index: kept.index,
                    restored: kept.restored,
                    recovery_spent: kept.recovery_spent,
                }),
                SchemeId::Ed25519 | SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Mayo2 => {
                    None
                }
            };
        }
        Some(SeedSource {
            seed: account,
            sub: 0,
            path: None,
        })
    }

    /// A programmatic signer or Vector · Ed25519 wallet whose authority is a
    /// wallet that became a Key, at the address the account gives that kind
    /// there, is taken in beside it.
    fn adopt_key_contract(&mut self, wallet: &WalletRecord) -> Option<SeedSource> {
        let WalletKind::Programmatic {
            protocol,
            authority: Authority::Wallet { wallet: authority },
            ..
        } = &wallet.kind
        else {
            return None;
        };
        let (kind, program) = match protocol {
            Protocol::Ed25519Signer { .. } => {
                (SeedKind::Signer, crate::wallets::vector::PROGRAM_ID)
            }
            Protocol::Vector {
                scheme, program, ..
            } => match scheme {
                SchemeId::Ed25519 => (SeedKind::Vector { scheme: *scheme }, *program),
                SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => {
                    return None
                }
            },
        };
        let (account, sub) = *self.keys.get(authority)?;
        // Only the Key's own address is read: the other schemes' keys are
        // not needed, and an ML-DSA-44 key takes a moment to expand.
        let open = SubAccount {
            keys: Vec::new(),
            ..self.sub_mut(account, sub)?.clone()
        };
        let address = candidates(&open, &program)
            .ok()?
            .into_iter()
            .find(|candidate| candidate.kind == kind)?
            .address;
        if wallet.address() != Some(address) {
            return None;
        }
        if self.taken(account, sub, kind) {
            return None;
        }
        self.sub_mut(account, sub)?.note_opened(kind);
        Some(SeedSource {
            seed: account,
            sub,
            path: None,
        })
    }

    /// The account of `seed`: the one with its mark, or a new one, named by
    /// the order accounts are made in.
    fn account_of(&mut self, seed: &Bip39Seed) -> Option<SeedId> {
        let mark = SeedMark(seed.mark());
        if let Some(known) = self.seeds.iter_mut().find(|record| record.mark == mark) {
            if known.secret.is_none() {
                known.secret = Some(SecretBytes(seed.as_bytes().to_vec()));
            }
            return Some(known.id);
        }
        let label = format!("Recovery phrase {}", self.seeds.len() + 1);
        let record = SeedRecord::new(&label, seed, false).ok()?;
        let id = record.id;
        self.seeds.push(record);
        Some(id)
    }

    /// Open number `sub` of the account when it is not, and note `kind`
    /// there, when the wallet taken in is one of its kinds.
    fn open(
        &mut self,
        account: SeedId,
        seed: &Bip39Seed,
        sub: u32,
        kind: Option<SeedKind>,
    ) -> Option<()> {
        if self.sub_mut(account, sub).is_none() {
            let open = SubAccount::new(seed, sub).ok()?;
            self.record_mut(account)?.insert_sub(open);
        }
        if let Some(kind) = kind {
            self.sub_mut(account, sub)?.note_opened(kind);
        }
        Some(())
    }

    fn record_mut(&mut self, account: SeedId) -> Option<&mut SeedRecord> {
        self.seeds.iter_mut().find(|record| record.id == account)
    }

    fn sub_mut(&mut self, account: SeedId, sub: u32) -> Option<&mut SubAccount> {
        self.record_mut(account)?.sub_mut(sub)
    }

    /// Whether a wallet of `kind` was taken in at that number already: the
    /// first of two takes it, and the other is left as it is. Every kind
    /// taken in is noted in `opened`.
    fn taken(&mut self, account: SeedId, sub: u32, kind: SeedKind) -> bool {
        self.sub_mut(account, sub)
            .is_some_and(|open| open.opened.contains(&kind))
    }
}

/// Make `wallet` keep the key its words gave, checked against its address,
/// in place of the words.
fn keep_key(wallet: &mut WalletRecord, secret: &[u8; 32], derived: solana_pubkey::Pubkey) {
    wallet.kind = WalletKind::Keypair {
        secret_seed: SecretBytes(secret.to_vec()),
        pubkey: Some(derived),
    };
}

#[cfg(test)]
#[path = "seed_adopt_tests.rs"]
mod tests;
