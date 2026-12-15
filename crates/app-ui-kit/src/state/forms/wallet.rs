//! The Add wallet modal.

use super::*;
use crate::state::session::Session;
use wallet_core::{default_label, SeedId, SeedKind, WalletId};
use zeroize::Zeroizing;

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum AddWalletMode {
    PrivateKey,
    Seed,
    Offline,
    Hardware,
    /// Keys of a seed in this phone's Seed Vault.
    SeedVault,
    Programmatic,
    Vector,
    Squads,
    /// Wallets another device exported by their public keys.
    FromDevice,
}

impl AddWalletMode {
    /// The modal's own Label, secret and Save controls apply.
    pub fn imports_a_key(self) -> bool {
        matches!(self, Self::PrivateKey | Self::Seed)
    }

    /// The kinds of wallet the app can make from nothing.
    pub fn can_create(self) -> bool {
        matches!(
            self,
            Self::Seed | Self::Programmatic | Self::Vector | Self::Squads
        )
    }
}

#[derive(Clone, Copy)]
pub struct WalletForm {
    pub label: Signal<String>,
    pub secret: Signal<String>,
    pub passphrase: Signal<String>,
    pub path_template: Signal<String>,
    pub mode: Signal<AddWalletMode>,
    /// A seed phrase's words are kept with each wallet made from them, as
    /// a record of its own, instead of once as an account.
    pub keep_words: Signal<bool>,
    /// Make a new wallet, instead of bringing in one that exists.
    pub creating: Signal<bool>,
    pub error: Signal<Option<String>>,
    pub modal_open: Signal<bool>,
}

impl WalletForm {
    pub fn clear(&self) {
        let mut label = self.label;
        let mut path_template = self.path_template;
        let mut mode = self.mode;
        let mut keep_words = self.keep_words;
        let mut creating = self.creating;
        let mut error = self.error;
        label.set(String::new());
        self.forget_words();
        path_template.set(SOLANA_PATH_TEMPLATE.to_string());
        mode.set(AddWalletMode::PrivateKey);
        keep_words.set(false);
        creating.set(false);
        error.set(None);
    }

    /// Wipe the words and the passphrase, and nothing else.
    pub fn forget_words(&self) {
        let (mut secret, mut passphrase) = (self.secret, self.passphrase);
        secret.write().zeroize();
        passphrase.write().zeroize();
    }

    /// Add the account of the words and the passphrase in the form, then the
    /// Key of each of `request.numbers` not here yet: number 0's when none
    /// is asked for. The words leave the form as soon as the account is made
    /// from them, whatever comes after, and are kept nowhere else.
    ///
    /// Words whose account is already here add the numbers to that account.
    pub async fn add_account(
        &self,
        session: Session,
        request: AccountRequest,
    ) -> Result<AccountAdded, String> {
        let added = {
            let words = Zeroizing::new(self.secret.peek().clone());
            let passphrase = Zeroizing::new(self.passphrase.peek().clone());
            session.add_seed(&request.label, &words, &passphrase, request.made_here)
        }
        .map_err(|err| err.to_string())?;
        self.forget_words();

        let view = session.wallets.peek().clone();
        let record = view.seeds.iter().find(|seed| seed.id == added.id);
        let label = record
            .map(|seed| seed.label.clone())
            .unwrap_or_else(|| request.label.trim().to_string());
        // An account already here may have named the number.
        let sub_name = |number: u32| {
            record
                .and_then(|seed| seed.sub(number))
                .and_then(|open| open.label.clone())
        };
        let here = keys_here(&view.summaries, added.id);
        let mut wallets = Vec::new();
        for number in numbers_to_add(&request.numbers, &here) {
            let kind = SeedKind::Key;
            let name = default_label(&label, number, sub_name(number).as_deref(), kind);
            let made = session
                .open_kind(added.id, number, kind, &name)
                .await
                .map_err(|err| format!("{label} was added, but not all of its wallets: {err}"))?;
            wallets.extend(made);
        }
        Ok(AccountAdded {
            seed: added.id,
            label,
            new: added.new,
            wallets,
        })
    }

    /// The vault locked: wipe what is being typed or shown, and close the
    /// modal, which wipes what its own forms hold.
    pub fn forget_secrets(&self) {
        self.clear();
        let mut modal_open = self.modal_open;
        modal_open.set(false);
    }
}

/// What adding an account from the words in the form asks for.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountRequest {
    /// The account's name. One already here keeps its own.
    pub label: String,
    /// The numbers whose Key to add: 0 for the account itself, then its
    /// sub-accounts. Number 0's is added when none is.
    pub numbers: Vec<u32>,
    /// The words were made on this device.
    pub made_here: bool,
}

/// An account added from the words in the form.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct AccountAdded {
    pub seed: SeedId,
    /// Its name, which an account already here keeps.
    pub label: String,
    /// It was not here before.
    pub new: bool,
    /// The wallets added to it, by number.
    pub wallets: Vec<WalletId>,
}

/// The numbers of the account `seed` whose Key is here.
pub fn keys_here(wallets: &[crate::state::session::WalletSummary], seed: SeedId) -> Vec<u32> {
    wallets
        .iter()
        .filter(|wallet| wallet.seed_kind == Some(SeedKind::Key))
        .filter_map(|wallet| wallet.source.as_ref())
        .filter(|source| source.seed == seed)
        .map(|source| source.sub)
        .collect()
}

