//! Every address the app shows, in one of three densities, with a card that
//! says what is known about it. What to call an address comes from
//! [`wallet_core::Directory`]: a wallet's name wins over the book's, and an
//! address nothing names shows only its short form.
//!
//! - [`Address`]: inline, in a sentence or a row of chips.
//! - [`AddressRow`]: a line of a list or a picker.
//! - [`AddressHeader`]: the head of a detail, with the whole address.

use crate::state::session::{Session, Tab};
use crate::ui::{format_sol, format_token_amount, CopyButton, Glyph, Icon};
use dioxus::prelude::*;
use solana_pubkey::Pubkey;
use wallet_core::{short_pubkey, Category, Described, Fact, Origin, TokenFlag, WalletSort};

mod card;
mod header;
mod inline;
pub use inline::use_card_beside;
mod phrase;
mod row;
mod select;

pub use card::AddressCard;
pub use header::AddressHeader;
pub use inline::Address;
pub use phrase::PhraseView;
pub use row::{AddressRow, CopyAddress};

pub use select::AddressSelect;

/// The SOL each account would gain or lose, as the last simulation said,
/// before and after. A view that provides it gets the change drawn on each
/// [`AddressRow`] in it, and on each [`Address`] that asks for it.
#[derive(Clone, Copy)]
pub struct BalanceDeltas(pub Memo<std::collections::HashMap<Pubkey, (u64, u64)>>);

/// The change [`BalanceDeltas`] knows for `pubkey`, if any is provided.
#[component]
fn BalanceDelta(pubkey: Pubkey) -> Element {
    let deltas = try_use_context::<BalanceDeltas>();
    let Some((before, after)) = deltas.and_then(|deltas| deltas.0.read().get(&pubkey).copied())
    else {
        return rsx! {};
    };
    let tip = format!("{} → {}", format_sol(before), format_sol(after));
    if after >= before {
        rsx! { span { class: "delta up", title: "{tip}", "+{format_sol(after - before)}" } }
    } else {
        rsx! { span { class: "delta down", title: "{tip}", "−{format_sol(before - after)}" } }
    }
}

/// The icon of a category.
pub fn category_glyph(category: Category) -> Glyph {
    match category {
        Category::Wallet(WalletSort::Hot) => Glyph::Flame,
        Category::Wallet(WalletSort::Cold) => Glyph::Snowflake,
        Category::Wallet(WalletSort::Hardware) => Glyph::Device,
        Category::Wallet(WalletSort::SmartContract) => Glyph::Safe,
        Category::Nonce => Glyph::Hourglass,
        Category::Program => Glyph::Code,
        Category::Validator => Glyph::Server,
        Category::Token => Glyph::Coin,
        Category::Contact => Glyph::Person,
        Category::Unknown => Glyph::Unknown,
    }
}

/// The class that colours a category's icon.
pub fn category_class(category: Category) -> &'static str {
    match category {
        Category::Wallet(WalletSort::Hot) => "cat cat-hot",
        Category::Wallet(_) => "cat cat-wallet",
        Category::Nonce => "cat cat-nonce",
        Category::Program => "cat cat-program",
        Category::Validator => "cat cat-validator",
        Category::Token => "cat cat-token",
        Category::Contact => "cat cat-contact",
        Category::Unknown => "cat cat-unknown",
    }
}

/// The category's icon, coloured.
#[component]
pub fn CategoryIcon(category: Category) -> Element {
    rsx! {
        span { class: category_class(category), title: category.name(),
            Icon { glyph: category_glyph(category) }
        }
    }
}

