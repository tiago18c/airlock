//! Keeping a Squads wallet's record in step with its multisig on chain.
//!
//! A multisig's members, threshold, time lock, config authority and rent
//! collector are read from the chain and kept on its record, which the
//! wallet's card, its Details, its Settings and the route a transaction takes
//! all read. They change on chain when the members vote a change, so they are
//! read again: for every multisig once the vault is unlocked and the node
//! answers (the online shell starts that), whenever the Proposals modal reads
//! one, after a transaction that names one lands from Review and Sign (an
//! executed change to the multisig takes effect at once), and by hand from
//! the wallet's Details.
//!
//! A change to the multisig itself is proposed from the wallet's Settings
//! ([`propose_change`]): read fresh, vetted, built, and opened on Review and
//! Sign like every other transaction.
//!
//! What the chain says is about the cluster the app is on. A multisig that is
//! not there keeps what its record has, and so does one the node could not be
//! asked about. The vault is written only when something changed.
//!
//! A smart account's address comes from a number each network counts on its
//! own, so the same address is another's account on another network. Its
//! record names its network, and it is neither read nor shown an address for
//! on another. One created here waits, with no address, until the chain shows
//! that its own creation landed.

use crate::state::session::{Session, WalletSummary};
use crate::{SignLoad, TxSource};
use dioxus::prelude::ReadableExt;
use solana_pubkey::Pubkey;
use solana_signature::Signature;
use wallet_core::proposals::{change_proposal, vet_change, ChangeDraft};
use wallet_core::squads::{
    Squad, SquadChanges, SquadConfig, SquadNetwork, SquadState, SquadsProgram,
};
use wallet_core::{Cluster, SolanaRpc, WalletId, WalletKind};
use wallet_flows::squads::Lookup;

/// The first of this device's wallets that is one of `members`.
pub(crate) fn local_member(wallets: &[WalletSummary], members: &[Pubkey]) -> Option<WalletId> {
    super::wallets::member_candidates(wallets)
        .into_iter()
        .find(|wallet| {
            wallet
                .address
                .is_some_and(|address| members.contains(&address))
        })
        .map(|wallet| wallet.id)
}

/// Keep `read` on `kind`, a multisig's record, as one function does for every
/// way a reading arrives. When the members were never read before and nobody
/// acts for it yet, the first wallet of this device that is a member is
/// chosen. A choice the person made is never replaced: a wallet that is no
/// longer a member stays chosen and is shown as such.
pub fn apply_reading(
    kind: &mut WalletKind,
    read: &SquadConfig,
    wallets: &[WalletSummary],
) -> SquadChanges {
    let changes = kind.set_squad_config(read);
    let unchosen = matches!(
        kind,
        WalletKind::Squads {
            member_wallet: None,
            ..
        }
    );
    if changes.first_read && unchosen {
        let keys: Vec<Pubkey> = read.members.iter().map(|member| member.key).collect();
        kind.set_member_wallet(local_member(wallets, &keys));
    }
    changes
}

/// Keep what was read of the multisig of wallet `id` on `here`. Writes the
/// vault only when the record changes, and only while it is unlocked. Answers
/// what changed, or `None` when the wallet is gone or is not a multisig, or
/// when what was read is not this multisig but another at its address
/// ([`WalletKind::is_squad_read`], which `asked` is for): nothing of it is
/// kept.
pub fn keep_reading(
    session: Session,
    id: WalletId,
    state: &SquadState,
    here: &SquadNetwork,
    asked: bool,
) -> Option<SquadChanges> {
    let wallets = session.wallet_summaries();
    let before = wallets
        .iter()
        .find(|wallet| wallet.id == id)?
        .contract
        .clone()
        .filter(|kind| kind.squad().is_some() && kind.squad_creator().is_none())?;
    let read = SquadConfig::from(state);
    if !before.is_squad_read(here, &read, asked) {
        not_found(session, id, &before);
        return None;
    }
    let keep = |kind: &mut WalletKind| {
        kind.set_squad_network(here.clone());
        apply_reading(kind, &read, &wallets)
    };
    let mut after = before.clone();
    let changes = keep(&mut after);
    if after != before && session.is_unlocked() {
        let _ = session.update_wallet(id, |kind| {
            keep(kind);
        });
    }
    Some(changes)
}

