//! The wallets in the vault: listing them, adding and removing them, and how
//! each one signs.

use super::*;
use crate::state::forms::{GeneratedKey, MadeHere};
use wallet_core::squads::{SquadConfig, SquadNetwork};
use wallet_core::vector::RotationError;
use wallet_core::{Bip39Seed, SeedId, SeedKind, SeedWallets};

impl Session {
    /// Accounts this device can act as: the ones it holds a key for, and its
    /// programmatic signers and Squads vaults. Before there is a vault the
    /// list comes from the address-book entries tied to a wallet.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn shareable_accounts(&self) -> Vec<wallet_core::ShareableAccount> {
        self.track_wallets();
        let core = self.core();
        // Wallets first, then workspace: the order the core takes them in.
        core.with_wallets(|data| {
            core.with_workspace(|workspace| wallet_core::shareable_accounts(data, workspace))
        })
    }

    /// The hardware wallet vendors Add wallet offers. Settings turns on the
    /// ones whose v1 support is a pre-release build.
    pub fn hardware_offered(&self) -> Vec<wallet_core::HardwareVendor> {
        use wallet_core::HardwareVendor;
        let _ = self.settings.read();
        let hub = self.core().ports().devices.clone();
        let cables = hub.as_ref().is_some_and(|hub| hub.opens_cables());
        let seed_vault = hub.as_ref().is_some_and(|hub| hub.seed_vault().is_some());
        self.core()
            .with_workspace(wallet_core::hardware::offered)
            .into_iter()
            .filter(|vendor| match vendor {
                HardwareVendor::SeedVault => seed_vault,
                HardwareVendor::Ledger | HardwareVendor::Trezor => cables || hub.is_none(),
                HardwareVendor::Keystone => true,
            })
            .collect()
    }

    /// Whether `tx` asks a programmatic signer or a Squads vault of this
    /// vault to sign, and how to rebuild it if so. Before there is a vault
    /// there are no wallets, so it finds nothing.
    pub fn plan_adaptation(
        &self,
        tx: &wallet_core::DecodedTx,
    ) -> Result<Option<wallet_core::adapt::AdaptPlan>, wallet_core::adapt::AdaptError> {
        self.plan_adaptation_allowing(tx, &[])
    }

    /// [`Self::plan_adaptation`] for a transaction about to be built. An
    /// XMSS key this device holds must sign with a leaf it has not used, and
    /// the wrap names that leaf, so the plan takes this device's own count
    /// of each such key where it is above the chain's, while the account
    /// still holds that key ([`wallet_flows::adapt::raise_local_leaf_floors`]).
    /// Locked, the count cannot be read, and the chain's stands: signing then
    /// refuses a leaf this device has used, and says which leaf to build for.
    pub fn plan_rebuild(
        &self,
        tx: &wallet_core::DecodedTx,
    ) -> Result<Option<wallet_core::adapt::AdaptPlan>, wallet_core::adapt::AdaptError> {
        let Some(mut plan) = self.plan_adaptation(tx)? else {
            return Ok(None);
        };
        if self.is_unlocked() {
            self.command(|core| {
                core.with_vault_and_marks(|vault, marks| {
                    if let Ok(data) = wallet_core::Vault::data(vault) {
                        wallet_flows::adapt::raise_local_leaf_floors(
                            &mut plan,
                            &data.wallets,
                            marks,
                        );
                    }
                })
            });
        }
        Ok(Some(plan))
    }

    /// [`Self::plan_adaptation`], also taking `one_time` for keys made here
    /// in place of a site's one-time keys, besides those already made.
    pub fn plan_adaptation_allowing(
        &self,
        tx: &wallet_core::DecodedTx,
        one_time: &[Pubkey],
    ) -> Result<Option<wallet_core::adapt::AdaptPlan>, wallet_core::adapt::AdaptError> {
        let mut made_here = self.made_here_pubkeys();
        made_here.extend_from_slice(one_time);
        self.core().with_wallets(|data| {
            let Some(data) = data else {
                return Ok(None);
            };
            // The acting wallet pays when the wallet asked to sign names nobody.
            wallet_core::adapt::plan_adaptation_with(
                tx,
                &data.wallets,
                data.chosen_wallet(),
                &made_here,
            )
        })
    }

    /// Keep each key of `keys`, made in place of the site's one-time key it
    /// is paired with, as a key of this device until the app closes.
    pub fn keep_made_here<'k>(
        &self,
        keys: impl IntoIterator<Item = (Pubkey, &'k wallet_core::KeypairSigner)>,
    ) {
        let mut made_here = self.forms.sign.made_here;
        made_here
            .write()
            .extend(keys.into_iter().map(|(replaces, key)| MadeHere {
                replaces,
                key: GeneratedKey::from_signer(key),
            }));
    }

    fn made_here_pubkeys(&self) -> Vec<Pubkey> {
        self.forms
            .sign
            .made_here
            .read()
            .iter()
            .map(|made| made.key.pubkey)
            .collect()
    }

    /// The wallets that vote for `multisig` from this device, acting member
    /// first, and the durable nonce its row names for approving together.
    pub fn chosen_members(
        &self,
        multisig: WalletId,
        state: &wallet_core::squads::SquadState,
    ) -> (Vec<wallet_core::proposals::ChosenMember>, Option<Pubkey>) {
        self.track_wallets();
        self.core().with_wallets(|data| {
            let Some(data) = data else {
                return (Vec::new(), None);
            };
            let nonce = data
                .wallets
                .iter()
                .find(|wallet| wallet.id == multisig)
                .and_then(|wallet| match &wallet.kind {
                    WalletKind::Squads { approval_nonce, .. } => *approval_nonce,
                    _ => None,
                });
            let chosen = wallet_core::proposals::chosen_members(&data.wallets, multisig, state);
            (chosen, nonce)
        })
    }

    /// Whether the fee payer `tx` names could be replaced by a hot wallet
    /// of this vault: the one set for the wallet asked to sign, or the one
    /// the app is acting as.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn plan_payer_swap(
        &self,
        tx: &wallet_core::DecodedTx,
    ) -> Option<wallet_core::adapt::PayerSwap> {
        self.track_wallets();
        self.core().with_wallets(|data| {
            let data = data?;
            wallet_core::adapt::plan_payer_swap(tx, &data.wallets, data.chosen_wallet())
        })
    }

    /// Store what `add` decides in the vault and let `name` write it in the
    /// address book. Nothing is kept if either save fails.
    fn enroll<T>(
        &self,
        command: &'static str,
        add: impl FnOnce(&mut VaultData) -> Result<T, RosterError>,
        name: impl FnOnce(&mut AddressBook, &T),
    ) -> Result<T, EnrollError> {
        let stored = self.command(|core| core.enroll(command, add, name));
        let mut shown = self.save_error;
        match &stored {
            Ok(_) => shown.set(None),
            Err(EnrollError::Save(err)) => shown.set(Some(format!("Could not save: {err}"))),
            Err(_) => {}
        }
        stored
    }

    /// Store several signers with one vault save and one address-book save.
    pub fn add_signers(&self, signers: Vec<NewSigner>) -> Result<(), EnrollError> {
        self.enroll(
            "add_signers",
            |data| data.add_signers(&signers),
            |book, _| wallet_core::name_signers(book, &signers),
        )
    }

    /// Store the wallets made from a recovery phrase whose words are kept
    /// with each wallet, as Add wallet does, with one vault save and one
    /// address-book save. A wallet at a path of the person's own goes into
    /// the phrase's account, made named `label` when it is not here: see
    /// `VaultData::add_phrase_wallets`. The words become a seed at once.
    pub fn add_phrase_wallets(
        &self,
        label: &str,
        phrase: &str,
        passphrase: &str,
        signers: Vec<NewSigner>,
    ) -> Result<(), EnrollError> {
        let seed = seed_of_words(phrase, passphrase)?;
        self.enroll(
            "add_phrase_wallets",
            |data| data.add_phrase_wallets(label, &seed, &signers),
            |book, _| wallet_core::name_signers(book, &signers),
        )
        .map(|_| ())
    }

    /// Addresses this device can sign for: the vault's keys, which sign once
    /// it is unlocked, and the keypairs Build made for this run of the app.
    pub fn local_signer_pubkeys(&self) -> Vec<Pubkey> {
        let mut keys = (self.wallets)().local_signer_pubkeys.clone();
        keys.extend(
            self.forms
                .build
                .generated
                .read()
                .iter()
                .map(|key| key.pubkey),
        );
        keys.extend(self.made_here_pubkeys());
        keys
    }

    /// Keys on hardware wallets of this vault, with their vendor, locked or
    /// not. They sign on the device.
    pub fn local_device_keys(&self) -> Vec<(Pubkey, wallet_core::HardwareVendor)> {
        (self.wallets)().local_device_keys.clone()
    }

    /// Every wallet address this device knows, including offline ones.
    pub fn known_wallet_pubkeys(&self) -> Vec<Pubkey> {
        self.track_wallets();
        self.core().with_wallets(|data| {
            data.map(|data| {
                data.wallets
                    .iter()
                    .filter_map(|wallet| wallet.address())
                    .collect()
            })
            .unwrap_or_default()
        })
    }

    /// A signer for each key `wire` asks for that the unlocked vault holds or
    /// Build made. The rest stay as they are in their records.
    pub fn local_signers_for(&self, wire: &[u8]) -> Vec<KeypairSigner> {
        self.track_wallets();
        let asked = wallet_core::keys_asked_for(wire).unwrap_or_default();
        let generated = self.forms.build.generated.read().clone();
        let mut signers: Vec<KeypairSigner> = self.core().with_vault(|vault| {
            Vault::data(vault)
                .map(|data| {
                    data.wallets
                        .iter()
                        .filter(|wallet| wallet.address().is_some_and(|key| asked.contains(&key)))
                        .filter_map(|wallet| wallet.signer().ok())
                        .collect()
                })
                .unwrap_or_default()
        });
        let is_asked =
            |key: &KeypairSigner| asked.contains(&wallet_core::WalletSigner::pubkey(key));
        signers.extend(generated.iter().map(GeneratedKey::signer).filter(is_asked));
        let made_here = self.forms.sign.made_here.read().clone();
        signers.extend(
            made_here
                .iter()
                .map(|made| made.key.signer())
                .filter(is_asked),
        );
        signers
    }

    /// A signer for each typed signer wallet `wire` asks a signature of, an
    /// ML-DSA-44 key that signs a v2 transaction for its own address
    /// (SIMD-0759), from the unlocked vault. Empty for any other transaction.
    pub fn typed_signers_for(&self, wire: &[u8]) -> Vec<wallet_core::MlDsa44Signer> {
        self.track_wallets();
        let asked = wallet_core::keys_asked_for(wire).unwrap_or_default();
        self.core().with_vault(|vault| {
            Vault::data(vault)
                .map(|data| {
                    data.wallets
                        .iter()
                        .filter(|wallet| wallet.kind.typed_signer().is_some())
                        .filter(|wallet| wallet.address().is_some_and(|key| asked.contains(&key)))
                        .filter_map(|wallet| wallet.typed_signer_key().ok())
                        .collect()
                })
                .unwrap_or_default()
        })
    }

    /// The typed signers of the vault, by address: what a transaction one
    /// of them signs or pays for is built with. Public keys only, so the
    /// copy kept while the vault is locked answers too.
    pub fn typed_signers(&self) -> wallet_core::TypedSigners {
        self.track_wallets();
        self.core()
            .with_wallets(|data| data.map(|data| data.typed_signers()).unwrap_or_default())
    }

    /// Vector accounts whose key this device holds, which sign once the vault
    /// is unlocked. Empty for a scheme this build cannot sign with. No key is built,
    /// so a screen may ask on every render.
    pub fn local_vector_accounts(&self) -> Vec<Pubkey> {
        (self.wallets)().local_vector_accounts.clone()
    }

    /// The Vector keys of this device for one press of Sign over `wire`, with
    /// what each hash-based key signs with recorded first. `signers` sign in
    /// the same press. `known` is what is known of the accounts: their
    /// nonces, keys and leaf floors, and `floors` where the floors came from.
    pub fn vector_keys_for_sign(
        &self,
        wire: &[u8],
        signers: &[&dyn wallet_core::WalletSigner],
        known: &[wallet_core::relay::VectorContext],
        floors: wallet_core::vector::FloorsFrom,
    ) -> Result<Vec<wallet_core::vector::VectorKey>, wallet_core::SignError> {
        let keys = self.command(|core| {
            core.with_vault_and_marks(|vault, marks| {
                wallet_core::vector::keys_to_sign_with(
                    vault,
                    marks,
                    &self.xmss_retries.peek(),
                    wire,
                    signers,
                    known,
                    floors,
                )
            })
        });
        keys.map_err(|err| wallet_core::SignError::Message(err.to_string()))
    }

    /// Sign the move of `id`'s XMSS account to its next key, here and with
    /// no node, at each nonce its own signatures may have left it at. The
    /// next key is made first when there is none.
    pub fn sign_rotation(
        &self,
        id: WalletId,
    ) -> Result<wallet_core::protocol::KeyRotation, String> {
        self.command(|core| {
            core.with_vault_and_marks(|vault, marks| {
                wallet_core::vector::sign_rotation(vault, marks, id)
            })
        })
        .map_err(|err| err.to_string())
    }

    /// Rotate key on a device that has just read `id`'s account itself:
    /// `read` is taken as a scanned state is when this device knows no
    /// better, then the rotation is signed (see
    /// `wallet_core::vector::sign_rotation_from_read`).
    ///
    /// `found` is where [`Self::find_vector_key`] found the key the read
    /// names, and `proof` what the node showed of the move that left the
    /// account there. A restored wallet with an attempt out signs another
    /// only at the state the person confirmed: `confirmed`, the attempt
    /// they were shown.
    pub fn sign_rotation_from_read(
        &self,
        id: WalletId,
        read: wallet_core::protocol::AccountState,
        found: Option<wallet_core::vector::KeySearch>,
        proof: Option<wallet_core::protocol::MoveProof>,
        confirmed: Option<&wallet_core::vector::AnotherAttempt>,
    ) -> Result<wallet_core::vector::RotationFromRead, String> {
        self.command(|core| {
            core.with_vault_and_marks(|vault, marks| {
                wallet_core::vector::sign_rotation_from_read(
                    vault,
                    marks,
                    id,
                    &read,
                    found.as_ref(),
                    proof.as_ref(),
                    confirmed,
                )
            })
        })
        .map_err(|err| err.to_string())
    }

    /// Which of its phrase's keys is the key `state` names, for the wallet
    /// of its account, looked for on a copy of the vault away from the
    /// window: each key tried is made, and up to 256 may be. `None` when the
    /// vault is locked, or no wallet here is of that account with a phrase.
    /// Hand it to [`Self::adopt_account_state_found`] or
    /// [`Self::sign_rotation_from_read`], which check that one key.
    pub async fn find_vector_key(
        &self,
        state: &wallet_core::protocol::AccountState,
    ) -> Option<wallet_core::vector::KeySearch> {
        let data = self
            .core()
            .with_vault(|vault| Vault::data(vault).ok().cloned())?;
        let account = Pubkey::new_from_array(state.account);
        let key = state.key.clone();
        crate::rt::off_the_window(move || data.search_vector_key(&account, &key)).await
    }

    /// Take what the online device read of an account whose key is kept
    /// here: where its nonce is, its lowest leaf, and the key it holds,
    /// which for a wallet made from a recovery phrase is found among the
    /// phrase's keys.
    pub fn adopt_account_state(
        &self,
        state: wallet_core::protocol::AccountState,
    ) -> Result<wallet_core::vector::Adopted, String> {
        self.adopt_account_state_found(state, None, None)
    }

    /// [`Self::adopt_account_state`], with where [`Self::find_vector_key`]
    /// found the key the state names, so it is not looked for again on the
    /// window, and the proof of the move that left the account there, when
    /// one was read or scanned beside the state.
    pub fn adopt_account_state_found(
        &self,
        state: wallet_core::protocol::AccountState,
        found: Option<wallet_core::vector::KeySearch>,
        proof: Option<wallet_core::protocol::MoveProof>,
    ) -> Result<wallet_core::vector::Adopted, String> {
        self.command(|core| {
            core.with_vault_and_marks(|vault, marks| {
                wallet_core::vector::adopt_account_state_found(
                    vault,
                    marks,
                    &state,
                    found.as_ref(),
                    proof.as_ref(),
                )
            })
        })
        .map_err(|err| err.to_string())
    }

    /// The rotation of the account at `address` signed here that may not
    /// have landed, with its signatures, to show or send again. Nothing is
    /// signed.
    pub fn kept_rotation(&self, address: &Pubkey) -> Option<wallet_core::protocol::KeyRotation> {
        (self.wallets)()
            .kept_rotations
            .iter()
            .find(|rotation| rotation.account == address.to_bytes())
            .cloned()
    }

    /// How many more times `id`, restored from its recovery phrase, can
    /// sign the move to its next key. `None` when it is not such a wallet,
    /// or the vault is locked.
    pub fn recovery_left(&self, id: WalletId) -> Option<u32> {
        self.track_wallets();
        self.core().with_vault_and_marks(|vault, marks| {
            wallet_core::vector::recovery_attempts_left(vault, marks, id)
        })
    }

    /// Keep `rotation`, which the device that holds the key gave this one
    /// to send, in place of any kept for the same account before.
    pub fn keep_received_rotation(&self, rotation: wallet_core::protocol::KeyRotation) {
        let mut kept = self.received_rotations;
        let mut kept = kept.write();
        kept.retain(|other| other.account != rotation.account);
        kept.push(rotation);
    }

    /// The rotation this device was given to send for the account at
    /// `address`, while the chain has not shown it landed.
    pub fn received_rotation(
        &self,
        address: &Pubkey,
    ) -> Option<wallet_core::protocol::KeyRotation> {
        (self.received_rotations)()
            .iter()
            .find(|rotation| rotation.account == address.to_bytes())
            .cloned()
    }

    /// The rotation given for the account at `address` landed, or is of no
    /// more use.
    pub fn forget_received_rotation(&self, address: &Pubkey) {
        let mut kept = self.received_rotations;
        if kept
            .peek()
            .iter()
            .any(|rotation| rotation.account == address.to_bytes())
        {
            kept.write()
                .retain(|rotation| rotation.account != address.to_bytes());
        }
    }

    /// The key a rotation signed here moves the account at `address` to,
    /// while it may not have landed.
    pub fn pending_rotation(&self, address: &Pubkey) -> Option<Vec<u8>> {
        (self.wallets)()
            .pending_rotations
            .iter()
            .find(|(account, _)| account == address)
            .map(|(_, next_key)| next_key.clone())
    }

    /// Sign `message` as a wallet of the vault, for a site. Only a key the
    /// vault holds: nothing Build made, and no programmatic signer or Squads
    /// vault. The caller checks that the bytes may be signed
    /// (`wallet_core::site_message`).
    pub fn sign_site_message(
        &self,
        account: solana_pubkey::Pubkey,
        message: &[u8],
    ) -> Result<[u8; 64], String> {
        let signer = self.core().with_vault(|vault| {
            let data = Vault::data(vault).map_err(|err| err.to_string())?;
            data.wallets
                .iter()
                .filter(|wallet| wallet.address() == Some(account))
                .filter_map(|wallet| wallet.signer().ok())
                .find(|signer| wallet_core::WalletSigner::pubkey(signer) == account)
                .ok_or_else(|| "No key on this device signs as this account.".to_string())
        })?;
        let signature = wallet_core::WalletSigner::try_sign_message(&signer, message)
            .map_err(|err| err.to_string())?;
        Ok(signature.into())
    }

    /// Sign everything in `wire` that a vault key can sign: authorizations
    /// first, then the transaction itself. `known` is what a rebuild or a
    /// context note said of the Vector accounts.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn sign_locally(
        &self,
        wire: &[u8],
        known: &[wallet_core::relay::VectorContext],
    ) -> Result<wallet_core::LocalSigning, wallet_core::SignError> {
        let signers = self.local_signers_for(wire);
        let typed = self.typed_signers_for(wire);
        let refs: Vec<&dyn wallet_core::WalletSigner> = signers
            .iter()
            .map(|signer| signer as &dyn wallet_core::WalletSigner)
            .chain(
                typed
                    .iter()
                    .map(|signer| signer as &dyn wallet_core::WalletSigner),
            )
            .collect();
        // A rebuild read `known` from the chain, and no hash-based key signs
        // here unless one did: the modal leaves authorizations to Review.
        let floors = wallet_core::vector::FloorsFrom::Chain;
        let vector = self.vector_keys_for_sign(wire, &refs, known, floors)?;
        let mut cache = self.xmss_retries.peek().clone();
        let done = wallet_core::sign_locally_in_with(
            wire,
            &refs,
            &vector,
            &wallet_core::relay::AuthContext { vector: known },
            Some(&mut cache),
        )?;
        let mut retries = self.xmss_retries;
        retries.set(cache);
        Ok(done)
    }

    /// Change the vault by `f`, which may refuse, and save it.
    fn change_vault<T>(
        &self,
        name: &'static str,
        f: impl FnOnce(&mut VaultData) -> Result<T, RotationError>,
    ) -> Result<T, RotationError> {
        let mut answer = None;
        self.mutate_vault(name, |data| answer = Some(f(data)))
            .map_err(|err| match err {
                VaultError::Locked => RotationError::Locked,
                err => RotationError::Save(err.to_string()),
            })?;
        answer.unwrap_or(Err(RotationError::Locked))
    }

    /// Store a next public key scanned from the device that holds a wallet's
    /// key. Answers the wallet's label.
    pub fn accept_next_public_key(
        &self,
        verifier: [u8; 32],
        key: Vec<u8>,
    ) -> Result<String, RotationError> {
        self.change_vault("accept_next_public_key", |data| {
            data.accept_next_public_key(&verifier, key)
        })
    }

    /// Every wallet of the vault, locked or not.
    /// Prefer `(session.wallets)().summaries` in UI; this remains for actions.
    pub fn wallet_summaries(&self) -> Vec<WalletSummary> {
        (self.wallets)().summaries.clone()
    }

    /// The wallet the app is acting as: the one chosen, or the first when
    /// none was chosen or the choice was removed.
    pub fn selected_wallet(&self) -> Option<WalletId> {
        (self.wallets)().selected
    }

    /// The wallets the picker of the wallet the app acts as lists: those
    /// offered, and the one acting, so the picker always shows its value
    /// (D26).
    pub fn picker_wallets(&self) -> wallet_core::Offer<WalletSummary> {
        let view = (self.wallets)();
        wallet_core::offer(&view.summaries, |wallet| Some(wallet.id) == view.selected)
    }

    /// Say whether a wallet is offered in the wallet picker and to sites.
    /// Nothing else changes: not the wallet the app acts as, nor what a site
    /// was given.
    pub fn set_wallet_offered(&self, id: WalletId, offered: bool) -> Result<(), VaultError> {
        self.mutate_vault("set_wallet_offered", |data| {
            data.set_offered(id, offered);
        })
    }

    /// Prepared next Vector key on `id`, when the vault is unlocked.
    pub fn vector_prepared_next_key(&self, id: WalletId) -> Option<Vec<u8>> {
        self.core().with_vault(|vault| {
            Vault::data(vault)
                .ok()
                .and_then(|data| crate::state::slices::vector_prepared_next_key(data, id))
        })
    }

    /// The wallets whose account, as `known` read from the chain has it,
    /// moved to the next key a rotation signed here made, and that have not
    /// taken it yet: signing refuses them until they do
    /// (`wallet_core::vector::moves_landed_unseen`).
    pub fn vector_moves_landed_unseen(
        &self,
        known: &[wallet_core::relay::VectorContext],
    ) -> Vec<WalletId> {
        self.core().with_vault_and_marks(|vault, marks| {
            wallet_core::vector::moves_landed_unseen(vault, marks, known)
        })
    }

    /// Public Vector key recorded for `account`, when this device holds it.
    pub fn vector_recorded_key(&self, account: Pubkey) -> Option<Vec<u8>> {
        self.track_wallets();
        self.core().with_wallets(|data| {
            data?
                .wallets
                .iter()
                .find(|wallet| wallet.vector_account() == Some(account))
                .and_then(|wallet| wallet.kind.vector_settings())
                .map(|settings| settings.key.to_vec())
        })
    }

    /// Act as `id` from now on, locked or not. Build starts from its fee
    /// payer.
    pub fn select_wallet(&self, id: WalletId) -> Result<(), VaultError> {
        let saved = self.command(|core| core.select_wallet(id));
        self.report_save(saved)?;
        let mut payer_for = self.forms.build.payer_for;
        payer_for.set(None);
        self.default_build_fee_payer();
        Ok(())
    }

    /// Put the selected wallet's fee payer on Build, once per wallet: a
    /// payer changed by hand stays until another wallet is selected. Reads
    /// the wallets, so an effect calling it runs again once they load.
    pub fn default_build_fee_payer(&self) {
        let Some(id) = self.selected_wallet() else {
            return;
        };
        let form = self.forms.build;
        if *form.payer_for.peek() == Some(id) {
            return;
        }
        let Ok(route) = self.route_of(id) else {
            return;
        };
        let (mut fee_payer, mut payer_for) = (form.fee_payer, form.payer_for);
        fee_payer.set(route.fee_payer.map(|(_, pubkey)| pubkey));
        payer_for.set(Some(id));
        self.default_build_nonce(route.durable_nonce, route.address);
    }

    /// Put an offline wallet's durable nonce on Build, with the key as its
    /// authority, or take off the one another offline wallet put there. A
    /// nonce of no wallet, picked by hand, stays. Deprecated once the
    /// programmatic signer or Vector is on mainnet.
    fn default_build_nonce(&self, nonce: Option<Pubkey>, key: Pubkey) {
        let form = self.forms.build;
        let (mut use_nonce, mut account) = (form.use_nonce, form.nonce);
        let (mut authority, mut hash) = (form.nonce_authority, form.nonce_hash);
        match nonce {
            Some(nonce) => {
                use_nonce.set(true);
                account.set(Some(nonce));
                authority.set(Some(key));
                let known = (self.book)().get(&nonce).and_then(|entry| entry.nonce_hash);
                hash.set(known.map(|hash| hash.to_string()).unwrap_or_default());
            }
            None if account
                .peek()
                .is_some_and(|picked| self.is_offline_nonce(picked)) =>
            {
                use_nonce.set(false);
                account.set(None);
                authority.set(None);
                hash.set(String::new());
            }
            None => {}
        }
    }

    /// The offline key and its durable nonce, when `tx` waits on that one
    /// key alone: every other signer is a key of this device, the key's
    /// wallet has a durable nonce, and nothing has signed yet. Such a
    /// request can be moved onto the nonce. Deprecated once the programmatic
    /// signer or Vector is on mainnet.
    pub fn offline_nonce_for(&self, tx: &wallet_core::DecodedTx) -> Option<(Pubkey, Pubkey)> {
        if tx.uses_durable_nonce || tx.signers.iter().any(|slot| slot.filled) {
            return None;
        }
        let local = self.local_signer_pubkeys();
        let mut outside = tx
            .signers
            .iter()
            .map(|slot| slot.pubkey)
            .filter(|pubkey| !local.contains(pubkey));
        let key = outside.next()?;
        if outside.next().is_some() {
            return None;
        }
        let network = self.network_key();
        self.core().with_wallets(|data| {
            let nonce = data?
                .wallets
                .iter()
                .find(|wallet| {
                    matches!(
                        wallet.kind,
                        WalletKind::Offline { .. }
                            | WalletKind::Hardware {
                                vendor: wallet_core::HardwareVendor::Keystone,
                                ..
                            }
                    ) && wallet.address() == Some(key)
                })?
                .kind
                .durable_nonce_on(&network)?;
            Some((key, nonce))
        })
    }

    /// Whether `account` is the durable nonce of an offline wallet here.
    fn is_offline_nonce(&self, account: Pubkey) -> bool {
        let network = self.network_key();
        self.core().with_wallets(|data| {
            data.is_some_and(|data| {
                data.wallets
                    .iter()
                    .any(|wallet| wallet.kind.durable_nonce_on(&network) == Some(account))
            })
        })
    }

    /// The network in use, as a wallet's durable nonce records it.
    pub fn network_key(&self) -> String {
        self.network.peek().cluster.network_key()
    }

    /// How `id` signs and who pays for it.
    pub fn route_of(&self, id: WalletId) -> Result<SigningRoute, RouteError> {
        self.track_wallets();
        self.core().with_wallets(|data| {
            let data = data.ok_or(RouteError::UnknownWallet)?;
            let mut route = wallet_core::signing_route(&data.wallets, id)?;
            // A fee payer that signs v2 transactions, on a network that
            // takes none: said here, before anything is built with it.
            wallet_core::refuse_payer_not_taken(
                &data.wallets,
                &route,
                &self.network.peek().cluster,
            )?;
            // A durable nonce made on another network is not there.
            if route.durable_nonce.is_some() {
                let network = self.network_key();
                route.durable_nonce = data
                    .wallets
                    .iter()
                    .find(|wallet| wallet.id == id)
                    .and_then(|wallet| wallet.kind.durable_nonce_on(&network));
            }
            Ok(route)
        })
    }

    /// Store a programmatic signer or a multisig, and name its address in the
    /// address book.
    pub fn add_contract_wallet(&self, wallet: WalletRecord) -> Result<(), EnrollError> {
        let label = wallet.label.clone();
        self.enroll(
            "add_contract_wallet",
            |data| data.add_contract_wallet(wallet),
            |book, address| {
                if let Some(address) = address {
                    book.insert_contact(*address, label);
                }
            },
        )
        .map(|_| ())
    }

    /// Store a smart account whose creation, signed by `creator`, is about to
    /// be sent. It is named in the address book once it lands.
    pub fn add_pending_squad(
        &self,
        wallet: WalletRecord,
        creator: Pubkey,
    ) -> Result<(), VaultError> {
        self.mutate_vault("add_pending_squad", |data| {
            data.add_pending_squad(wallet, creator);
        })
    }

    /// The smart account of wallet `id` was created on `network`: it is a
    /// wallet like any other from now on.
    pub fn land_squad(
        &self,
        id: WalletId,
        network: SquadNetwork,
        read: &SquadConfig,
    ) -> Result<(), EnrollError> {
        self.enroll(
            "land_squad",
            |data| {
                let address = data.land_squad(id, network, read)?;
                let label = (data.wallets.iter())
                    .find(|wallet| wallet.id == id)
                    .map(|wallet| wallet.label.clone());
                Ok(address.zip(label))
            },
            |book, landed| {
                if let Some((address, label)) = landed {
                    book.insert_contact(*address, label.clone());
                }
            },
        )
        .map(|_| ())
    }

    /// Store an offline wallet: an address whose key is kept on another
    /// device. A programmatic signer already here for that key is tied to it.
    pub fn add_offline_wallet(
        &self,
        label: String,
        pubkey: Pubkey,
        fee_payer: Option<WalletId>,
    ) -> Result<WalletId, EnrollError> {
        self.enroll(
            "add_offline_wallet",
            |data| data.add_offline_wallet(label.clone(), pubkey, fee_payer),
            |book, _| wallet_core::name_offline_wallet(book, pubkey, label.clone()),
        )
    }

    /// Store hardware wallets, each a key read from its device, and name
    /// each address in the book. All of them, or none.
    pub fn add_hardware_wallets(&self, wallets: Vec<WalletRecord>) -> Result<(), EnrollError> {
        self.enroll(
            "add_hardware_wallets",
            |data| data.add_hardware_wallets(&wallets),
            |book, _| {
                for wallet in &wallets {
                    if let Some(address) = wallet.address() {
                        wallet_core::name_offline_wallet(book, address, wallet.label.clone());
                    }
                }
            },
        )
    }

    /// Store wallets whose keys another device holds, as offline wallets
    /// and Vector wallets with their key elsewhere, each paid for by
    /// `fee_payer`. All of them, or none.
    pub fn add_wallet_keys(
        &self,
        keys: Vec<wallet_core::shared_keys::KeyToAdd>,
        fee_payer: Option<WalletId>,
    ) -> Result<Vec<wallet_core::shared_keys::AddedKey>, EnrollError> {
        self.enroll(
            "add_wallet_keys",
            |data| data.add_wallet_keys(&keys, fee_payer),
            |book, added| {
                for wallet in added {
                    if wallet.offline {
                        wallet_core::name_offline_wallet(
                            book,
                            wallet.address,
                            wallet.label.clone(),
                        );
                    } else {
                        book.insert_contact(wallet.address, wallet.label.clone());
                    }
                }
            },
        )
    }

    /// Change the settings of one wallet.
    pub fn update_wallet(
        &self,
        id: WalletId,
        change: impl FnOnce(&mut WalletKind),
    ) -> Result<(), VaultError> {
        self.mutate_vault("update_wallet", |data| {
            if let Some(wallet) = data.wallets.iter_mut().find(|wallet| wallet.id == id) {
                change(&mut wallet.kind);
            }
        })
    }

    /// Set whether wallet `id`, when it pays the fee of another wallet's
    /// transaction, is paid back by that wallet in the same transaction
    /// (D29). Only a wallet that can pay fees takes it; any other is left
    /// as it is.
    pub fn set_refill_fees(&self, id: WalletId, on: bool) -> Result<(), VaultError> {
        self.mutate_vault("set_refill_fees", |data| {
            if let Some(wallet) = data
                .wallets
                .iter_mut()
                .find(|wallet| wallet.id == id && wallet.kind.can_pay())
            {
                wallet.refill_fees = on;
            }
        })
    }

    /// The wallet that acts as `pubkey`, when one of this device does. One
    /// that keeps the wrong key for its address only when no other is there.
    pub fn wallet_at(&self, pubkey: &Pubkey) -> Option<WalletSummary> {
        (self.wallets)()
            .summaries
            .iter()
            .filter(|wallet| wallet.address == Some(*pubkey))
            .min_by_key(|wallet| wallet.wrong_key)
            .cloned()
    }

    /// Whether `pubkey` is a wallet here that cannot act for what it would
    /// receive, so no list offers it as a destination. Its address typed in
    /// full is still taken.
    pub fn cannot_receive(&self, pubkey: &Pubkey) -> bool {
        if let Some(wallet) = self.wallet_at(pubkey) {
            return wallet.wrong_key;
        }
        (self.wallets)().summaries.iter().any(|wallet| {
            let absent = wallet.contract.as_ref().and_then(WalletKind::absent_vault);
            absent == Some(*pubkey)
        })
    }

    /// Rename a wallet. Its address in the book takes the same name, so the
    /// two never disagree.
    pub fn rename_wallet(&self, id: WalletId, label: String) -> Result<(), VaultError> {
        let mut address = None;
        self.mutate_vault("rename_wallet", |data| {
            if let Some(wallet) = data.wallets.iter_mut().find(|wallet| wallet.id == id) {
                wallet.label = label.clone();
                address = wallet.address();
            }
        })?;
        if let Some(address) = address {
            self.mutate_workspace(|ws| {
                ws.book.set_label(&address, label.clone());
            })?;
        }
        Ok(())
    }

    /// Remove a wallet, and clear every setting of another wallet that
    /// pointed at it. Its address stays in the book as a plain address, no
    /// longer tied to a wallet, so it is not offered to sites as one.
    pub fn remove_wallet(&self, id: WalletId) -> Result<(), VaultError> {
        self.mutate_vault("remove_wallet", |data| data.remove_wallet(id))?;
        self.mutate_workspace(|ws| {
            ws.book.forget_wallet(id);
        })?;
        Ok(())
    }
}

