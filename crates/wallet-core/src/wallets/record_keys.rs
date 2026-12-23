//! The key behind a wallet record, and the address the wallet is known by.

use crate::error::SignError;
use crate::keys::signer::{KeypairSigner, WalletSigner};
use crate::wallets::programmatic::programmatic_signer_address;
use crate::wallets::record::{Authority, KeyPhrase, Protocol, WalletKind, WalletRecord};
use crate::wallets::vector;
use solana_pubkey::Pubkey;
use wallet_vault::{SecretBytes, SecretString};

impl WalletRecord {
    /// The Ed25519 key of a hot wallet.
    pub fn signer(&self) -> Result<KeypairSigner, SignError> {
        match &self.kind {
            WalletKind::Keypair { secret_seed, .. } => KeypairSigner::from_seed(&secret_seed.0),
            WalletKind::Seed {
                mnemonic,
                passphrase,
                path,
                ..
            } => {
                let pass = passphrase
                    .as_ref()
                    .map(|value| value.0.as_str())
                    .unwrap_or("");
                let path = if path.is_empty() {
                    "m/44'/501'/0'/0'"
                } else {
                    path.as_str()
                };
                crate::keys::derive::keypair_at(&mnemonic.0, pass, path)
                    .map(KeypairSigner::from_keypair)
                    .map_err(|err| SignError::Message(err.to_string()))
            }
            // A typed signer's key makes no Ed25519 signature: see
            // `typed_signer_key`.
            WalletKind::Offline { .. }
            | WalletKind::Hardware { .. }
            | WalletKind::TypedSigner { .. }
            | WalletKind::Programmatic { .. }
            | WalletKind::Squads { .. } => Err(SignError::CannotSign),
        }
    }

    /// Note on a wallet that keeps its words whether they make its address:
    /// see [`WalletKind::Seed`]'s `wrong_key`. Its key is derived, which
    /// takes a few milliseconds; any other wallet costs nothing.
    pub(crate) fn check_key(&mut self) {
        if !matches!(self.kind, WalletKind::Seed { .. }) {
            return;
        }
        let made = self.signer().ok().map(|signer| signer.pubkey());
        if let WalletKind::Seed {
            pubkey: Some(pubkey),
            wrong_key,
            ..
        } = &mut self.kind
        {
            *wrong_key = made != Some(*pubkey);
        }
    }

    /// The address this wallet is known by: where its funds are and what a
    /// program sees acting. A smart account that is not on this network, or
    /// was not seen created yet, has none.
    pub fn address(&self) -> Option<Pubkey> {
        match &self.kind {
            WalletKind::Offline { pubkey, .. } | WalletKind::Hardware { pubkey, .. } => {
                Some(*pubkey)
            }
            WalletKind::Squads { vault, .. } => {
                self.kind.squad_absence().is_none().then_some(*vault)
            }
            WalletKind::TypedSigner { .. } => self.kind.typed_signer()?.address(),
            WalletKind::Programmatic { protocol, .. } => match protocol {
                Protocol::Ed25519Signer { authority, .. } => {
                    Some(programmatic_signer_address(authority))
                }
                Protocol::Vector { program, .. } => {
                    let (scheme, key) = self.kind.vector_settings()?.named_by();
                    vector::wallet_address(program, scheme, key).ok()
                }
            },
            WalletKind::Keypair { pubkey, .. } | WalletKind::Seed { pubkey, .. } => {
                pubkey.or_else(|| self.signer().ok().map(|signer| signer.pubkey()))
            }
        }
    }

    /// A Vector wallet's account: the program's account that keeps its key
    /// and nonce, and that an `Advance` lists. Its funds are not there but at
    /// [`address`](Self::address), the account's system PDA.
    pub fn vector_account(&self) -> Option<Pubkey> {
        self.kind.vector_account()
    }