/// The smart account of wallet `id`, whose record is `kind`, is not what the
/// node has at its address. When the record says no network, it says from now
/// on that none is known, so that its address is not shown until it is found.
fn not_found(session: Session, id: WalletId, kind: &WalletKind) {
    let mut after = kind.clone();
    after.set_squad_network(SquadNetwork::default());
    let unsaid = kind.squad_network().is_none() && kind.squad_creator().is_none();
    if unsaid && after != *kind && session.is_unlocked() {
        let _ = session.update_wallet(id, |kind| {
            kind.set_squad_network(SquadNetwork::default());
        });
    }
}

/// Take the smart account of wallet `id`, which this device sent the creation
/// of, once the chain shows that creation: from then on it is a wallet, named
/// in the address book. Answers whether it is. What the account holds is not
/// enough, as anyone who took its number first may have given it the same
/// members (see [`Squad::is_created_by`]).
async fn land(
    session: Session,
    rpc: &dyn SolanaRpc,
    (id, squad, creator): (WalletId, Squad, Pubkey),
    state: &SquadState,
    here: &SquadNetwork,
) -> Result<bool, String> {
    let sent_here = creations_sent_here(&session, &squad, &creator);
    if !wallet_flows::squads::was_created_by(rpc, &squad, &creator, &sent_here)
        .await
        .map_err(super::sentence)?
    {
        return Ok(false);
    }
    session
        .land_squad(id, here.clone(), &SquadConfig::from(state))
        .map_err(super::sentence)?;
    Ok(true)
}

/// The transactions sent from this device that create `squad`, newest first.
fn creations_sent_here(session: &Session, squad: &Squad, creator: &Pubkey) -> Vec<Signature> {
    let cluster = session.cluster();
    let history = session.history.peek();
    history
        .on(&cluster)
        .filter(|entry| entry.label.is_some())
        .filter(|entry| {
            history
                .wire(entry)
                .is_some_and(|wire| squad.is_created_by(&wire, creator))
        })
        .map(|entry| entry.signature)
        .take(CREATIONS_READ)
        .collect()
}

/// How many of the creations sent from here are asked for by signature.
const CREATIONS_READ: usize = 4;

/// The multisigs among this device's wallets, or among `only` when given.
fn squads_of(session: Session, only: Option<&[WalletId]>) -> Vec<(WalletId, WalletKind, Squad)> {
    session
        .wallet_summaries()
        .into_iter()
        .filter(|wallet| only.is_none_or(|only| only.contains(&wallet.id)))
        .filter_map(|wallet| {
            let kind = wallet.contract?;
            let squad = kind.squad()?;
            Some((wallet.id, kind, squad))
        })
        .collect()
}

/// Read again every multisig among `only`, or all of them when `None`, in one
/// request, and keep what changed. Quiet: a node that does not answer, or a
/// multisig that is not on this cluster, changes nothing and says nothing.
/// A smart account that is on another network is not asked for.
pub async fn refresh_quietly(session: Session, only: Option<Vec<WalletId>>) {
    refresh(session, only.as_deref(), false).await;
}

/// [`refresh_quietly`] for multisigs the person just added: what the node has
/// at their address on this network is what they meant.
pub(crate) async fn refresh_added(session: Session, ids: &[WalletId]) {
    refresh(session, Some(ids), true).await;
}

/// [`refresh_quietly`] for the smart accounts alone, once the network
/// changed: the ones that are on it were not read on the last.
pub async fn refresh_smart_accounts(session: Session) {
    let ids: Vec<WalletId> = squads_of(session, None)
        .into_iter()
        .filter(|(_, _, squad)| squad.program == SquadsProgram::SmartAccount)
        .map(|(id, ..)| id)
        .collect();
    refresh(session, Some(&ids), false).await;
}