/// An account added from its words: its id, and whether it is new. An
/// account already here with the same words is answered, and nothing is
/// added.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct AddedSeed {
    pub id: SeedId,
    pub new: bool,
}

/// The wallets at a key's own address (`SeedKind::TypedSigner`) that are
/// in `data` and were not among `known`: those an account just gave its
/// ML-DSA-44 keys.
fn own_wallets_since(data: &VaultData, known: &[WalletId]) -> Vec<(Pubkey, String)> {
    data.wallets
        .iter()
        .filter(|wallet| !known.contains(&wallet.id))
        .filter(|wallet| matches!(wallet.seed_kind(), Some(SeedKind::TypedSigner { .. })))
        .filter_map(|wallet| Some((wallet.address()?, wallet.label.clone())))
        .collect()
}

/// Name the wallets of [`own_wallets_since`] in the address book, as
/// `open_kind` names one: an address made from an account, tied to no
/// wallet whose key is its address.
fn name_own_wallets(book: &mut AddressBook, named: &[(Pubkey, String)]) {
    for (address, label) in named {
        book.insert_account(*address, label.clone(), wallet_core::Origin::Derived, None);
    }
}

/// A wallet an account added, as the address book names it.
struct Named {
    id: WalletId,
    address: Pubkey,
    label: String,
    /// This device holds its key: the book ties the address to the wallet.
    holds_key: bool,
}

