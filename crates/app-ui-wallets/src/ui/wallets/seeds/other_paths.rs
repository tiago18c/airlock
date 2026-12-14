//! An account's wallets at a path of the person's own (D23): of the account
//! and of none of its numbers. They are listed on a card of their own inside
//! the account's, after the sub-accounts, titled "Other paths", each with
//! its path as its chip. The card has no number, no +, no menu and no
//! default wallet, and folds like the other cards, to its header.
//!
//! Which wallet is of no number is `SeedSource::number`'s to say; nothing
//! here reads a path.

use super::*;

/// An account's wallets of no number, and the signers and Vector wallets of
/// no account their keys control.
#[derive(Clone, Debug, Default, PartialEq)]
pub(in crate::ui) struct OtherPaths {
    /// In the order they were added.
    pub wallets: Vec<WalletSummary>,
    /// Signers and Vector wallets of no account whose authority is one of
    /// `wallets`, listed after them.
    pub controlled: Vec<WalletSummary>,
}

impl OtherPaths {
    /// The wallets of the account `seed` of no number, and those their keys
    /// control, by where `controllers` places each wallet.
    pub(super) fn of(
        seed: SeedId,
        wallets: &[WalletSummary],
        controllers: &[Option<Controller>],
    ) -> OtherPaths {
        OtherPaths {
            wallets: wallets
                .iter()
                .filter(|wallet| {
                    wallet
                        .source
                        .as_ref()
                        .is_some_and(|source| source.seed == seed && source.number().is_none())
                })
                .cloned()
                .collect(),
            controlled: wallets
                .iter()
                .zip(controllers)
                .filter(|(_, controlled)| **controlled == Some(Controller::OtherPaths(seed)))
                .map(|(wallet, _)| wallet.clone())
                .collect(),
        }
    }

    /// Whether the account has a wallet of no number, and so the card.
    pub(in crate::ui) fn is_empty(&self) -> bool {
        self.wallets.is_empty()
    }

    /// Every wallet the card lists, in its order.
    pub(in crate::ui) fn shown(&self) -> impl Iterator<Item = &WalletSummary> {
        self.wallets.iter().chain(&self.controlled)
    }

    /// What the `current` chip says, when the wallet the app is acting as is
    /// one the card lists: on the card's header, or on the account's when
    /// the account is folded and the card with it.
    pub(in crate::ui) fn current_title(&self, current: Option<WalletId>) -> Option<String> {
        let current = current?;
        let wallet = self.shown().find(|wallet| wallet.id == current)?;
        Some(format!("Acting as {}", acting_as(wallet)))
    }
}

/// The key of the Other paths card of the account `seed`, for its fold.
pub(in crate::ui) fn other_fold_key(seed: SeedId) -> String {
    format!("{seed}/paths")
}

/// The Other paths card, inside its account's. Nothing when the account has
/// no wallet of no number.
#[component]
pub(in crate::ui) fn OtherPathsItem(
    seed: SeedId,
    other: OtherPaths,
    current: Option<WalletId>,
) -> Element {
    if other.is_empty() {
        return rsx! {};
    }
    let fold = other_fold_key(seed);
    let collapsed = is_collapsed(&fold);
    let current_title = other.current_title(current);
    let shown: Vec<WalletSummary> = other.shown().cloned().collect();
    let toggle = fold.clone();
    rsx! {
        li { class: if collapsed { "seed-sub seed-other seed-card collapsed" } else { "seed-sub seed-other seed-card" },
            aria_label: "Other paths",
            div { class: "seed-sub-head",
                button { class: "ghost icon-btn sm seed-fold",
                    r#type: "button",
                    title: if collapsed { "Show its wallets" } else { "Hide its wallets" },
                    aria_label: "Wallets at other paths",
                    aria_expanded: "{!collapsed}",
                    onclick: move |_| toggle_collapsed(&toggle),
                    Icon { glyph: Glyph::ChevronRight }
                }
                div { class: "seed-title",
                    span { class: "seed-sub-name",
                        title: "Wallets made from this account's recovery phrase at a path of your own, outside its numbers",
                        "Other paths"
                    }
                    if let Some(title) = current_title {
                        CardCurrentChip { title }
                    }
                }
            }
            if !collapsed {
                ul { class: "tree seed-body",
                    for wallet in shown {
                        CompactEntry { key: "{wallet.id}", wallet }
                    }
                }
            }
        }
    }
}

#[cfg(test)]
#[path = "other_paths_tests.rs"]
mod tests;