async fn refresh(session: Session, only: Option<&[WalletId]>, asked: bool) {
    let here = SquadNetwork::of(&session.cluster());
    let mut squads = squads_of(session, only);
    squads.retain(|(_, kind, _)| kind.squad_may_be_on(&here));
    if squads.is_empty() || !session.is_unlocked() {
        return;
    }
    let Ok(rpc) = session.rpc() else {
        return;
    };
    let addresses: Vec<Squad> = squads.iter().map(|(.., squad)| *squad).collect();
    let found = wallet_flows::squads::look_up_all(Some(rpc.as_ref()), &addresses).await;
    for ((id, kind, squad), lookup) in squads.into_iter().zip(found) {
        match (lookup, kind.squad_creator()) {
            (Lookup::Found(state), Some(creator)) => {
                let _ = land(session, rpc.as_ref(), (id, squad, creator), &state, &here).await;
            }
            (Lookup::Found(state), None) => {
                keep_reading(session, id, &state, &here, asked);
            }
            (Lookup::NotAMultisig | Lookup::Unreadable, _) => not_found(session, id, &kind),
            (Lookup::Unreachable, _) => {}
        }
    }
}

/// The multisigs among this device's wallets that `keys` name.
pub fn squads_named(session: Session, keys: &[Pubkey]) -> Vec<WalletId> {
    squads_of(session, None)
        .into_iter()
        .filter(|(.., squad)| keys.contains(&squad.address))
        .map(|(id, ..)| id)
        .collect()
}

/// After a transaction that names `keys` landed: read again the multisigs
/// among them, quietly. A change to a multisig executes at once, so its
/// card, Details and Proposals follow without a refresh by hand. Reading
/// one that did not change writes nothing. One that was just created is read
/// a few times, as a node may show the account later than the transaction.
pub async fn refresh_after_landing(session: Session, keys: Vec<Pubkey>) {
    let mut ids = squads_named(session, &keys);
    for _ in 0..CREATED_TRIES {
        if ids.is_empty() {
            return;
        }
        refresh_quietly(session, Some(ids.clone())).await;
        let here = SquadNetwork::of(&session.cluster());
        ids = squads_of(session, Some(&ids))
            .into_iter()
            .filter(|(_, kind, _)| kind.squad_creator().is_some() && kind.squad_may_be_on(&here))
            .map(|(id, ..)| id)
            .collect();
        if !ids.is_empty() {
            crate::rt::sleep(CREATED_PAUSE).await;
        }
    }
}

/// How often a smart account whose creation just landed is read, and how long
/// apart, before it is left for the next start or a refresh by hand.
const CREATED_TRIES: usize = 5;
const CREATED_PAUSE: std::time::Duration = std::time::Duration::from_secs(2);

/// Read the multisig of wallet `id` again, by hand, and keep what changed.
/// Answers what to tell the person: what changed, or that nothing did. The
/// vault has to be unlocked, as for any change to a wallet.
pub async fn refresh_by_hand(session: Session, id: WalletId) -> Result<String, String> {
    let (_, kind, squad) = squads_of(session, Some(&[id]))
        .into_iter()
        .next()
        .ok_or_else(|| "That wallet is not a multisig on this device.".to_string())?;
    let cluster = session.cluster();
    let here = SquadNetwork::of(&cluster);
    let rpc = session.rpc().ok();
    let words = cluster.network_key();
    let words = Cluster::network_words(&words);
    if let Some(on) = (kind.squad_network())
        .filter(|_| !kind.squad_may_be_on(&here))
        .and_then(SquadNetwork::key)
    {
        return Err(format!(
            "This smart account is on {}. Switch the network in Settings to read it.",
            Cluster::network_words(on)
        ));
    }
    match (
        wallet_flows::squads::look_up(rpc.as_deref(), &squad).await,
        kind.squad_creator(),
    ) {
        (Lookup::Found(state), Some(creator)) => {
            let rpc = session.rpc().map_err(super::sentence)?;
            if land(session, rpc.as_ref(), (id, squad, creator), &state, &here).await? {
                Ok(format!("It is created on {words}."))
            } else {
                Err(format!(
                    "Someone else's account may have taken this number on {words}: the transaction that creates yours was not found."
                ))
            }
        }
        (Lookup::NotAMultisig, Some(_)) => Err(format!("It is not on {words} yet.")),
        (Lookup::Found(state), None) => {
            let changes = keep_reading(session, id, &state, &here, true).ok_or_else(|| {
                format!(
                    "The account with this number on {words} is not this one: none of its members is. What is shown was kept as it was."
                )
            })?;
            // A wallet or contact is called by its name, anyone else by
            // their address.
            let directory = session.directory.peek().clone();
            let name = |key: &Pubkey| {
                directory
                    .label_of(key)
                    .unwrap_or_else(|| wallet_core::short_pubkey(key))
            };
            let said = changes.sentences(squad.program, &SquadConfig::from(&state), &name);
            Ok(if said.is_empty() {
                format!("Read again from {words}. Nothing changed.")
            } else {
                said.join(" ")
            })
        }
        (Lookup::NotAMultisig, None) => {
            not_found(session, id, &kind);
            Err(format!(
                "This multisig is not on {words}, so what is shown was kept as it was. It may be on another network: switch the network in Settings to read it there."
            ))
        }
        (Lookup::Unreadable, _) => Err(format!(
            "The account on {words} belongs to the Squads program but does not read as a multisig, so what is shown was kept as it was."
        )),
        (Lookup::Unreachable, _) => Err(
            "The node did not answer, so what is shown was kept as it was. Try again once it does.".into(),
        ),
    }
}