/// Addresses a view knows to be one wallet under two addresses, each with
/// the other and what it is of that wallet: a Vector account and the system
/// address a transaction has it sign as. A view that provides it has each
/// drawn under the name of the other when nothing names it.
#[derive(Clone, Copy)]
pub struct NamedTogether(pub Memo<std::collections::HashMap<Pubkey, (Pubkey, &'static str)>>);

/// What is known about `pubkey`, following the wallets, the book and the
/// holdings as they change, and [`NamedTogether`] where a view provides it.
pub fn use_described(pubkey: Pubkey) -> Described {
    let session = use_context::<Session>();
    let together = try_use_context::<NamedTogether>();
    use_memo(use_reactive!(|(pubkey)| {
        let directory = (session.directory)();
        let described = directory.describe(&pubkey);
        match together.and_then(|pairs| pairs.0.read().get(&pubkey).copied()) {
            Some((other, role)) => named_after(described, directory.describe(&other), role),
            None => described,
        }
    }))()
}

/// `described`, an address nothing names, under the name of `other`, the
/// other address of the same wallet, of which it is the `role`. One that has
/// a name of its own keeps it.
fn named_after(mut described: Described, other: Described, role: &'static str) -> Described {
    if described.label.is_some() || other.label.is_none() {
        return described;
    }
    described.label = other.label;
    described.group = other.group;
    described.category = other.category;
    described.facts.insert(
        0,
        Fact::PartOf {
            wallet: other.pubkey,
            role,
        },
    );
    described
}

/// The name of an address for running text: its label, else its short form.
pub fn name_or_short(session: &Session, pubkey: &Pubkey) -> String {
    session
        .label_of(pubkey)
        .unwrap_or_else(|| short_pubkey(pubkey))
}

/// An address is shown in amber when nothing names it, or when its name is
/// also another address's.
pub fn needs_care(described: &Described) -> bool {
    described.category == Category::Unknown || !described.collides_with.is_empty()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::Path;

    fn described(pubkey: Pubkey, label: Option<&str>) -> Described {
        Described {
            pubkey,
            category: match label {
                Some(_) => Category::Wallet(WalletSort::SmartContract),
                None => Category::Unknown,
            },
            label: label.map(str::to_string),
            group: None,
            collides_with: Vec::new(),
            facts: Vec::new(),
        }
    }

    /// A Vector account nothing names is shown by its wallet's name, and
    /// says which wallet it is part of. A name of its own stays.
    #[test]
    fn an_unnamed_address_takes_the_name_of_its_wallet() {
        let (account, system) = (Pubkey::new_unique(), Pubkey::new_unique());
        let named = named_after(
            described(account, None),
            described(system, Some("Treasury")),
            "Vector account",
        );
        assert_eq!(named.pubkey, account);
        assert_eq!(named.label.as_deref(), Some("Treasury"));
        assert_eq!(named.category, Category::Wallet(WalletSort::SmartContract));
        assert_eq!(
            named.facts,
            vec![Fact::PartOf {
                wallet: system,
                role: "Vector account"
            }]
        );
        assert!(!needs_care(&named));

        let own = described(account, Some("Cold key"));
        assert_eq!(
            named_after(
                own.clone(),
                described(system, Some("Treasury")),
                "Vector account"
            ),
            own
        );
        let neither = described(account, None);
        assert_eq!(
            named_after(neither.clone(), described(system, None), "Vector account"),
            neither
        );
    }

    /// Every screen draws an address through this module, so a short form
    /// made anywhere else is a screen that went its own way. The screens live
    /// in the other `app-ui*` crates, beside this one.
    #[test]
    fn only_this_module_shortens_an_address() {
        let kit = Path::new(env!("CARGO_MANIFEST_DIR"));
        let mut offenders = Vec::new();
        for entry in std::fs::read_dir(kit.parent().unwrap()).unwrap() {
            let crate_dir = entry.unwrap().path();
            if !crate_dir
                .file_name()
                .unwrap()
                .to_string_lossy()
                .starts_with("app-ui")
            {
                continue;
            }
            visit(&crate_dir.join("src").join("ui"), &mut |path, text| {
                let inside = path.components().any(|part| part.as_os_str() == "address");
                if !inside && text.contains("short_pubkey") {
                    offenders.push(path.display().to_string());
                }
            });
        }
        assert!(offenders.is_empty(), "short_pubkey used in {offenders:?}");
    }

    fn visit(dir: &Path, found: &mut impl FnMut(&Path, &str)) {
        for entry in std::fs::read_dir(dir).unwrap() {
            let path = entry.unwrap().path();
            if path.is_dir() {
                visit(&path, found);
            } else if path.extension().is_some_and(|ext| ext == "rs") {
                found(&path, &std::fs::read_to_string(&path).unwrap());
            }
        }
    }
}
