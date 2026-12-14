//! Add wallet's source "An account of this vault", for the Vector and
//! Programmatic signer forms: an account whose recovery phrase is on this
//! device, and a number of it. Nothing is typed: the session makes the
//! wallet from the account.

use super::*;
use wallet_core::vector::SchemeId;
use wallet_core::{default_label, SeedId, SeedKind, SubAccount};

/// An account and a number of it, as a form shows them before adding.
#[derive(Clone, PartialEq)]
pub(in crate::ui) struct AccountPick {
    pub seed: SeedId,
    /// The account's name.
    pub label: String,
    pub sub: u32,
    /// The number as it is kept, with its public keys. `None` for a new
    /// sub-account, which is opened on Add.
    pub open: Option<SubAccount>,
    /// The kinds added at this number on this device.
    pub added: Vec<SeedKind>,
    /// An XMSS wallet added here now comes in restored.
    pub xmss_restored: bool,
}

impl AccountPick {
    pub fn has(&self, kind: SeedKind) -> bool {
        self.added.contains(&kind)
    }

    /// The kind was closed on chain at this number, and its key is not used
    /// again.
    pub fn closed(&self, kind: SeedKind) -> bool {
        let stateful = match kind {
            SeedKind::Vector { scheme } => scheme.is_stateful(),
            SeedKind::Key | SeedKind::Signer => false,
        };
        stateful
            && self
                .open
                .as_ref()
                .is_some_and(|open| open.closed.contains(&kind))
    }

    /// The name a wallet of `kind` gets when the label is left empty.
    pub fn default_label(&self, kind: SeedKind) -> String {
        default_label(&self.label, self.sub, kind)
    }

    /// Adding `kind` adds the Key too, since it signs through it.
    pub fn adds_key(&self, kind: SeedKind) -> bool {
        let through_key = match kind {
            SeedKind::Signer => true,
            SeedKind::Vector { scheme } => scheme == SchemeId::Ed25519,
            SeedKind::Key => false,
        };
        through_key && !self.has(SeedKind::Key)
    }
}

/// Whether an account makes a Vector wallet of `scheme`. Winternitz has no
/// phrase derivation.
pub(in crate::ui) fn account_makes(scheme: SchemeId) -> bool {
    match scheme {
        SchemeId::Ed25519 | SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Xmss => true,
        SchemeId::Winternitz => false,
    }
}

/// The account `seed` chooses among the ones here, or the first.
fn chosen_seed(here: &[SeedId], seed: Option<SeedId>) -> Option<SeedId> {
    seed.filter(|seed| here.contains(seed))
        .or_else(|| here.first().copied())
}

/// What the form shows of the account and number chosen, when there is an
/// account here to choose.
pub(in crate::ui) fn account_pick(
    session: Session,
    seed: Option<SeedId>,
    sub: u32,
) -> Option<AccountPick> {
    let seed = chosen_seed(&session.seeds_here(), seed)?;
    let view = (session.wallets)();
    let record = view.seeds.iter().find(|known| known.id == seed)?;
    let open = record.sub(sub).cloned();
    let added = view
        .summaries
        .iter()
        .filter(|wallet| {
            wallet
                .source
                .as_ref()
                .is_some_and(|source| source.seed == seed && source.sub == sub)
        })
        .filter_map(|wallet| wallet.seed_kind)
        .collect();
    Some(AccountPick {
        seed,
        label: record.label.clone(),
        sub,
        open,
        added,
        xmss_restored: record.xmss_comes_restored(sub),
    })
}

/// "The account itself", then a sub-account by its name, "Payroll", or
/// "Sub-account 2" while it has none (D31).
fn number_name(sub: &SubAccount) -> String {
    match (sub.index, sub.label.as_deref()) {
        (0, _) => "The account itself".into(),
        (_, Some(label)) => label.to_string(),
        (n, None) => format!("Sub-account {n}"),
    }
}

/// The account and number pickers. `seed` and `sub` are the form's.
#[component]
pub(in crate::ui) fn AccountSource(seed: Signal<Option<SeedId>>, sub: Signal<u32>) -> Element {
    let session = use_context::<Session>();
    let here = session.seeds_here();
    let chosen = chosen_seed(&here, seed());
    let view = (session.wallets)();
    let accounts: Vec<(SeedId, String)> = here
        .iter()
        .filter_map(|id| {
            view.seeds
                .iter()
                .find(|known| known.id == *id)
                .map(|known| (known.id, known.label.clone()))
        })
        .collect();
    let numbers: Vec<SubAccount> = chosen
        .and_then(|id| view.seeds.iter().find(|known| known.id == id))
        .map(|known| known.subs.clone())
        .unwrap_or_default();
    let next = chosen.and_then(|id| session.next_sub(id));
    let picked = sub();

    rsx! {
        label { "Account"
            select {
                onchange: move |evt| {
                    let at = evt.value().parse::<usize>().ok();
                    let ids = session.seeds_here();
                    seed.set(at.and_then(|at| ids.get(at).copied()));
                    sub.set(0);
                },
                for (at, (id, name)) in accounts.iter().enumerate() {
                    option {
                        key: "{at}",
                        value: "{at}",
                        selected: chosen == Some(*id),
                        "{name}"
                    }
                }
            }
        }
        label { "Number"
            select {
                onchange: move |evt| {
                    if let Ok(number) = evt.value().parse::<u32>() {
                        sub.set(number);
                    }
                },
                for open in numbers.iter() {
                    option {
                        key: "{open.index}",
                        value: "{open.index}",
                        selected: picked == open.index,
                        "{number_name(open)}"
                    }
                }
                if let Some(next) = next {
                    option {
                        value: "{next}",
                        selected: picked == next,
                        "New sub-account ({next})"
                    }
                }
            }
        }
    }
}