/// Propose `draft` to the multisig of wallet `id` from this device, and open
/// the transaction on Review and Sign; nothing is signed here.
///
/// The multisig is read again first, and what was read kept, so the change
/// is vetted and numbered on the multisig as it is now. It is refused in one
/// sentence when the program would refuse it, when it changes nothing, when
/// the multisig is controlled, and when the acting member may not propose.
/// The members of this device approve it, and execute it when that already
/// reaches the threshold, as far as one transaction takes them (see
/// `wallet_core::proposals::change_proposal`).
pub async fn propose_change(
    session: Session,
    id: WalletId,
    draft: ChangeDraft,
) -> Result<(), String> {
    let (label, squad) = session
        .wallet_summaries()
        .into_iter()
        .find(|wallet| wallet.id == id)
        .and_then(|wallet| Some((wallet.label.clone(), wallet.contract.as_ref()?.squad()?)))
        .ok_or_else(|| "That wallet is not a multisig on this device.".to_string())?;
    let here = SquadNetwork::of(&session.cluster());
    let rpc = session.rpc().map_err(super::sentence)?;
    let state = match wallet_flows::squads::look_up(Some(rpc.as_ref()), &squad).await {
        Lookup::Found(state) => state,
        Lookup::NotAMultisig | Lookup::Unreadable => {
            return Err("This multisig could not be read on this network.".into())
        }
        Lookup::Unreachable => {
            return Err("The node did not answer. Try again once it does.".into())
        }
    };
    // Not this multisig but another at its address: nothing is proposed to it.
    keep_reading(session, id, &state, &here, false)
        .ok_or_else(|| format!("{label} is not on this network."))?;
    let directory = session.directory.peek().clone();
    let name = |key: &Pubkey| {
        directory
            .label_of(key)
            .unwrap_or_else(|| wallet_core::short_pubkey(key))
    };
    let actions = draft.actions(&state);
    vet_change(squad.program, &state, &actions, super::unix_now())
        .map_err(|why| why.said().text(&name))?;
    let payer = session
        .route_of(id)
        .map_err(super::sentence)?
        .fee_payer
        .map(|(_, payer)| payer)
        .ok_or_else(|| "Nothing on this device can pay fees for this wallet.".to_string())?;
    let (chosen, row_nonce) = session.chosen_members(id, &state);
    let proposal =
        change_proposal(&state, &chosen, row_nonce).map_err(|why| why.said().text(&name))?;
    let (wire, height) = wallet_flows::squads::propose_change_for(
        rpc.as_ref(),
        &squad,
        &actions,
        &proposal,
        payer,
        |tx| session.offline_nonce_for(tx),
        row_nonce,
        &session.typed_signers(),
    )
    .await
    .map_err(super::sentence)?;
    session.open_in_sign(
        SignLoad::new(wire, TxSource::Wallets)
            .with_note(format!("This proposes a change to {label}."))
            .expiring_at(height),
    );
    Ok(())
}

#[cfg(test)]
mod tests;