/// How a wallet that arrived as one of an account's keys is named in the
/// address book.
#[derive(Clone, Copy)]
enum Arrived {
    /// Made here from the account's seed, as adding a kind names it.
    Derived { holds_key: bool },
    /// A Key whose seed is on another device: an offline wallet.
    Offline,
    /// A Signer or a Vector wallet whose key is on another device.
    Contact,
}

/// What a change made on a copy of the vault, away from the window.
struct Prepared<T> {
    before: VaultData,
    after: VaultData,
    out: T,
}

impl<T> Prepared<T> {
    /// Keep what was made, when the vault is still what it was made from.
    /// Otherwise make it again on what is there now.
    fn apply(
        self,
        data: &mut VaultData,
        change: impl FnOnce(&mut VaultData) -> Result<T, RosterError>,
    ) -> Result<T, RosterError> {
        if unchanged(data, &self.before) {
            *data = self.after;
            Ok(self.out)
        } else {
            change(data)
        }
    }
}

/// Whether `now` holds what `then` did.
fn unchanged(now: &VaultData, then: &VaultData) -> bool {
    // Every field is named, with no `..`: a field added has to be compared.
    let VaultData {
        wallets,
        selected,
        seeds,
    } = now;
    *wallets == then.wallets && *selected == then.selected && *seeds == then.seeds
}

