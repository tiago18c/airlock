//! What came of pressing Submit, over the transaction that was sent: sending,
//! waiting for it to land, then where to go from there. One that landed moves
//! to History, or off the screen. One that did not stays, to be looked at again.
//!
//! Once one lands, the Squads multisigs it names are read again, quietly: an
//! executed change to a multisig's members or threshold shows on its card at
//! once.

use crate::state::forms::Submission;
use crate::state::session::{Session, Tab};
use crate::ui::{Glyph, Icon};
use app_core::TxStatus;
use dioxus::prelude::*;
use wallet_core::TxId;

/// Where a submitted transaction stands, as the dialog says it.
enum Stage {
    /// Under way, with what is happening.
    Working(&'static str),
    /// It landed, and did what it says.
    Landed(TxId),
    /// It landed and failed: its fee was paid.
    FailedOnChain(TxId, String),
    /// It went nowhere, and why.
    DidNotLand(String),
}

fn stage(session: &Session, submission: &Submission) -> Stage {
    match submission {
        Submission::Sending => Stage::Working("Sending it to the node…"),
        Submission::Refused(error) => Stage::DidNotLand(error.clone()),
        Submission::Sent(signature) => match session.tx_status(signature) {
            None | Some(TxStatus::Sent) => Stage::Working("Sent. Waiting for it to land…"),
            Some(TxStatus::Confirmed { .. }) => Stage::Landed(*signature),
            Some(TxStatus::Failed { error }) => Stage::FailedOnChain(*signature, error),
            Some(TxStatus::Rejected { error }) => Stage::DidNotLand(error),
            Some(TxStatus::Expired) => Stage::DidNotLand(
                "Its blockhash expired before it landed. Move it to a fresh blockhash, sign it again and submit it."
                    .into(),
            ),
            Some(TxStatus::Unknown) => Stage::DidNotLand(
                "The node did not say whether it landed. If it did, History will show it. Submitting it again is safe, because one transaction cannot land twice."
                    .into(),
            ),
            Some(TxStatus::NotSent) => Stage::DidNotLand("It was not sent.".into()),
        },
    }
}

/// What a run of several transactions the Submit screen follows is doing.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Run {
    Cleanup,
    Migrate,
    /// The creation of a Vector account, in the `of` transactions this run
    /// sends; `finishes` when the run began with it part way.
    VectorCreate {
        of: usize,
        finishes: bool,
    },
}

impl Run {
    /// Whether a transaction follows step `step`, which landed.
    fn has_next(self, step: usize) -> bool {
        match self {
            Self::Cleanup | Self::Migrate => true,
            Self::VectorCreate { of, .. } => step < of,
        }
    }

    /// What it means that step `step` landed.
    fn landed(self, step: usize) -> String {
        match self {
            Self::Cleanup => format!(
                "Step {step} of burning and closing token accounts. The next step reads the chain again first."
            ),
            Self::Migrate => {
                format!("Step {step} of moving this wallet. The next step reads the chain again first.")
            }
            Self::VectorCreate { of, finishes } if step < of => format!(
                "Transaction {step} of the {of} that {} this Vector account. The next one reads the chain again first.",
                if finishes { "finish" } else { "create" }
            ),
            Self::VectorCreate { of, finishes } => format!(
                "That was the last of the {of} transactions that {} this Vector account. It can sign now.",
                if finishes { "finish" } else { "create" }
            ),
        }
    }
}

/// The id a sent transaction is followed by. A signature is shown as it
/// always was. A v2 transaction's is the hash of its message, and says so:
/// it is not a signature, and no explorer finds a transaction by it.
#[component]
fn SentId(id: TxId) -> Element {
    rsx! {
        if id.message_hash().is_some() {
            span { class: "muted submit-id-label", "{id.label()}" }
        }
        code { class: "mono submit-sig", "{id}" }
    }
}