/// The numbers whose Key is to be added: those asked for that are not
/// `here`, in order, each once. Number 0's when none is asked for and it is
/// not here.
pub fn numbers_to_add(asked: &[u32], here: &[u32]) -> Vec<u32> {
    if asked.is_empty() {
        return if here.contains(&0) {
            Vec::new()
        } else {
            vec![0]
        };
    }
    let mut numbers: Vec<u32> = asked
        .iter()
        .copied()
        .filter(|number| !here.contains(number))
        .collect();
    numbers.sort_unstable();
    numbers.dedup();
    numbers
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::state::session::Window;
    use dioxus::dioxus_core::ScopeId;

    const PHRASE: &str =
        "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    fn unlocked() -> Window {
        let window = Window::new();
        window.kit.core.create_vault("pw").unwrap();
        window
    }

    fn type_words(window: &Window, words: &str, passphrase: &str) {
        window.dom.in_scope(ScopeId::ROOT, || {
            let form = window.session.forms.wallet;
            let (mut secret, mut pass) = (form.secret, form.passphrase);
            secret.set(words.into());
            pass.set(passphrase.into());
        });
    }

    async fn add(window: &mut Window, request: AccountRequest) -> Result<AccountAdded, String> {
        let session = window.session;
        let form = session.forms.wallet;
        window
            .run(async move { form.add_account(session, request).await })
            .await
    }

    fn words_left(window: &Window) -> (String, String) {
        window.read(|session| {
            let form = session.forms.wallet;
            let words = form.secret.peek().clone();
            let passphrase = form.passphrase.peek().clone();
            (words, passphrase)
        })
    }

    fn request(label: &str, numbers: &[u32], made_here: bool) -> AccountRequest {
        AccountRequest {
            label: label.into(),
            numbers: numbers.to_vec(),
            made_here,
        }
    }

    #[test]
    fn number_0_is_added_when_none_is_asked_for() {
        assert_eq!(numbers_to_add(&[], &[]), [0]);
        assert_eq!(numbers_to_add(&[], &[0]), Vec::<u32>::new());
        assert_eq!(numbers_to_add(&[3, 1, 1], &[]), [1, 3]);
        // A number whose Key is here is not added again.
        assert_eq!(numbers_to_add(&[0, 2], &[0]), [2]);
        assert_eq!(numbers_to_add(&[0], &[0]), Vec::<u32>::new());
    }

    #[tokio::test]
    async fn an_account_takes_the_words_out_of_the_form_and_adds_a_key_per_number() {
        let mut window = unlocked();
        type_words(&window, PHRASE, "salt");
        let added = add(&mut window, request("Treasury", &[0, 2], false))
            .await
            .unwrap();
        assert!(added.new);
        assert_eq!(added.label, "Treasury");
        assert_eq!(added.wallets.len(), 2);
        // Nothing in the form keeps the words or the passphrase.
        assert_eq!(words_left(&window), (String::new(), String::new()));

        let view = window.read(|session| (session.wallets)());
        assert_eq!(view.seeds.len(), 1);
        assert!(!view.seeds[0].made_here);
        let mut here = keys_here(&view.summaries, added.seed);
        here.sort_unstable();
        assert_eq!(here, [0, 2]);
        // Each a Key of the account, under its default name; no record keeps
        // the words.
        let labels: Vec<&str> = view
            .summaries
            .iter()
            .map(|wallet| wallet.label.as_str())
            .collect();
        assert_eq!(labels, ["Treasury · Ed25519", "Treasury 2 · Ed25519"]);
        window.kit.core.with_wallets(|data| {
            for wallet in &data.unwrap().wallets {
                assert!(matches!(
                    wallet.kind,
                    wallet_core::WalletKind::Keypair { .. }
                ));
            }
        });
    }

    #[tokio::test]
    async fn the_same_words_again_add_to_the_account_that_is_here() {
        let mut window = unlocked();
        type_words(&window, PHRASE, "");
        add(&mut window, request("Treasury", &[], true))
            .await
            .unwrap();

        type_words(&window, PHRASE, "");
        let again = add(&mut window, request("Other name", &[0, 1], false))
            .await
            .unwrap();
        assert!(!again.new);
        // The account keeps its name, and only number 1 is new.
        assert_eq!(again.label, "Treasury");
        assert_eq!(again.wallets.len(), 1);
        assert_eq!(words_left(&window), (String::new(), String::new()));
        let view = window.read(|session| (session.wallets)());
        assert_eq!(view.seeds.len(), 1);
        assert!(view.seeds[0].made_here);
        assert_eq!(view.summaries.len(), 2);
    }

    #[tokio::test]
    async fn words_that_are_no_phrase_stay_in_the_form_to_be_fixed() {
        let mut window = unlocked();
        type_words(&window, "abandon abandon", "");
        let refused = add(&mut window, request("Treasury", &[], false)).await;
        assert!(refused.is_err());
        assert_eq!(words_left(&window).0, "abandon abandon");
        assert!(window.read(|session| (session.wallets)()).seeds.is_empty());
    }

    #[tokio::test]
    async fn a_locked_vault_adds_nothing_and_the_lock_wipes_the_words() {
        let mut window = unlocked();
        window.read(|session| session.lock());
        type_words(&window, PHRASE, "salt");
        assert!(add(&mut window, request("Treasury", &[], false))
            .await
            .is_err());
        // What wipes the form when the vault locks leaves no word behind.
        window.read(|session| session.forms.wallet.forget_secrets());
        assert_eq!(words_left(&window), (String::new(), String::new()));
        let mode = window.read(|session| *session.forms.wallet.keep_words.peek());
        assert!(!mode);
    }
}
