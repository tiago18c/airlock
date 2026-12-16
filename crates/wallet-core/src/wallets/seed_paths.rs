//! Wallets made from a recovery phrase at a path of the person's own.
//!
//! Add wallet makes a wallet of each path ticked when the words are kept
//! with each wallet. At one of the presets (`m/44'/501'/n'/0'`,
//! `m/44'/501'/n'`, `m/44'/501'`) that wallet stays standalone and keeps
//! its words, as before accounts. At any other path it is of the phrase's
//! account and of none of its numbers (D23), as the upgrade from format 3
//! makes it: its record keeps the key it signs with, names its account and
//! its path in `source`, and keeps no words, so the phrase is in the vault
//! once, as its account's seed.

use crate::book::address_book::Origin;
use crate::ids::WalletId;
use crate::keys::derive::{sub_account_of, Bip39Seed};
use crate::wallets::import::NewSigner;
use crate::wallets::record::WalletKind;
use crate::wallets::roster::RosterError;
use crate::wallets::seeds::SeedSource;
use crate::wallets::vault::VaultData;
use zeroize::Zeroizing;

/// Whether a wallet made from a phrase at `path` is of the phrase's account
/// at no number: `path` is none of the presets.
pub fn of_no_number(path: &str) -> bool {
    sub_account_of(path).is_none()
}

impl VaultData {
    /// Add the wallets of `signers`, made from the words of `seed` kept with
    /// each wallet, as Add wallet does. One at a preset is stored as it is.
    /// One at any other path is taken into the account of `seed` (the one
    /// here with its mark, or a new one named `account_label`, with number 0
    /// open), keeping the key `seed` gives at its path once that key is
    /// checked against its address, and no words.
    ///
    /// All of them or none: a wallet already here, or one whose key `seed`
    /// does not give at its path, refuses the whole call and changes
    /// nothing. Answers the ids of the wallets taken into the account.
    pub fn add_phrase_wallets(
        &mut self,
        account_label: &str,
        seed: &Bip39Seed,
        signers: &[NewSigner],
    ) -> Result<Vec<WalletId>, RosterError> {
        let mut next = self.clone();
        let mut stored = Vec::with_capacity(signers.len());
        let mut taken = Vec::new();
        for signer in signers {
            let path = match &signer.wallet.kind {
                WalletKind::Seed { path, .. } if of_no_number(path) => path.trim().to_string(),
                WalletKind::Seed { .. }
                | WalletKind::Keypair { .. }
                | WalletKind::Offline { .. }
                | WalletKind::Hardware { .. }
                | WalletKind::TypedSigner { .. }
                | WalletKind::Programmatic { .. }
                | WalletKind::Squads { .. } => {
                    stored.push(signer.clone());
                    continue;
                }
            };
            let (secret, derived) = seed
                .ed25519_at(&path)
                .map_err(|err| RosterError::Derive(err.to_string()))?;
            let secret = Zeroizing::new(secret);
            if derived != signer.pubkey || signer.wallet.address() != Some(derived) {
                return Err(RosterError::Derive(format!(
                    "The recovery phrase does not give {} at {path}.",
                    signer.pubkey
                )));
            }
            let account = next.add_seed(account_label, seed, false)?;
            next.open_sub(account, 0)?;
            let mut wallet = signer.wallet.clone();
            wallet.kind = WalletKind::Keypair {
                secret_seed: wallet_vault::SecretBytes(secret.to_vec()),
                pubkey: Some(derived),
            };
            wallet.source = Some(SeedSource::other_path(account, path));
            taken.push(wallet.id);
            stored.push(NewSigner {
                wallet,
                pubkey: derived,
                label: signer.label.clone(),
                origin: Origin::Derived,
            });
        }
        next.add_signers(&stored)?;
        *self = next;
        Ok(taken)
    }
}

#[cfg(test)]
#[path = "seed_paths_tests.rs"]
mod tests;