#[component]
pub(in crate::ui) fn SubmitProgress() -> Element {
    let session = use_context::<Session>();
    let form = session.forms.sign;
    let mut submission = form.submission;
    let mut error = form.error;
    let Some(current) = submission() else {
        return rsx! {};
    };
    let stage = stage(&session, &current);
    // Back on the transaction, the reason stays on screen.
    let mut back = move |why: String| {
        submission.set(None);
        error.set(Some(why));
    };
    let view = move |signature: TxId| {
        form.clear();
        session.open_in_history(signature);
    };
    // A step of a token cleanup, a move or the creation of a Vector
    // account: the next one follows from here.
    let run_step = crate::actions::cleanup::step_on_screen(&session)
        .map(|step| (step, Run::Cleanup))
        .or_else(|| {
            crate::actions::migrate::step_on_screen(&session).map(|step| (step, Run::Migrate))
        })
        .or_else(|| {
            crate::actions::vector_create::step_on_screen(&session)
                .map(|(step, of, finishes)| (step, Run::VectorCreate { of, finishes }))
        });
    // The last transaction of a creation leaves nothing to follow.
    let has_next = run_step.is_some_and(|(step, run)| run.has_next(step));
    let mut next_error = use_signal(|| None::<String>);
    // A node that does not show the transaction that landed yet: said, and
    // Next step stays.
    let mut next_behind = use_signal(|| None::<String>);
    // A vote, an execution or a close made in a multisig's Proposals: the
    // way back there, for the next one.
    let proposals = (form.proposals)();
    let mut continuing = use_signal(|| false);
    let landed = match &stage {
        Stage::Landed(signature) => Some(*signature),
        _ => None,
    };
    use_effect(use_reactive!(|landed| {
        if landed.is_none() {
            return;
        }
        let wire = form.wire.peek().clone().unwrap_or_default();
        let tables = form.tables.peek().clone();
        let keys: Vec<solana_pubkey::Pubkey> = wallet_core::decode_transaction(&wire, &tables)
            .map(|tx| tx.accounts.iter().map(|account| account.pubkey).collect())
            .unwrap_or_default();
        spawn(crate::actions::squads::refresh_after_landing(session, keys));
    }));
    let next_step = move |_| {
        let Some((_, run)) = run_step else {
            return;
        };
        continuing.set(true);
        next_error.set(None);
        next_behind.set(None);
        spawn(async move {
            match run {
                Run::Migrate => crate::actions::migrate::next(session).await,
                Run::Cleanup => crate::actions::cleanup::next(session).await,
                Run::VectorCreate { .. } => {
                    match crate::actions::vector_create::next(session).await {
                        Ok(()) => {}
                        // The node is behind: Next step stays, to ask again.
                        Err(crate::actions::vector_create::NotNext::Behind(err)) => {
                            next_behind.set(Some(err));
                        }
                        Err(crate::actions::vector_create::NotNext::Failed(err)) => {
                            next_error.set(Some(err));
                        }
                    }
                }
            }
            continuing.set(false);
        });
    };

    rsx! {
        div { class: "modal-backdrop",
            div { class: "modal submit-progress",
                role: "dialog",
                aria_label: "Submit",
                match stage {
                    Stage::Working(what) => rsx! {
                        div { class: "submit-stage", role: "status",
                            span { class: "submit-spin", "aria-hidden": "true" }
                            p { class: "submit-title", "{what}" }
                            if let Submission::Sent(signature) = current {
                                SentId { id: signature }
                                p { class: "hint", "Its toast follows it too, if this is closed." }
                                div { class: "btn-row",
                                    button { class: "ghost",
                                        onclick: move |_| submission.set(None),
                                        "Hide"
                                    }
                                }
                            }
                        }
                    },
                    Stage::Landed(signature) => rsx! {
                        div { class: "submit-stage done",
                            span { class: "submit-mark ok", Icon { glyph: Glyph::Check } }
                            p { class: "submit-title", "It landed." }
                            SentId { id: signature }
                            if let Some((step, run)) = run_step {
                                p { class: "hint", "{run.landed(step)}" }
                            }
                            if let Some(err) = next_error() {
                                p { class: "error", role: "alert", "{err}" }
                            }
                            if let Some(behind) = next_behind() {
                                p { class: "note", role: "status", "{behind}" }
                            }
                            div { class: "btn-row",
                                button { class: "ghost",
                                    onclick: move |_| form.clear(),
                                    "Clear"
                                }
                                button { class: if has_next || proposals.is_some() { "" } else { "primary" },
                                    onclick: move |_| view(signature),
                                    "View transaction"
                                }
                                if let Some(open) = proposals.clone() {
                                    button { class: "primary",
                                        onclick: move |_| {
                                            form.clear();
                                            session.goto(Tab::Wallets);
                                            session.open_proposals(open.wallet, open.label.clone(), open.squad);
                                        },
                                        "Back to proposals"
                                    }
                                }
                                if has_next && next_error().is_none() {
                                    button { class: "primary",
                                        disabled: continuing(),
                                        onclick: next_step,
                                        if continuing() { "Reading the chain…" } else { "Next step" }
                                    }
                                }
                            }
                        }
                    },
                    Stage::FailedOnChain(signature, why) => rsx! {
                        div { class: "submit-stage failed", role: "alert",
                            span { class: "submit-mark danger", Icon { glyph: Glyph::Alert } }
                            p { class: "submit-title", "It landed, and failed." }
                            p { class: "error", "{why}" }
                            p { class: "hint", "Its fee was paid. Nothing else it did stayed." }
                            div { class: "btn-row",
                                button {
                                    onclick: move |_| view(signature),
                                    "View transaction"
                                }
                                button { class: "primary",
                                    onclick: move |_| back(format!("It landed, and failed: {why}")),
                                    "Back to review"
                                }
                            }
                        }
                    },
                    Stage::DidNotLand(why) => rsx! {
                        div { class: "submit-stage failed", role: "alert",
                            span { class: "submit-mark danger", Icon { glyph: Glyph::Alert } }
                            p { class: "submit-title", "It did not land." }
                            p { class: "error", "{why}" }
                            div { class: "btn-row",
                                button { class: "primary",
                                    onclick: move |_| back(why.clone()),
                                    "Back to review"
                                }
                            }
                        }
                    },
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::Run;

    /// A token cleanup and a move go on until the next step finds nothing
    /// left. A Vector account's creation knows how many transactions it
    /// takes: none follows the last, which says the wallet can sign now.
    #[test]
    fn a_run_offers_a_next_step_until_its_last_transaction_landed() {
        assert!(Run::Cleanup.has_next(7));
        assert!(Run::Migrate.has_next(1));
        let create = Run::VectorCreate {
            of: 6,
            finishes: false,
        };
        for step in 1..6 {
            assert!(create.has_next(step), "{step}");
            let said = create.landed(step);
            assert!(
                said.starts_with(&format!("Transaction {step} of the 6 that create")),
                "{said}"
            );
            assert!(said.contains("reads the chain again"), "{said}");
        }
        assert!(!create.has_next(6));
        assert_eq!(
            create.landed(6),
            "That was the last of the 6 transactions that create this Vector account. It can sign now."
        );
        // A run that began part way counts from there, and finishes it.
        let finish = Run::VectorCreate {
            of: 4,
            finishes: true,
        };
        assert!(finish
            .landed(1)
            .starts_with("Transaction 1 of the 4 that finish this Vector account"));
        assert!(!finish.has_next(4));
        assert_eq!(
            finish.landed(4),
            "That was the last of the 4 transactions that finish this Vector account. It can sign now."
        );
        // One a transaction, as when two no longer fit: twelve.
        let alone = Run::VectorCreate {
            of: 12,
            finishes: false,
        };
        assert!(alone.has_next(6));
        assert!(!alone.has_next(12));
        assert!(Run::Cleanup.landed(2).starts_with("Step 2 of burning"));
        assert!(Run::Migrate.landed(1).starts_with("Step 1 of moving"));
    }
}