    /// The same record with no secret in it, for the list kept outside the
    /// vault: keys, seed phrases and prepared next keys are left empty, and
    /// a hot wallet's address is written in, since it can no longer be
    /// derived. It cannot sign.
    pub fn without_secrets(&self) -> WalletRecord {
        let address = self.address();
        let mut copy = self.clone();
        // The record's own fields hold no secret: a wallet's source names an
        // account, and no seed. Whether it is offered stays, so the picker
        // lists the same wallets while the vault is locked.
        let WalletRecord {
            id: _,
            label: _,
            tags: _,
            kind: _,
            source: _,
            offered: _,
            refill_fees: _,
        } = &copy;
        // Every field is named, with no `..`: a field added to any kind has
        // to be sorted here into secret or not before this builds.
        match &mut copy.kind {
            WalletKind::Keypair {
                secret_seed,
                pubkey,
            } => {
                *secret_seed = SecretBytes(Vec::new());
                *pubkey = address;
            }
            WalletKind::Seed {
                mnemonic,
                passphrase,
                path: _,
                pubkey,
                wrong_key: _,
            } => {
                *mnemonic = SecretString(String::new());
                *passphrase = None;
                *pubkey = address;
            }
            WalletKind::TypedSigner {
                scheme: _,
                key: _,
                bump: _,
                secret,
                elsewhere: _,
            } => *secret = SecretBytes(Vec::new()),
            WalletKind::Programmatic {
                protocol,
                authority,
                fee_payer: _,
            } => {
                match protocol {
                    Protocol::Ed25519Signer {
                        authority: _,
                        nonce: _,
                    } => {}
                    Protocol::Vector {
                        scheme: _,
                        program: _,
                        key: _,
                        origin: _,
                        next_pubkey: _,
                        next_secret,
                        retired_secret,
                        phrase,
                    } => {
                        *next_secret = None;
                        *retired_secret = None;
                        // The number of the key, whether it was restored and
                        // how many recovery leaves it spent are no secret;
                        // the words are.
                        if let Some(KeyPhrase {
                            words,
                            index: _,
                            restored: _,
                            recovery_spent: _,
                        }) = phrase
                        {
                            *words = SecretString(String::new());
                        }
                    }
                }
                match authority {
                    Authority::Held {
                        secret,
                        next_leaf: _,
                    } => *secret = SecretBytes(Vec::new()),
                    Authority::Wallet { wallet: _ } | Authority::Outside => {}
                }
            }
            WalletKind::Offline {
                pubkey: _,
                fee_payer: _,
                durable_nonce: _,
                nonce_network,
                default_path: _,
            }
            | WalletKind::Hardware {
                vendor: _,
                pubkey: _,
                path: _,
                device: _,
                seen: _,
                fee_payer: _,
                durable_nonce: _,
                nonce_network,
                default_path: _,
            } => {
                // An old one has its RPC's path, where an API key can be.
                *nonce_network = nonce_network
                    .as_deref()
                    .map(crate::Cluster::stored_network_key);
            }
            WalletKind::Squads {
                program: _,
                multisig: _,
                vault: _,
                members: _,
                threshold: _,
                permissions: _,
                time_lock: _,
                config_authority: _,
                rent_collector: _,
                member_wallet: _,
                approves_with: _,
                approval_nonce: _,
                fee_payer: _,
                network: _,
                pending: _,
                elsewhere: _,
            } => {}
        }
        copy
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_vector_wallet_is_known_by_its_system_pda_and_holds_no_key_of_that_address() {
        use crate::wallets::record::Authority;
        use crate::wallets::vector::SchemeId;
        let program = Pubkey::new_from_array([2; 32]);
        let wallet = WalletRecord::vector(
            "Vector",
            SchemeId::Ed25519,
            program,
            vec![7; 32],
            Authority::Outside,
        );
        let account = vector::address(&program, SchemeId::Ed25519, &[7; 32]).unwrap();
        assert_eq!(wallet.vector_account(), Some(account));
        assert_eq!(
            wallet.address(),
            Some(vector::system_pda_under(&program, &account))
        );
        assert!(matches!(wallet.signer(), Err(SignError::CannotSign)));
        // A key of the wrong length names no account, so the record has no address.
        let broken = WalletRecord::vector(
            "Vector",
            SchemeId::Ed25519,
            program,
            vec![7; 31],
            Authority::Outside,
        );
        assert_eq!(broken.address(), None);
        assert_eq!(broken.vector_account(), None);
    }

    #[test]
    fn a_hot_wallet_signs_with_its_key_and_an_offline_one_cannot() {
        let signer = KeypairSigner::new_random();
        let wallet = WalletRecord::from_keypair_seed("hot", signer.seed_bytes());
        assert_eq!(wallet.signer().unwrap().pubkey(), signer.pubkey());
        assert_eq!(wallet.address(), Some(signer.pubkey()));
        assert!(matches!(
            WalletRecord::offline("cold", Pubkey::new_from_array([1; 32])).signer(),
            Err(SignError::CannotSign)
        ));
    }
}