/// The words of a recovery phrase as a seed, at once. Wrong words say so.
fn seed_of_words(phrase: &str, passphrase: &str) -> Result<Bip39Seed, RosterError> {
    Bip39Seed::from_phrase(phrase, passphrase).map_err(|err| {
        RosterError::Derive(match err {
            wallet_core::DeriveError::PhraseInvalid => {
                "These words are not a recovery phrase. Check each word and their order."
                    .to_string()
            }
            other => other.to_string(),
        })
    })
}

/// The ids of the wallets made from `seed`.
fn wallets_of_seed(data: &VaultData, seed: SeedId) -> Vec<WalletId> {
    data.wallets
        .iter()
        .filter(|wallet| {
            wallet
                .source
                .as_ref()
                .is_some_and(|source| source.seed == seed)
        })
        .map(|wallet| wallet.id)
        .collect()
}

impl Session {
    // Accounts: a recovery phrase kept once, and the wallets made from it.
    // Each is a thin call into `VaultData`; the rules are in wallet-core.

    /// Change the vault by `change`, which may refuse, and save it. Refused
    /// while the vault is locked.
    fn change_seeds<T>(
        &self,
        name: &'static str,
        change: impl FnOnce(&mut VaultData) -> Result<T, RosterError>,
    ) -> Result<T, EnrollError> {
        if *self.core().slices().vault.get() != VaultState::Unlocked {
            return Err(EnrollError::Locked);
        }
        let mut answer = None;
        let saved = self.command(|core| {
            core.vault_checked(name, |data| {
                // On a copy, so that a refusal leaves nothing behind.
                let mut next = data.clone();
                let out = change(&mut next);
                if out.is_ok() {
                    *data = next;
                }
                answer = Some(out);
            })
        });
        self.report_save(saved)?;
        Ok(answer.ok_or(EnrollError::Locked)??)
    }

