//! Creating a Vector account, one transaction at a time.
//!
//! [`start`] reads the account from the chain and puts the first
//! transaction still to come on the Sign screen. An account that takes more
//! than one is remembered as a run for the session only: once a transaction
//! lands, Submit offers [`next`], which reads the chain again and puts the
//! one after it there. A creation that stops anywhere goes on from the
//! chain the next time Initialize is pressed, here or on another device.

use crate::state::forms::{SignLoad, TxSource, VectorCreateRun};
use crate::state::session::Session;
use dioxus::prelude::{ReadableExt, WritableExt};
use wallet_core::WalletId;

/// Put the next transaction that creates wallet `id`'s account on the Sign
/// screen. Refused when the account is complete, or something else is at
/// its address.
pub async fn start(session: Session, id: WalletId) -> Result<(), String> {
    go_on(session, id, None).await
}

/// [`start`], for a run that sent what `so_far` says: the next of it.
async fn go_on(
    session: Session,
    id: WalletId,
    so_far: Option<wallet_flows::vector::SoFar>,
) -> Result<(), String> {
    let route = session.route_of(id).map_err(|err| err.to_string())?;
    let Some((_, payer)) = route.fee_payer else {
        return Err("Pick a hot wallet to pay fees first.".into());
    };
    let keys = super::wallets::vector_key_of(&session, id)?;
    let rpc = session.rpc().map_err(|err| err.to_string())?;
    let step = wallet_flows::vector::initialize_step_for(
        rpc.as_ref(),
        payer,
        &keys,
        so_far,
        &session.typed_signers(),
    )
    .await
    .map_err(|err| err.to_string())?
    .ok_or_else(|| "This Vector wallet is already initialized on this cluster.".to_string())?;
    session.open_in_sign(
        SignLoad::new(step.prepared.wire, TxSource::Wallets)
            .with_note(step.prepared.note)
            .expiring_at(Some(step.height)),
    );
    let label = session
        .wallet_summaries()
        .into_iter()
        .find(|wallet| wallet.id == id)
        .map(|wallet| wallet.label)
        .unwrap_or_default();
    let mut run = session.forms.vector_create.run;
    run.set((step.of > 1).then(|| VectorCreateRun {
        wallet: id,
        label,
        step: step.step,
        of: step.of,
        finishes: step.finishes,
        flow: *session.forms.sign.flow.peek(),
        from_len: step.from_len,
        to_len: step.to_len,
    }));
    Ok(())
}

/// What Review and Sign says of a creation's transaction it shows, before
/// it is signed: which of how many this run sends, and whose account it
/// creates, or finishes when the run began part way.
pub fn creation_line(session: &Session) -> Option<String> {
    let (step, of, _) = step_on_screen(session)?;
    let run = session.forms.vector_create.run.read();
    let (label, verb) = run.as_ref().map_or((String::new(), "create"), |run| {
        (
            run.label.clone(),
            if run.finishes { "finish" } else { "create" },
        )
    });
    Some(format!(
        "Transaction {step} of the {of} that {verb} the account of {label}.{}",
        if step == of {
            " This is the last: once it lands the wallet can sign."
        } else {
            " The wallet cannot sign until the last has landed."
        }
    ))
}

/// Why [`next`] put no transaction on the Sign screen.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum NotNext {
    /// The node does not show the transaction that landed yet: asking
    /// again in a moment goes on. The run is kept.
    Behind(String),
    /// The next transaction could not be made. The run ends: Initialize
    /// goes on from the chain.
    Failed(String),
}

/// How long [`next`] waits for the node between reads, while it does not
/// show the transaction that landed.
#[cfg(not(test))]
const CATCH_UP: [u64; 2] = [1_500, 3_000];
#[cfg(test)]
const CATCH_UP: [u64; 2] = [10, 10];

/// The transaction of a creation that is on the Sign screen, as its number
/// and how many the run sends, when there is one, and whether the run
/// finishes an account begun before it.
pub fn step_on_screen(session: &Session) -> Option<(usize, usize, bool)> {
    let run = session.forms.vector_create.run.read();
    let run = run.as_ref()?;
    let on_screen = *session.forms.sign.flow.read();
    (run.flow.is_some() && run.flow == on_screen).then_some((run.step, run.of, run.finishes))
}

/// The transaction on the Sign screen landed: put the next one there. The
/// run ends when the last one is on screen, or when the next cannot be
/// made; Initialize goes on from the chain then.
///
/// A node that does not show the transaction that landed yet would plan the
/// same one again: it is read again, a little later, and if it still does
/// not, nothing is put on screen and the person is told to ask again
/// ([`NotNext::Behind`]).
pub async fn next(session: Session) -> Result<(), NotNext> {
    let Some(run) = session.forms.vector_create.run.peek().clone() else {
        return Ok(());
    };
    if !caught_up(session, &run).await {
        return Err(NotNext::Behind(format!(
            "Transaction {} of {} landed, but the node does not show it yet: it still has the account as it was, so the same transaction would be offered again. Press Next step again in a moment.",
            run.step, run.of
        )));
    }
    let made = go_on(
        session,
        run.wallet,
        Some(wallet_flows::vector::SoFar {
            landed: run.step,
            from_nothing: !run.finishes,
            at: run.to_len,
        }),
    )
    .await;
    if made.is_err() {
        let mut runs = session.forms.vector_create.run;
        runs.set(None);
    }
    made.map_err(|err| {
        NotNext::Failed(format!(
            "Transaction {} of {} landed, but the next one could not be made: {}. Initialize in the wallet's Settings goes on from where the chain has it.",
            run.step,
            run.of,
            err.trim_end_matches('.')
        ))
    })
}

/// The node has the account past where `run`'s transaction found it, now
/// or after waiting [`CATCH_UP`]. A node that cannot be asked, or a wallet
/// that cannot be read, is not waited for: [`start`] says what is wrong.
async fn caught_up(session: Session, run: &VectorCreateRun) -> bool {
    let (Ok(keys), Ok(rpc)) = (
        super::wallets::vector_key_of(&session, run.wallet),
        session.rpc(),
    ) else {
        return true;
    };
    for wait in std::iter::once(0).chain(CATCH_UP) {
        if wait > 0 {
            crate::rt::sleep(std::time::Duration::from_millis(wait)).await;
        }
        match wallet_flows::vector::landed_past(rpc.as_ref(), &keys, run.from_len).await {
            Ok(false) => continue,
            Ok(true) | Err(_) => return true,
        }
    }
    false
}

#[cfg(test)]
mod tests;
