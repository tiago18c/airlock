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
    let route = session.route_of(id).map_err(|err| err.to_string())?;
    let Some((_, payer)) = route.fee_payer else {
        return Err("Pick a hot wallet to pay fees first.".into());
    };
    let (scheme, key) = super::wallets::vector_key_of(&session, id)?;
    let rpc = session.rpc().map_err(|err| err.to_string())?;
    let step = wallet_flows::vector::initialize_step(rpc.as_ref(), payer, scheme, &key)
        .await
        .map_err(|err| err.to_string())?
        .ok_or_else(|| "This Vector wallet is already initialized on this cluster.".to_string())?;
    session.open_in_sign(
        SignLoad::new(step.prepared.wire, TxSource::Wallets)
            .with_note(step.prepared.note)
            .expiring_at(Some(step.height)),
    );
    let mut run = session.forms.vector_create.run;
    run.set((step.of > 1).then(|| VectorCreateRun {
        wallet: id,
        step: step.step,
        of: step.of,
        flow: *session.forms.sign.flow.peek(),
    }));
    Ok(())
}

/// The transaction of a creation that is on the Sign screen, as its number
/// and how many there are, when there is one.
pub fn step_on_screen(session: &Session) -> Option<(usize, usize)> {
    let run = session.forms.vector_create.run.read();
    let run = run.as_ref()?;
    let on_screen = *session.forms.sign.flow.read();
    (run.flow.is_some() && run.flow == on_screen).then_some((run.step, run.of))
}

/// The transaction on the Sign screen landed: put the next one there. The
/// run ends when the last one is on screen, or when the next cannot be
/// made; Initialize goes on from the chain then.
pub async fn next(session: Session) -> Result<(), String> {
    let Some(run) = session.forms.vector_create.run.peek().clone() else {
        return Ok(());
    };
    let made = start(session, run.wallet).await;
    if made.is_err() {
        let mut runs = session.forms.vector_create.run;
        runs.set(None);
    }
    made.map_err(|err| {
        format!(
            "Transaction {} of {} landed, but the next one could not be made: {}. Initialize in the wallet's Settings goes on from where the chain has it.",
            run.step,
            run.of,
            err.trim_end_matches('.')
        )
    })
}