    /// Run `change` on a copy of the vault away from the window, since it
    /// makes keys that take a moment (an XMSS key above all). What it made
    /// is kept by [`Prepared::apply`] in the step that saves.
    async fn prepare_off_window<T: Send + 'static>(
        &self,
        change: impl FnOnce(&mut VaultData) -> Result<T, RosterError> + Send + 'static,
    ) -> Result<Prepared<T>, EnrollError> {
        let before = self
            .core()
            .with_vault(|vault| Vault::data(vault).ok().cloned())
            .ok_or(EnrollError::Locked)?;
        crate::rt::off_the_window(move || {
            let mut after = before.clone();
            let out = change(&mut after)?;
            Ok(Prepared { before, after, out })
        })
        .await
    }

    /// Add the account of `phrase` under `passphrase`, labelled `label`.
    /// `made_here` says the words were made on this device. The words become
    /// a seed at once, and nothing here keeps them. Words already here as an
    /// account answer that account, with nothing added.
    pub fn add_seed(
        &self,
        label: &str,
        phrase: &str,
        passphrase: &str,
        made_here: bool,
    ) -> Result<AddedSeed, EnrollError> {
        let seed = seed_of_words(phrase, passphrase)?;
        // An account here without its seed gets it, and each ML-DSA-44 key
        // it brought then gets its wallet, named in the book as one added.
        let (added, _) = self.enroll(
            "add_seed",
            |data| {
                let mark = wallet_core::SeedMark(seed.mark());
                let new = !data.seeds.iter().any(|known| known.mark == mark);
                let known: Vec<WalletId> = data.wallets.iter().map(|wallet| wallet.id).collect();
                let id = data.add_seed(label, &seed, made_here)?;
                Ok((AddedSeed { id, new }, own_wallets_since(data, &known)))
            },
            |book, (_, named)| name_own_wallets(book, named),
        )?;
        Ok(added)
    }

    /// Make sure number `sub` of the account is open, with its Ed25519 key.
    /// No post-quantum key is made: see [`Self::add_key`].
    pub async fn open_sub(&self, seed: SeedId, sub: u32) -> Result<(), EnrollError> {
        let prepared = self
            .prepare_off_window(move |data| data.open_sub(seed, sub))
            .await?;
        self.change_seeds("open_sub", |data| {
            prepared.apply(data, |data| data.open_sub(seed, sub))
        })
    }

    /// Add the key of `scheme` at number `sub` of the account. Nothing is
    /// made on chain. A Falcon-512, XMSS or MAYO-2 key is a key, not a
    /// wallet, and the address book is not touched. An ML-DSA-44 key comes
    /// with its wallet, at the address it signs for itself, which is named
    /// in the address book: answers the wallets added, that one or none.
    /// Made away from the window: an XMSS key takes seconds.
    pub async fn add_key(
        &self,
        seed: SeedId,
        sub: u32,
        scheme: wallet_core::vector::SchemeId,
    ) -> Result<Vec<WalletId>, EnrollError> {
        let add = move |data: &mut VaultData| {
            let known: Vec<WalletId> = data.wallets.iter().map(|wallet| wallet.id).collect();
            let added = data.add_key(seed, sub, scheme)?;
            Ok((added, own_wallets_since(data, &known)))
        };
        let prepared = self.prepare_off_window(add).await?;
        let (added, _) = self.enroll(
            "add_key",
            |data| prepared.apply(data, add),
            |book, (_, named)| name_own_wallets(book, named),
        )?;
        Ok(added)
    }

    /// Remove the key of `scheme` at number `sub` of the account. Refused
    /// while its Vector wallet is here. An ML-DSA-44 key's own wallet goes
    /// with it, as [`Self::remove_wallet`] takes one: out of the selection,
    /// and untied from its address in the book.
    pub fn remove_key(
        &self,
        seed: SeedId,
        sub: u32,
        scheme: wallet_core::vector::SchemeId,
    ) -> Result<(), EnrollError> {
        self.enroll(
            "remove_key",
            |data| data.remove_key(seed, sub, scheme),
            |book, removed| {
                if let Some(id) = removed {
                    book.forget_wallet(*id);
                }
            },
        )
        .map(|_| ())
    }

    /// The first XMSS key of number `sub` of the account, whose account's
    /// address its wallet keeps. Made away from the window when the number
    /// does not keep it yet: an XMSS key takes a moment.
    pub async fn xmss_first_key(&self, seed: SeedId, sub: u32) -> Result<Vec<u8>, EnrollError> {
        let data = self
            .core()
            .with_vault(|vault| Vault::data(vault).ok().cloned())
            .ok_or(EnrollError::Locked)?;
        crate::rt::off_the_window(move || Ok(data.xmss_first_key(seed, sub)?)).await
    }

    /// How the XMSS wallet of the account `seed` whose first key is
    /// `first_key` comes in, from this device's marks, what `chain` says,
    /// and whether `set_up_here`: this device's history has its account set
    /// up from here (`wallet_core::vector::xmss_arrival`). Nothing changes.
    pub fn xmss_arrival(
        &self,
        seed: SeedId,
        first_key: &[u8],
        chain: &wallet_core::vector::XmssChain,
        set_up_here: bool,
    ) -> Result<wallet_core::vector::XmssArrival, EnrollError> {
        self.core().with_vault_and_marks(|vault, marks| {
            let data = Vault::data(vault).map_err(|_| EnrollError::Locked)?;
            Ok(wallet_core::vector::xmss_arrival(
                data,
                marks,
                seed,
                first_key,
                chain,
                set_up_here,
            )?)
        })
    }

    /// Add the wallet of `kind` at number `sub` of the account, labelled
    /// `label`, and name it in the address book. A Signer and a Vector ·
    /// Ed25519 wallet add the Key first when it is not here. Answers the
    /// wallets added, the Key first. The keys are made away from the window.
    pub async fn open_kind(
        &self,
        seed: SeedId,
        sub: u32,
        kind: SeedKind,
        label: &str,
    ) -> Result<Vec<WalletId>, EnrollError> {
        self.open_kind_as(seed, sub, kind, label, None).await
    }

    /// [`Self::open_kind`], with an XMSS wallet coming in restored or not
    /// as `restored` says: what the chain or the person answered
    /// (`VaultData::open_kind_as`). `None` keeps the rule.
    pub async fn open_kind_as(
        &self,
        seed: SeedId,
        sub: u32,
        kind: SeedKind,
        label: &str,
        restored: Option<bool>,
    ) -> Result<Vec<WalletId>, EnrollError> {
        let label = label.to_string();
        let open = move |data: &mut VaultData| {
            let known: Vec<WalletId> = data.wallets.iter().map(|wallet| wallet.id).collect();
            let added = data.open_kind_as(seed, sub, kind, &label, restored)?;
            // A standalone wallet taken into the account keeps its entry.
            let named = data
                .wallets
                .iter()
                .filter(|wallet| added.contains(&wallet.id) && !known.contains(&wallet.id))
                .filter_map(|wallet| {
                    let holds_key = match wallet.seed_kind()? {
                        SeedKind::Key => true,
                        SeedKind::Signer
                        | SeedKind::Vector { .. }
                        | SeedKind::TypedSigner { .. } => false,
                    };
                    Some(Named {
                        id: wallet.id,
                        address: wallet.address()?,
                        label: wallet.label.clone(),
                        holds_key,
                    })
                })
                .collect::<Vec<_>>();
            Ok((added, named))
        };
        let again = open.clone();
        let prepared = self.prepare_off_window(open).await?;
        let (added, _) = self.enroll(
            "open_kind",
            |data| prepared.apply(data, again),
            |book, (_, named)| {
                for wallet in named {
                    book.insert_account(
                        wallet.address,
                        wallet.label.clone(),
                        wallet_core::Origin::Derived,
                        wallet.holds_key.then_some(wallet.id),
                    );
                }
            },
        )?;
        Ok(added)
    }

    /// The public keys of number `sub` of the account, for another device
    /// to add: its wallets here that another device can add, with the
    /// account's label and mark. Public keys only, so the copy kept while
    /// the vault is locked answers too. `None` before there is a vault.
    pub fn seed_keys(
        &self,
        seed: SeedId,
        sub: u32,
    ) -> Option<Result<wallet_core::protocol::SeedKeys, wallet_core::shared_keys::ShareError>> {
        self.track_wallets();
        self.core().with_wallets(|data| {
            data.map(|data| wallet_core::shared_keys::exportable_sub(data, seed, sub))
        })
    }

    /// Add the keys of one number of an account that arrived from another
    /// device, `labels[i]` naming the wallet of `keys.keys[i]`, and name
    /// each wallet that is new in the address book, as adding one key from
    /// another device names it. Answers the wallet of each key, in order.
    /// On a device that holds the account's seed a missing wallet is made
    /// from it, which for a post-quantum key takes a moment: that is done
    /// away from the window.
    pub async fn add_seed_keys(
        &self,
        keys: wallet_core::protocol::SeedKeys,
        labels: Vec<String>,
        fee_payer: Option<WalletId>,
    ) -> Result<Vec<WalletId>, EnrollError> {
        let add = move |data: &mut VaultData| {
            let known: Vec<WalletId> = data.wallets.iter().map(|wallet| wallet.id).collect();
            let added = data.add_seed_keys(&keys, &labels, fee_payer)?;
            // Every wallet new here: an ML-DSA-44 key that arrived on a
            // device with the account's seed has its own wallet too, which
            // no key that arrived answers for.
            let named = data
                .wallets
                .iter()
                .filter(|wallet| !known.contains(&wallet.id))
                .filter_map(|wallet| {
                    let kind = wallet.seed_kind()?;
                    let held = wallet.source.as_ref().is_some_and(|source| {
                        data.seeds
                            .iter()
                            .any(|seed| seed.id == source.seed && seed.secret.is_some())
                    });
                    let holds_key = match kind {
                        SeedKind::Key => true,
                        // An ML-DSA-44 key held elsewhere is named as an
                        // offline wallet is.
                        SeedKind::TypedSigner { .. } => wallet.kind.typed_signer_elsewhere(),
                        SeedKind::Signer | SeedKind::Vector { .. } => false,
                    };
                    let how = match (held, holds_key) {
                        (true, _) => Arrived::Derived { holds_key },
                        (false, true) => Arrived::Offline,
                        (false, false) => Arrived::Contact,
                    };
                    Some((wallet.address()?, wallet.label.clone(), wallet.id, how))
                })
                .collect::<Vec<_>>();
            Ok((added, named))
        };
        let again = add.clone();
        let prepared = self.prepare_off_window(add).await?;
        let (added, _) = self.enroll(
            "add_seed_keys",
            |data| prepared.apply(data, again),
            |book, (_, named)| {
                for (address, label, id, how) in named {
                    match how {
                        Arrived::Derived { holds_key } => {
                            book.insert_account(
                                *address,
                                label.clone(),
                                wallet_core::Origin::Derived,
                                holds_key.then_some(*id),
                            );
                        }
                        Arrived::Offline => {
                            wallet_core::name_offline_wallet(book, *address, label.clone())
                        }
                        Arrived::Contact => {
                            book.insert_contact(*address, label.clone());
                        }
                    }
                }
            },
        )?;
        Ok(added)
    }

    /// The number "Add sub-account" adds: the lowest one not open, as
    /// `SeedRecord::next_sub` says. `None` when there is no such account.
    pub fn next_sub(&self, seed: SeedId) -> Option<u32> {
        let view = (self.wallets)();
        let account = view.seeds.iter().find(|known| known.id == seed)?;
        Some(account.next_sub())
    }

    /// The accounts whose seed is on this device, so that wallets are made
    /// from them here. None while the vault is locked.
    pub fn seeds_here(&self) -> Vec<SeedId> {
        (self.wallets)().seeds_held.clone()
    }

    /// The sub-account `sub` of the account as it is kept, locked or not.
    pub fn seed_sub(&self, seed: SeedId, sub: u32) -> Option<wallet_core::SubAccount> {
        (self.wallets)()
            .seeds
            .iter()
            .find(|known| known.id == seed)?
            .sub(sub)
            .cloned()
    }

    /// Rename the account. An empty label changes nothing. The wallets
    /// still under the default name it gave them take the new one (D35).
    pub fn rename_seed(&self, seed: SeedId, label: &str) -> Result<(), EnrollError> {
        self.follow_names("rename_seed", |data| data.rename_seed(seed, label))
    }

    /// Name number `sub` of the account, or clear its name with `None`. Its
    /// wallets still under the default name take the new one (D35).
    pub fn set_sub_label(
        &self,
        seed: SeedId,
        sub: u32,
        label: Option<&str>,
    ) -> Result<(), EnrollError> {
        self.follow_names("set_sub_label", |data| data.set_sub_label(seed, sub, label))
    }

    /// Rename by `rename`, and give the wallets' new default names to the
    /// address book in the same step, as adding a wallet names it: the
    /// vault and the book are both saved, or neither is. Refused while the
    /// vault is locked.
    fn follow_names(
        &self,
        name: &'static str,
        rename: impl FnOnce(&mut VaultData) -> Vec<wallet_core::Relabelled>,
    ) -> Result<(), EnrollError> {
        if *self.core().slices().vault.get() != VaultState::Unlocked {
            return Err(EnrollError::Locked);
        }
        self.enroll(
            name,
            |data| Ok(rename(data)),
            |book, followed| wallet_core::follow_in_book(book, followed),
        )
        .map(|_| ())
    }

    /// Add sub-account `sub` of the account, named `label` or unnamed, in
    /// one save. Its key is made away from the window, as
    /// [`Self::open_sub`] makes it.
    pub async fn add_sub(
        &self,
        seed: SeedId,
        sub: u32,
        label: Option<String>,
    ) -> Result<(), EnrollError> {
        let again = label.clone();
        let prepared = self
            .prepare_off_window(move |data| data.add_sub(seed, sub, label.as_deref()))
            .await?;
        self.change_seeds("add_sub", |data| {
            prepared.apply(data, |data| data.add_sub(seed, sub, again.as_deref()))
        })
    }

    /// Whether sub-account `sub` of the account can be removed, and the
    /// reason when it cannot, as `VaultData::sub_removable` decides. Read
    /// from the copy kept while the vault is locked too.
    pub fn sub_removable(&self, seed: SeedId, sub: u32) -> Result<(), String> {
        self.track_wallets();
        self.core()
            .with_wallets(|data| data.map(|data| data.sub_removable(seed, sub)))
            .unwrap_or(Err(RosterError::NoSuchSeed))
            .map_err(|err| err.to_string())
    }

    /// Remove sub-account `sub` of the account, with the keys added there.
    /// Refused while a wallet is of it, or while it notes one closed.
    pub fn remove_sub(&self, seed: SeedId, sub: u32) -> Result<(), EnrollError> {
        self.change_seeds("remove_sub", |data| data.remove_sub(seed, sub))
    }

    /// Remove the account, and its wallets with it or not. Each wallet
    /// removed goes as [`Self::remove_wallet`] takes one: out of the
    /// selection, and untied from its address in the book.
    pub fn remove_seed(&self, seed: SeedId, wallets: SeedWallets) -> Result<(), EnrollError> {
        self.enroll(
            "remove_seed",
            |data| {
                let removed = match wallets {
                    SeedWallets::Remove => wallets_of_seed(data, seed),
                    SeedWallets::Keep => Vec::new(),
                };
                data.remove_seed(seed, wallets)?;
                Ok(removed)
            },
            |book, removed| {
                for id in removed {
                    book.forget_wallet(*id);
                }
            },
        )
        .map(|_| ())
    }

    /// Note that the wallet's kind was closed on chain, so it is not offered
    /// again at its number. Once: a kind noted already, or a wallet not of
    /// an account, saves nothing and leaves the wallets as they are, since a
    /// save gives every screen that reads them a new list to render.
    pub fn mark_closed(&self, wallet: WalletId) -> Result<(), EnrollError> {
        let unnoted = self
            .core()
            .with_wallets(|data| data.is_some_and(|data| data.closed_unnoted(wallet)));
        if !unnoted {
            return Ok(());
        }
        self.change_seeds("mark_closed", |data| {
            data.mark_closed(wallet);
            Ok(())
        })
    }

    /// The keys the Vector wallet `wallet`'s account can be moved to: those
    /// this vault holds that no Vector wallet signs with yet
    /// (`VaultData::migration_targets`). While the vault is locked, only the
    /// wallets' Ed25519 keys: an account's post-quantum keys need its seed.
    pub fn migration_targets(
        &self,
        wallet: WalletId,
    ) -> Vec<wallet_core::vector::MigrationCandidate> {
        self.core().with_wallets(|data| {
            data.map(|data| data.migration_targets(wallet))
                .unwrap_or_default()
        })
    }

    /// Give the Vector wallet `wallet` the key of `target`, which the chain
    /// shows its account was moved to (`VaultData::install_migration`).
    /// Made away from the window: an XMSS key takes seconds.
    pub async fn install_migration(
        &self,
        wallet: WalletId,
        target: wallet_core::vector::MigrationTarget,
    ) -> Result<(), EnrollError> {
        let prepared = self
            .prepare_off_window(move |data| data.install_migration(wallet, target))
            .await?;
        self.change_seeds("install_migration", |data| {
            prepared.apply(data, |data| data.install_migration(wallet, target))
        })
    }

    /// Choose the kind that stands for number `sub` of the account. `None`
    /// is the Key.
    pub fn set_default(
        &self,
        seed: SeedId,
        sub: u32,
        kind: Option<SeedKind>,
    ) -> Result<(), EnrollError> {
        self.change_seeds("set_default", |data| {
            data.set_default(seed, sub, kind);
            Ok(())
        })
    }

    /// Choose the wallet of `kind` as the default of its key at number
    /// `sub`: the one its row shows first. The number's default moves with
    /// it when that key stands for the number.
    pub fn set_key_default(
        &self,
        seed: SeedId,
        sub: u32,
        kind: SeedKind,
    ) -> Result<(), EnrollError> {
        self.change_seeds("set_key_default", |data| {
            data.set_key_default(seed, sub, kind);
            Ok(())
        })
    }
}

#[cfg(test)]
#[path = "wallets_tests.rs"]
mod tests;
