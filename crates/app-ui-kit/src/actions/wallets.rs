//! Adding the wallets that are more than a key, and setting them up.

use crate::state::forms::{SendAsset, SignLoad, TxSource};
use crate::state::session::{Session, WalletSummary};
use solana_pubkey::Pubkey;
use wallet_core::squads::{Squad, SquadConfig, SquadNetwork, SquadsProgram};
use wallet_core::{SeedId, WalletClass, WalletId, WalletRecord};
use wallet_flows::squads::Lookup;

/// Wallets that can be a multisig member from this device. A typed signer
/// is none: a member signs with an Ed25519 key, or is a wallet one signs
/// for.
pub fn member_candidates(wallets: &[WalletSummary]) -> Vec<WalletSummary> {
    wallets
        .iter()
        .filter(|wallet| !wallet.wrong_key)
        .filter(|wallet| wallet.typed_signer.is_none())
        .filter(|wallet| {
            matches!(wallet.class, WalletClass::Hot | WalletClass::Offline)
                || wallet.contract.as_ref().is_some_and(|kind| {
                    kind.signer_authority().is_some() || kind.vector_settings().is_some()
                })
        })
        .cloned()
        .collect()
}

/// Wallets that can approve together with the acting member `acting` of a
/// multisig: what can be a member, without the acting one. When `members`
/// was read from the chain, only the wallets among them.
pub fn together_candidates(
    wallets: &[WalletSummary],
    acting: Option<WalletId>,
    members: &[Pubkey],
) -> Vec<WalletSummary> {
    member_candidates(wallets)
        .into_iter()
        .filter(|wallet| Some(wallet.id) != acting)
        .filter(|wallet| {
            members.is_empty()
                || wallet
                    .address
                    .is_some_and(|address| members.contains(&address))
        })
        .collect()
}

/// Something the row of a multisig has to say about the wallets chosen to
/// approve together.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TogetherNote {
    /// Programmatic signers are chosen and none has an signer nonce account.
    NoSignerNonce,
    /// An offline wallet is chosen and the row names no durable nonce.
    OfflineWithoutNonce,
    /// An offline wallet and a programmatic signer are both chosen.
    OfflineBesideProgrammatic,
}

/// What a choice of wallets that approve together comes to.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct TogetherChoice {
    /// The acting member and the wallets chosen with it. Zero when nobody
    /// was chosen with it.
    pub members: usize,
    /// An offline wallet is among them, so the row asks for a durable nonce.
    pub wants_nonce: bool,
    pub notes: Vec<TogetherNote>,
}

/// What the row says about `approves_with` voting together with `acting`.
pub fn together_choice(
    wallets: &[WalletSummary],
    acting: Option<WalletId>,
    approves_with: &[WalletId],
    approval_nonce: Option<Pubkey>,
) -> TogetherChoice {
    let find = |id: &WalletId| wallets.iter().find(|wallet| wallet.id == *id);
    let others: Vec<&WalletSummary> = approves_with.iter().filter_map(find).collect();
    let Some(acting) = acting
        .as_ref()
        .and_then(find)
        .filter(|_| !others.is_empty())
    else {
        return TogetherChoice::default();
    };
    let chosen: Vec<&WalletSummary> = std::iter::once(acting).chain(others).collect();
    let offline = chosen
        .iter()
        .any(|wallet| wallet.class == WalletClass::Offline);
    let signers: Vec<bool> = chosen
        .iter()
        .filter_map(|wallet| {
            let kind = wallet.contract.as_ref()?;
            kind.signer_authority()?;
            Some(kind.signer_nonce().is_some())
        })
        .collect();
    let mut notes = Vec::new();
    if !signers.is_empty() && !signers.contains(&true) {
        notes.push(TogetherNote::NoSignerNonce);
    }
    if offline && approval_nonce.is_none() {
        notes.push(TogetherNote::OfflineWithoutNonce);
    }
    if offline && !signers.is_empty() {
        notes.push(TogetherNote::OfflineBesideProgrammatic);
    }
    TogetherChoice {
        members: chosen.len(),
        wants_nonce: offline,
        notes,
    }
}

/// A Squads wallet record for `squad`, with what was read of it when it was,
/// acted on by the first local member.
fn squads_record(
    session: Session,
    label: String,
    squad: Squad,
    read: Option<&SquadConfig>,
    fee_payer: Option<WalletId>,
) -> WalletRecord {
    let mut wallet = WalletRecord::squads(label, squad, Vec::new(), 0);
    if let Some(read) = read {
        super::squads::apply_reading(&mut wallet.kind, read, &session.wallet_summaries());
    }
    wallet.kind.set_fee_payer(fee_payer);
    wallet
}

/// Add a multisig that already exists. Its members, threshold and the rest of
/// its configuration come from the chain when it can be reached. The new
/// wallet becomes the current one.
pub async fn add_existing_squad(
    session: Session,
    label: String,
    squad: Squad,
    fee_payer: Option<WalletId>,
) -> Result<(), String> {
    let here = SquadNetwork::of(&session.cluster());
    let rpc = session.rpc().ok();
    let found = wallet_flows::squads::look_up(rpc.as_deref(), &squad).await;
    let read = match found {
        Lookup::Found(state) => Some(SquadConfig::from(&state)),
        Lookup::NotAMultisig => {
            return Err("That address is not a multisig of the chosen program on this cluster. If you meant the vault address, enter the multisig account instead.".into());
        }
        Lookup::Unreadable | Lookup::Unreachable => None,
    };
    let mut wallet = squads_record(session, label, squad, read.as_ref(), fee_payer);
    // The app with no node says nothing of where the account is.
    if rpc.is_some() {
        wallet.kind.set_squad_network(here);
    }
    let id = wallet.id;
    session
        .add_contract_wallet(wallet)
        .map_err(|err| err.to_string())?;
    let _ = session.select_wallet(id);
    super::network::start_refresh(session);
    Ok(())
}

/// Read the configuration of the multisigs among `ids`, added from another
/// device's export without it, and choose the first local member to act. A
/// multisig the chain does not answer for keeps none.
pub async fn read_added_squads(session: Session, ids: Vec<WalletId>) {
    super::squads::refresh_added(session, &ids).await;
}

/// Create a multisig: store its wallet, and open the transaction that
/// creates it in Sign. `creator` is the hot wallet that pays. A smart
/// account's address comes from the next number of its program, which anyone
/// may take first, so its wallet waits without an address until its creation
/// landed (`squads::refresh_after_landing`).
pub async fn create_squad(
    session: Session,
    program: SquadsProgram,
    label: String,
    members: Vec<Pubkey>,
    threshold: u16,
    creator: (WalletId, Pubkey),
) -> Result<(), String> {
    let here = SquadNetwork::of(&session.cluster());
    let rpc = session.rpc().map_err(|err| err.to_string())?;
    let made = wallet_flows::squads::create_for(
        rpc.as_ref(),
        program,
        &members,
        threshold,
        creator.1,
        &session.typed_signers(),
    )
    .await
    .map_err(|err| err.to_string())?;
    // What it is made with, as the chain will hold it once it lands.
    let read = SquadConfig::from(&made.setup);
    let mut wallet = squads_record(session, label, made.squad, Some(&read), Some(creator.0));
    match program {
        SquadsProgram::V4 => session
            .add_contract_wallet(wallet)
            .map_err(|err| err.to_string())?,
        SquadsProgram::SmartAccount => {
            wallet.kind.set_squad_network(here);
            session
                .add_pending_squad(wallet, creator.1)
                .map_err(|err| err.to_string())?;
        }
    }
    session.open_in_sign(
        SignLoad::new(made.wire, TxSource::Wallets)
            .with_note("This creates the multisig. Sign and send it, then the wallet is ready."),
    );
    Ok(())
}

/// Create the nonce account of the programmatic signer `id`: remember its
/// address on the wallet, and open the transaction that creates it in Sign.
pub async fn create_nonce(session: Session, id: WalletId) -> Result<(), String> {
    let route = session.route_of(id).map_err(|err| err.to_string())?;
    if route.fee_payer.is_none() {
        return Err("Pick a hot wallet to pay fees first.".into());
    }
    let rpc = session.rpc().map_err(|err| err.to_string())?;
    let made = wallet_flows::programmatic::create_nonce(rpc.as_ref(), &route)
        .await
        .map_err(|err| err.to_string())?;
    session
        .update_wallet(id, |kind| kind.set_signer_nonce(Some(made.account)))
        .map_err(|err| err.to_string())?;
    session.open_in_sign(
        SignLoad::new(made.wire, TxSource::Wallets)
            .with_note("This creates the nonce account that orders the signer's actions."),
    );
    Ok(())
}

/// Create the durable nonce account of the offline wallet `id`, with its key
/// as the authority: remember its address on the wallet, make it the
/// default path when none is chosen yet, and open the transaction that
/// creates it in Sign. Deprecated once the programmatic signer or Vector is
/// on mainnet. The nonce is recorded for the network in use. When this key's
/// nonce account is on that network already, it is used and nothing is
/// created: the answer then says so.
pub async fn create_durable_nonce(
    session: Session,
    id: WalletId,
) -> Result<Option<String>, String> {
    let route = session.route_of(id).map_err(|err| err.to_string())?;
    if route.fee_payer.is_none() {
        return Err("Pick a hot wallet to pay fees first.".into());
    }
    let network = session.network_key();
    let rpc = session.rpc().map_err(|err| err.to_string())?;
    let made = wallet_flows::offline_nonce::create(rpc.as_ref(), &route)
        .await
        .map_err(|err| err.to_string())?;
    // Its address comes from the fee payer and the key, so it is the same on
    // every network. One already on this network is this key's: it is used,
    // and nothing is created.
    let already = matches!(
        wallet_flows::refresh::fetch_lifetime(rpc.as_ref(), Some(made.account)).await,
        Ok(wallet_core::Lifetime::Nonce(found))
            if matches!(route.steps.as_slice(), [wallet_core::RouteStep::OutsideKey { pubkey }] if *pubkey == found.authority)
    );
    session
        .update_wallet(id, |kind| {
            kind.set_durable_nonce_on(Some(made.account), Some(network.clone()))
        })
        .map_err(|err| err.to_string())?;
    if already {
        return Ok(Some(format!(
            "This key's nonce account is already on {}. It is used from now on.",
            wallet_core::Cluster::network_words(&network)
        )));
    }
    session.open_in_sign(
        SignLoad::new(made.wire, TxSource::Wallets).with_note(
            "This creates the durable nonce account of the offline key. Once it lands, what this key signs for itself stays valid until it is signed.",
        ),
    );
    Ok(None)
}

/// Whether `account` is, on the network in use, a durable nonce that `key`
/// controls. `None` when the node could not say.
pub async fn nonce_is_here(session: Session, account: Pubkey, key: Pubkey) -> Option<bool> {
    let rpc = session.rpc().ok()?;
    match wallet_flows::refresh::fetch_lifetime(rpc.as_ref(), Some(account)).await {
        Ok(wallet_core::Lifetime::Nonce(found)) => Some(found.authority == key),
        Ok(_) => Some(false),
        Err(wallet_core::RpcError::Message(_)) => Some(false),
        Err(_) => None,
    }
}

/// The scheme of the Vector wallet `id` and the key it was made from (for
/// XMSS, its first key): public, so read while the vault is locked too.
pub(crate) fn vector_key_of(
    session: &Session,
    id: WalletId,
) -> Result<wallet_core::vector::WalletKeys, String> {
    use wallet_core::WalletKind;

    let wallet = session
        .wallet_summaries()
        .into_iter()
        .find(|wallet| wallet.id == id)
        .ok_or_else(|| "That wallet is not in the vault.".to_string())?;
    wallet
        .contract
        .as_ref()
        .and_then(WalletKind::vector_keys)
        .ok_or_else(|| "That wallet is not a Vector wallet.".to_string())
}

/// Open the next transaction that creates the Vector wallet `id`'s account,
/// paid by its fee payer, as the chain has the account now: the first, or
/// the one after those that landed, for an account that takes several. The
/// address can already hold lamports; creating the account keeps them.
pub async fn initialize_vector(session: Session, id: WalletId) -> Result<(), String> {
    crate::actions::vector_create::start(session, id).await
}

/// Open the transaction that moves a Vector wallet's account to the key
/// `rotation` names, as the device that holds the key signed it, paid by
/// the wallet's fee payer.
pub async fn send_rotation(
    session: Session,
    rotation: wallet_core::protocol::KeyRotation,
) -> Result<(), String> {
    use wallet_core::WalletKind;

    let account = Pubkey::new_from_array(rotation.account);
    let wallet = session
        .wallet_summaries()
        .into_iter()
        // A rotation names the program's account, not the wallet's address.
        .find(|wallet| {
            wallet
                .contract
                .as_ref()
                .and_then(WalletKind::vector_account)
                == Some(account)
        })
        .ok_or_else(|| {
            format!("This rotation is for {account}, which is not a wallet on this device.")
        })?;
    let keys = wallet
        .contract
        .as_ref()
        .and_then(WalletKind::vector_keys)
        .ok_or_else(|| format!("{} is not a Vector wallet.", wallet.label))?;
    // Kept until the chain shows it landed, so the wallet's row can say when
    // it has not, and send it again.
    session.keep_received_rotation(rotation.clone());
    let route = session.route_of(wallet.id).map_err(|err| err.to_string())?;
    let Some((_, payer)) = route.fee_payer else {
        return Err(format!(
            "Pick a hot wallet to pay fees for {} first.",
            wallet.label
        ));
    };
    let rpc = session.rpc().map_err(|err| err.to_string())?;
    let made = wallet_flows::vector::rotate_for(
        rpc.as_ref(),
        payer,
        &keys,
        &rotation,
        &session.typed_signers(),
    )
    .await
    .map_err(|err| format!("This rotation cannot be sent: {err}"))?;
    session.open_in_sign(SignLoad::new(made.wire, TxSource::Wallets).with_note(made.note));
    Ok(())
}

/// How long Rotate key waits between its two reads of an account.
const STEADY_PAUSE: std::time::Duration = std::time::Duration::from_millis(1200);

/// What Rotate key came to on a device with a node.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RotateOnline {
    /// The rotation is open on Review and Sign.
    Sent,
    /// The read shows the account moved to its next key, by a signature
    /// made here: that key is installed, and nothing was signed.
    Landed(String),
    /// The read shows the account moved to its next key, and nothing shows
    /// the signature that moved it was made here: that key is installed as
    /// a restored copy's, and nothing was signed.
    TakenRestored(String),
    /// A restored wallet has an attempt out, and the account is at another
    /// state now, or not at the state the person confirmed. Nothing was
    /// signed: the person sends the earlier one again, or confirms another
    /// attempt at the state shown.
    Another(wallet_core::vector::AnotherAttempt),
}

/// Rotate key on a device with a node: read the account of the XMSS wallet
/// `id` from it, twice a moment apart, refusing unless both reads agree;
/// when the account moved and its key has not signed since, read from its
/// history which signature moved it; take that read as a state scanned
/// from an online device is taken when this device knows no better (a
/// wallet restored from its recovery phrase, one that has not signed here,
/// or one the read shows moved on); sign the move to the next key, and
/// open it on Review and Sign, paid by the wallet's fee payer. The key the
/// read names is looked for among the phrase's keys away from the window.
/// Nothing is signed, and no leaf is reserved, unless the reads succeeded.
///
/// A restored wallet with an attempt out signs another only at the state
/// the person confirmed: `confirmed` is the [`RotateOnline::Another`] they
/// were shown, and a read that differs from it is shown to them again.
pub async fn rotate_online(
    session: Session,
    id: WalletId,
    confirmed: Option<wallet_core::vector::AnotherAttempt>,
) -> Result<RotateOnline, String> {
    let keys = vector_key_of(&session, id)?;
    let rpc = session
        .rpc()
        .map_err(|err| format!("The node could not be reached, so nothing was signed: {err}"))?;
    // A rotation signed here whose move landed and whose next key's
    // Initialize has not: sending it again finishes it, and signs nothing.
    if let Some(kept) = session.kept_rotation(&keys.account) {
        if wallet_flows::vector::rotating_to(rpc.as_ref(), &keys, &kept.next_key)
            .await
            .unwrap_or(false)
        {
            return send_rotation(session, kept)
                .await
                .map(|()| RotateOnline::Sent);
        }
    }
    let read = read_steady(rpc.as_ref(), &keys, "nothing was signed").await?;
    let proof = read_proof(
        &session,
        rpc.as_ref(),
        &read,
        &keys.key,
        "Nothing was signed",
    )
    .await?;
    let found = session.find_vector_key(&read).await;
    match session.sign_rotation_from_read(id, read, found, proof, confirmed.as_ref())? {
        wallet_core::vector::RotationFromRead::Landed { label } => Ok(RotateOnline::Landed(
            format!("{label} now signs with its next key."),
        )),
        wallet_core::vector::RotationFromRead::Yours { label } => Ok(RotateOnline::Landed(
            format!("{label}'s key is now this device's alone."),
        )),
        wallet_core::vector::RotationFromRead::TakenRestored { label, why } => Ok(
            RotateOnline::TakenRestored(taken_restored_text(&label, why, ProofFrom::Node)),
        ),
        wallet_core::vector::RotationFromRead::Signed(rotation) => send_rotation(session, rotation)
            .await
            .map(|()| RotateOnline::Sent),
        wallet_core::vector::RotationFromRead::Another(attempt) => {
            Ok(RotateOnline::Another(attempt))
        }
    }
}

/// The account at `key` read twice from `rpc`, [`STEADY_PAUSE`] apart, or
/// why not, ending with what was not done (`nothing`).
async fn read_steady(
    rpc: &dyn wallet_core::SolanaRpc,
    keys: &wallet_core::vector::WalletKeys,
    nothing: &str,
) -> Result<wallet_core::protocol::AccountState, String> {
    wallet_flows::vector::read_account_state_steady(rpc, keys, crate::rt::sleep(STEADY_PAUSE))
        .await
        .map_err(|err| match err {
            wallet_flows::FlowError::Rpc(err) => {
                format!("The account could not be read from the node, so {nothing}: {err}")
            }
            other => format!("{}{}. {other}", nothing[..1].to_uppercase(), &nothing[1..]),
        })
}

/// What the node shows of the move that left the account at `read`, when
/// it moved from `created_with` and its key has not signed since: the
/// device that holds the key comes in fresh on it only with this. An
/// answer the node could not give is an error ending in `nothing`, rather
/// than a key taken as restored for want of it.
pub(crate) async fn read_proof(
    session: &Session,
    rpc: &dyn wallet_core::SolanaRpc,
    read: &wallet_core::protocol::AccountState,
    created_with: &[u8],
    nothing: &str,
) -> Result<Option<wallet_core::protocol::MoveProof>, String> {
    if !wallet_flows::vector::wants_move_proof(read, created_with) {
        return Ok(None);
    }
    let sent_here = moves_sent_here(session, read);
    wallet_flows::vector::read_move_proof(rpc, read, &sent_here)
        .await
        .map_err(|err| {
            format!(
                "The node did not list the account's transactions, which show which signature moved it to its key: {err}. {nothing}."
            )
        })
}

/// The transactions sent from this device, on the cluster it reads, that
/// move the account `state` names to the key it holds, newest first: the
/// move this device sent, for itself or as the online companion of the
/// device that holds the key. The node is asked for each by its signature
/// before the account's history is searched, so transactions others send
/// naming the account after it do not hide it ([`read_proof`]).
pub(crate) fn moves_sent_here(
    session: &Session,
    state: &wallet_core::protocol::AccountState,
) -> Vec<wallet_core::TxId> {
    use dioxus::prelude::ReadableExt;
    let account = Pubkey::new_from_array(state.account);
    let cluster = session.cluster();
    let history = session.history.peek();
    history
        .on(&cluster)
        // Sent from here: the screen that sent it named it.
        .filter(|entry| entry.label.is_some())
        .filter(|entry| !matches!(entry.outcome, app_core::Outcome::Failed { .. }))
        .filter(|entry| {
            history.wire(entry).is_some_and(|wire| {
                wallet_core::vector::move_signature_sha256(&wire, &account, &state.key).is_some()
            })
        })
        .map(|entry| entry.signature)
        .take(MOVES_SENT_READ)
        .collect()
}

/// How many of the moves sent from here [`moves_sent_here`] gives, newest
/// first. A move to a key is made once; more are copies of it sent again.
const MOVES_SENT_READ: usize = 8;

/// Where the proof of a move would have come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ProofFrom {
    /// This device read the node.
    Node,
    /// Scanned from the online device.
    Scanned,
}

/// What is said when a wallet took the key its account moved to as
/// restored, and why.
pub fn taken_restored_text(
    label: &str,
    why: wallet_core::vector::MoveUnproven,
    from: ProofFrom,
) -> String {
    use wallet_core::vector::MoveUnproven;
    let rotate = "Until it moves on, it signs only that move, with a leaf kept for recovery: press Rotate key.";
    let (because, then) = match (why, from) {
        (MoveUnproven::AnotherCopy, _) => (
            "the signature that moved it was not made here: another copy of its recovery phrase moved it, and may sign with the new key too.".to_string(),
            rotate.to_string(),
        ),
        (MoveUnproven::SignedSince, _) => (
            "the new key has signed since it moved, and not here: whoever signed holds it too.".to_string(),
            rotate.to_string(),
        ),
        (MoveUnproven::NotShown, ProofFrom::Node) => (
            format!(
                "the node did not show which signature moved it, among the transactions sent from this device and the account's last {} that succeeded, so this device cannot tell its own move from another copy's.",
                wallet_flows::vector::MOVE_SEARCH
            ),
            rotate.to_string(),
        ),
        // An online device on an earlier build shows no proof of any move:
        // rotating again would come in restored again, and so on.
        (MoveUnproven::NotShown, ProofFrom::Scanned) => (
            "the state scanned did not say which signature moved it.".to_string(),
            "If Airlock on the online device is older than this one, rotating again does not help: its next state would say no more. Update it, then scan its account state again: if this device's own move landed, the key is this device's alone, with no rotation. If it runs this version and said it could not find the move, press Rotate key: one more move, with a leaf kept for recovery, settles it.".to_string(),
        ),
    };
    format!(
        "The account of {label} moved to a new key, and this device now holds it as a restored copy: {because} {then}"
    )
}

/// Open again the rotation of the Vector wallet `id`'s account that was
/// signed here and kept, with no new signature. The account is read twice
/// first, and the rotation goes to Review and Sign only when it is still at
/// a nonce the rotation was signed at ([`kept_rotation_can_land`]).
pub async fn resend_kept_rotation(session: Session, id: WalletId) -> Result<(), String> {
    let keys = vector_key_of(&session, id)?;
    let account = keys.account;
    let rotation = session
        .kept_rotation(&account)
        .ok_or_else(|| "No rotation signed here is kept for this wallet.".to_string())?;
    let rpc = session
        .rpc()
        .map_err(|err| format!("The node could not be reached, so nothing was sent: {err}"))?;
    // Its move landed and the next key's Initialize has not: sending it
    // again sends that.
    if wallet_flows::vector::rotating_to(rpc.as_ref(), &keys, &rotation.next_key)
        .await
        .unwrap_or(false)
    {
        return send_rotation(session, rotation).await;
    }
    let read = read_steady(rpc.as_ref(), &keys, "nothing was sent").await?;
    kept_rotation_can_land(&rotation, &read)?;
    send_rotation(session, rotation).await
}

/// Whether the rotation `kept` can still land on the account as `read`:
/// only at a nonce it was signed at, and only while the account does not
/// hold the key it moves to. Otherwise, what to do instead.
pub fn kept_rotation_can_land(
    kept: &wallet_core::protocol::KeyRotation,
    read: &wallet_core::protocol::AccountState,
) -> Result<(), String> {
    use wallet_core::vector::SchemeId;
    if read.key == kept.next_key {
        return Err(
            "The account already holds the key the earlier rotation moves it to: a move to it landed. Nothing was sent. Press Rotate key: this device reads the account, and takes the new key without signing."
                .into(),
        );
    }
    if kept.signed.iter().any(|signed| signed.nonce == read.nonce) {
        return Ok(());
    }
    let signed: Vec<String> = kept
        .signed
        .iter()
        .map(|signed| format!("{}…", SchemeId::show_nonce(&signed.nonce)))
        .collect();
    Err(format!(
        "The earlier rotation was signed at nonce {}, and the node says the account is at nonce {}… now, twice a moment apart, so it cannot land there. Nothing was sent. If the account really acted since, only another attempt moves it on: press Rotate key and confirm it, which spends another leaf kept for recovery. If you think the node is wrong or behind, check it, or try again later.",
        signed.join(" or "),
        SchemeId::show_nonce(&read.nonce)
    ))
}

/// The account of the Vector wallet `id` moved to the next key made here,
/// as `state`, read from the node, says: read which signature moved it,
/// and take the key, as this device's alone when that signature was made
/// here and as a restored copy's otherwise. Answers what to tell the
/// person.
pub async fn take_landed_move(
    session: Session,
    id: WalletId,
    state: wallet_core::protocol::AccountState,
) -> Result<String, String> {
    let taken = take_move(
        session,
        id,
        state,
        "This device keeps signing nothing with the old key, and reads it again on its next visit",
    )
    .await?;
    Ok(taken.map_or_else(
        || "The account moved to its next key, and this device now signs with it.".into(),
        |restored| restored.said,
    ))
}

/// A key a move was taken to as a restored copy's, and what is said of it
/// ([`taken_restored_text`]).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct TakenRestored {
    pub label: String,
    pub said: String,
}

/// [`take_landed_move`], answering what is said only when the key came in
/// restored. An answer the node could not give ends in `nothing`.
async fn take_move(
    session: Session,
    id: WalletId,
    state: wallet_core::protocol::AccountState,
    nothing: &str,
) -> Result<Option<TakenRestored>, String> {
    let created_with = vector_key_of(&session, id)?.key;
    let rpc = session.rpc().map_err(|err| err.to_string())?;
    let proof = read_proof(&session, rpc.as_ref(), &state, &created_with, nothing).await?;
    let adopted = session.adopt_account_state_found(state, None, proof)?;
    Ok(adopted.why.map(|why| TakenRestored {
        said: taken_restored_text(&adopted.label, why, ProofFrom::Node),
        label: adopted.label,
    }))
}

/// Before a press of Sign, on Review and Sign or in a site's request,
/// chooses which keys sign: each wallet whose account, as `known` was just
/// read from the chain, moved to the next key a rotation signed here made
/// takes that move as its line on Wallets does ([`take_landed_move`]), so
/// the person is not sent there first. A move whose signature the node does
/// not show is left alone: signing then refuses, saying so
/// (`LeafError::MoveUnseen`). Answers each key taken as a restored copy's,
/// with why: signing then refuses it, and that is the reason to give.
pub async fn take_moves_before_signing(
    session: Session,
    known: &[wallet_core::relay::VectorContext],
) -> Vec<TakenRestored> {
    let mut restored = Vec::new();
    for id in session.vector_moves_landed_unseen(known) {
        let Ok(keys) = vector_key_of(&session, id) else {
            continue;
        };
        let Ok(rpc) = session.rpc() else {
            break;
        };
        let Ok(state) = wallet_flows::vector::read_account_state(rpc.as_ref(), &keys).await else {
            continue;
        };
        if session.vector_prepared_next_key(id).as_deref() != Some(state.key.as_slice()) {
            continue;
        }
        // A node that cannot list the account's transactions takes nothing,
        // and signing refuses as it would have.
        if let Ok(Some(taken)) = take_move(session, id, state, "Nothing was signed").await {
            restored.push(taken);
        }
    }
    restored
}

/// The objects to show the device that holds the key of the account read
/// as `state`, made with `created_with`: the state, and beside it, when the
/// account moved and its key has not signed since, which signature moved
/// it, read from the node. Answers too whether that was looked for and not
/// found.
pub async fn account_state_objects(
    session: Session,
    state: wallet_core::protocol::AccountState,
    created_with: Vec<u8>,
) -> Result<(Vec<wallet_core::protocol::QrObject>, bool), String> {
    use wallet_core::protocol::QrObject;
    let rpc = session.rpc().map_err(|err| err.to_string())?;
    let wanted = wallet_flows::vector::wants_move_proof(&state, &created_with);
    let proof = read_proof(&session, rpc.as_ref(), &state, &created_with, "Try again").await?;
    let missing = wanted && proof.is_none();
    let mut objects = vec![QrObject::AccountState(state)];
    objects.extend(proof.map(QrObject::MoveProof));
    Ok((objects, missing))
}

/// What is known before number `sub`'s XMSS wallet of an account is added:
/// how it comes in, and the account's state when the chain has it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmssCheck {
    pub arrival: wallet_core::vector::XmssArrival,
    /// What the chain has of the account, taken once the wallet is added
    /// ([`open_xmss`]). `None` when it is not there or was not read.
    pub state: Option<wallet_core::protocol::AccountState>,
}

/// How number `sub`'s XMSS wallet of the account `seed` comes in. The
/// chain is read when there is a node: a key it shows in use, or an account
/// there that this device did not set up, comes in restored with no
/// question (`wallet_core::vector::xmss_arrival`). Otherwise the person is
/// asked, whoever made the words. With no node, or a node that does not
/// answer, the chain is not checked. Nothing changes.
pub async fn check_xmss(session: Session, seed: SeedId, sub: u32) -> Result<XmssCheck, String> {
    use dioxus::prelude::ReadableExt;
    use wallet_core::vector::XmssChain;
    let first_key = session
        .xmss_first_key(seed, sub)
        .await
        .map_err(crate::actions::sentence)?;
    let (chain, state) = match session.rpc() {
        Ok(rpc) => wallet_flows::vector::read_xmss_chain(rpc.as_ref(), &first_key)
            .await
            .unwrap_or((XmssChain::Unread, None)),
        Err(_) => (XmssChain::Unread, None),
    };
    let history = session.history.peek().clone();
    let set_up_here = wallet_core::vector::xmss_account(&first_key)
        .is_ok_and(|account| set_up_from_here(&history, &session.cluster(), &account));
    let arrival = session
        .xmss_arrival(seed, &first_key, &chain, set_up_here)
        .map_err(crate::actions::sentence)?;
    Ok(XmssCheck { arrival, state })
}

/// Whether a transaction sent from this device that set up the Vector
/// account `account` on `cluster` landed and succeeded: one with an
/// `Initialize` of the program naming it.
pub fn set_up_from_here(
    history: &app_core::History,
    cluster: &wallet_core::Cluster,
    account: &Pubkey,
) -> bool {
    use wallet_core::vector::{INITIALIZE_DISCRIMINATOR, PROGRAM_ID};

    let sets_up = |wire: &[u8]| {
        let Ok(tx) = wallet_core::decode_transaction(wire, &wallet_core::LookupTables::default())
        else {
            return false;
        };
        tx.native_instructions().iter().any(|instruction| {
            instruction.program_id == PROGRAM_ID
                && instruction.data.first() == Some(&INITIALIZE_DISCRIMINATOR)
                && instruction.accounts.get(1).map(|meta| meta.pubkey) == Some(*account)
        })
    };
    history
        .on(cluster)
        .filter(|entry| entry.label.is_some())
        .filter(|entry| entry.outcome == app_core::Outcome::Succeeded)
        .any(|entry| history.wire(entry).is_some_and(|wire| sets_up(&wire)))
}

/// What came of adding an account's XMSS wallet once the person answered.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct XmssOpened {
    /// The wallets added, the Key first.
    pub added: Vec<WalletId>,
    /// Whether it came in restored.
    pub restored: bool,
    /// What to tell the person: the chain changed while they answered, or
    /// the account's state could not be taken.
    pub note: Option<String>,
}

/// Add number `sub`'s XMSS wallet, labelled `label`, as `check` (from
/// [`check_xmss`]) and the person's `answer` say, then take what the chain
/// has of its account: the wallet finds the key the account holds among its
/// keys, however many times another copy rotated it (looked for away from
/// the window), and signs from where the account is. Taking it signs
/// nothing and spends no leaf. `answer` is `Some(restored)` when the person
/// was asked, and must be when `check` asks.
///
/// When the person answered, the chain is read again first, since it may
/// have changed while they read the question: when it now shows the key in
/// use, or an account set up elsewhere, the wallet comes in restored
/// whatever they answered, and the note says so. Answered "no other copy"
/// on a device with a node that does not answer now, nothing is added. When
/// the state cannot be taken the wallet is added all the same, and the
/// note says so: Rotate key reads the account again.
pub async fn open_xmss(
    session: Session,
    seed: SeedId,
    sub: u32,
    label: &str,
    check: XmssCheck,
    answer: Option<bool>,
) -> Result<XmssOpened, String> {
    // The chain is read again as the person answers: it may have moved
    // while they read the question.
    let again = match answer {
        Some(_) => Some(check_xmss(session, seed, sub).await?),
        None => None,
    };
    let (restored, mut note) = wallet_flows::vector::xmss_answered(
        check.arrival,
        answer,
        again.as_ref().map(|again| again.arrival),
        session.rpc().is_ok(),
    )?;
    let check = again.unwrap_or(check);
    let kind = wallet_core::SeedKind::Vector {
        scheme: wallet_core::vector::SchemeId::Xmss,
    };
    let added = session
        .open_kind_as(seed, sub, kind, label, Some(restored))
        .await
        .map_err(crate::actions::sentence)?;
    if let Some(state) = check.state {
        let found = session.find_vector_key(&state).await;
        if let Err(err) = session.adopt_account_state_found(state, found, None) {
            let taken =
                format!("It is added, but where its account is on chain could not be taken: {err}");
            note = Some(match note {
                Some(first) => format!("{first} {taken}"),
                None => taken,
            });
        }
    }
    Ok(XmssOpened {
        added,
        restored,
        note,
    })
}

/// Where a Vector wallet stands for closing its account, as the chain and
/// this device's history say.
#[derive(Clone, Debug, PartialEq)]
pub enum VectorClose {
    /// The account is there, or something is at its address: what it is,
    /// and what the wallet's address still holds.
    Ready(wallet_flows::vector::CloseReady),
    /// The account is gone, and a close sent from this device landed.
    Closed(wallet_core::TxId),
    /// The account is not on this cluster, and no close sent from here
    /// landed: it was never created here, or another device closed it.
    Absent,
}

/// A close this device sent of the Vector account `account` on `cluster`
/// that landed and succeeded: a transaction from here whose `Passthrough`
/// signs as the account itself around the program's `Close`. Only the
/// app's own close builds such a `Passthrough`; a site's is wrapped to sign
/// as the wallet's address, which cannot close anything.
pub fn closed_from_here(
    history: &app_core::History,
    cluster: &wallet_core::Cluster,
    account: &Pubkey,
) -> Option<wallet_core::TxId> {
    use wallet_core::vector::{parse_passthrough, CLOSE_DISCRIMINATOR, PROGRAM_ID};

    let closes = |wire: &[u8]| {
        let Ok(tx) = wallet_core::decode_transaction(wire, &wallet_core::LookupTables::default())
        else {
            return false;
        };
        tx.native_instructions()
            .iter()
            .filter(|instruction| instruction.program_id == PROGRAM_ID)
            .filter_map(|instruction| parse_passthrough(instruction).ok())
            .any(|passthrough| {
                passthrough
                    .signers
                    .iter()
                    .any(|signer| !signer.system && signer.account == *account)
                    && passthrough.instructions.iter().any(|inner| {
                        inner.program_id == PROGRAM_ID && inner.data == [CLOSE_DISCRIMINATOR]
                    })
            })
    };
    history
        .on(cluster)
        // Sent from here: the screen that sent it named it.
        .filter(|entry| entry.label.is_some())
        .filter(|entry| entry.outcome == app_core::Outcome::Succeeded)
        .find(|entry| history.wire(entry).is_some_and(|wire| closes(&wire)))
        .map(|entry| entry.signature)
}

/// Where the Vector wallet `id` stands for a close: what
/// [`wallet_flows::vector::close_ready`] reads, or, when the account is not
/// on the cluster, whether a close sent from here landed. A read: it changes
/// nothing. [`note_closed`] notes the kind of a wallet of an account once
/// the answer is shown.
pub async fn vector_close_state(session: Session, id: WalletId) -> Result<VectorClose, String> {
    use dioxus::prelude::ReadableExt;
    use wallet_flows::vector::CloseAccount;

    let route = session.route_of(id).map_err(|err| err.to_string())?;
    let keys = vector_key_of(&session, id)?;
    let rpc = session.rpc().map_err(|err| err.to_string())?;
    let ready = wallet_flows::vector::close_ready(rpc.as_ref(), &route, &keys)
        .await
        .map_err(|err| err.to_string())?;
    if ready.state != CloseAccount::Missing {
        return Ok(VectorClose::Ready(ready));
    }
    // Missing alone says nothing: an account never created is missing too.
    let cluster = session.cluster();
    let history = session.history.peek().clone();
    Ok(match closed_from_here(&history, &cluster, &ready.account) {
        Some(signature) => VectorClose::Closed(signature),
        None => VectorClose::Absent,
    })
}

/// Note the kind of the Vector wallet `id`, which [`vector_close_state`]
/// found closed from here, as closed at its number, so it is not offered
/// there again. Only once, for a wallet of an account, and while the vault
/// is open: locked, it is noted the next time the close is shown with the
/// vault open. Noting it gives every screen that reads the wallets a new
/// list, so it comes after the answer is on screen, never inside the read.
pub fn note_closed(session: Session, id: WalletId) {
    if session.is_unlocked() {
        let _ = session.mark_closed(id);
    }
}

/// The address a close of the Vector wallet `id` sends its rent to unless
/// another is chosen: its fee payer's.
pub fn close_receiver(session: Session, id: WalletId) -> Option<Pubkey> {
    let (_, payer) = session.route_of(id).ok()?.fee_payer?;
    Some(payer)
}

/// Open the transaction that closes the Vector wallet `id`'s account and
/// sends its rent to `receiver`, paid by its fee payer. The flow refuses it
/// unless the account can be closed and the wallet's address holds
/// nothing. The vault has to be open: the leaf marks of an XMSS key and its
/// next key are read from it.
pub async fn close_vector(session: Session, id: WalletId, receiver: Pubkey) -> Result<(), String> {
    let route = session.route_of(id).map_err(|err| err.to_string())?;
    if route.fee_payer.is_none() {
        return Err("Pick a hot wallet to pay fees first.".into());
    }
    let keys = session.command(|core| {
        core.with_vault_and_marks(|vault, marks| {
            let data = wallet_core::Vault::data(vault).map_err(|err| err.to_string())?;
            wallet_flows::vector::CloseKeys::of(&data.wallets, marks, id)
                .map_err(|err| err.to_string())
        })
    })?;
    let rpc = session.rpc().map_err(|err| err.to_string())?;
    let made = wallet_flows::vector::close(rpc.as_ref(), &route, &keys, receiver)
        .await
        .map_err(|err| err.to_string())?;
    session.open_in_sign(SignLoad::new(made.wire, TxSource::Wallets).with_note(made.note));
    Ok(())
}

/// Open the transaction that moves the Vector wallet `id`'s account to the
/// key of `target` with the program's `Migrate`, paid by its fee payer and
/// signed by the key it holds now. The flow refuses it unless the account is
/// complete and holds the wallet's key, and `target` has to be one of the
/// keys it can move to (`Session::migration_targets`). The vault has to be
/// open: an XMSS key's leaf marks and next key are read from it. The record
/// takes the new key once the Wallets list reads the move on chain.
pub async fn migrate_vector(
    session: Session,
    id: WalletId,
    target: wallet_core::vector::MigrationTarget,
) -> Result<(), String> {
    let route = session.route_of(id).map_err(|err| err.to_string())?;
    if route.fee_payer.is_none() {
        return Err("Pick a hot wallet to pay fees first.".into());
    }
    let (keys, (scheme, key)) = session.command(|core| {
        core.with_vault_and_marks(|vault, marks| {
            let data = wallet_core::Vault::data(vault).map_err(|err| err.to_string())?;
            let keys = wallet_flows::vector::CloseKeys::of(&data.wallets, marks, id)
                .map_err(|err| err.to_string())?;
            let new = data
                .migration_key(id, target)
                .map_err(|err| err.to_string())?;
            Ok::<_, String>((keys, new))
        })
    })?;
    let rpc = session.rpc().map_err(|err| err.to_string())?;
    let made = wallet_flows::vector::migrate(rpc.as_ref(), &route, &keys, scheme, &key)
        .await
        .map_err(|err| err.to_string())?;
    session.open_in_sign(SignLoad::new(made.wire, TxSource::Wallets).with_note(made.note));
    Ok(())
}

/// Open a transfer of `amount` of `asset`, in its smallest units, from
/// wallet `id` to `to` in Sign, on a fresh blockhash. A token recipient
/// without an account for it gets one created first.
pub async fn send(
    session: Session,
    id: WalletId,
    to: Pubkey,
    asset: SendAsset,
    amount: u64,
) -> Result<(), String> {
    let route = session.route_of(id).map_err(|err| err.to_string())?;
    let rpc = session.rpc().map_err(|err| err.to_string())?;
    let (prepared, height) = match asset {
        SendAsset::Sol => wallet_flows::transfer::prepare(rpc.as_ref(), &route, to, amount).await,
        SendAsset::Token(mint) => {
            wallet_flows::token_transfer::prepare(rpc.as_ref(), &route, mint, to, amount).await
        }
    }
    .map_err(|err| err.to_string())?;
    session.open_in_sign(
        SignLoad::new(prepared.wire, TxSource::Wallets)
            .with_note(prepared.note)
            .expiring_at(height),
    );
    Ok(())
}

/// Where `mint` sent to `to` would land, read from the chain.
pub async fn send_destination(
    session: Session,
    mint: Pubkey,
    to: Pubkey,
) -> Result<wallet_flows::token_transfer::Resolved, String> {
    let rpc = session.rpc().map_err(|err| err.to_string())?;
    wallet_flows::token_transfer::resolve(rpc.as_ref(), mint, to)
        .await
        .map_err(|err| err.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wallet_core::WalletKind;

    fn pk(n: u8) -> Pubkey {
        Pubkey::new_from_array([n; 32])
    }

    fn wallet(n: u8, class: WalletClass, contract: Option<WalletKind>) -> WalletSummary {
        WalletSummary {
            id: WalletId::new(),
            label: format!("Wallet {n}"),
            tags: Vec::new(),
            class,
            summary: String::new(),
            address: Some(pk(n)),
            wrong_key: false,
            contract,
            typed_signer: None,
            fee_payer: None,
            source: None,
            seed_kind: None,
            derivation_path: None,
            durable_nonce: None,
            nonce_network: None,
            default_path: None,
            on_device: None,
            device: None,
            offered: true,
            refill_fees: false,
        }
    }

    fn signer(n: u8, nonce: Option<Pubkey>) -> WalletSummary {
        let mut record = WalletRecord::programmatic("Signer", pk(n), None);
        record.kind.set_signer_nonce(nonce);
        let mut summary = wallet(n, WalletClass::SmartContract, Some(record.kind));
        summary.address = Some(pk(n));
        summary
    }

    fn ids(wallets: &[WalletSummary]) -> Vec<WalletId> {
        wallets.iter().map(|wallet| wallet.id).collect()
    }

    #[test]
    fn the_wallets_that_can_approve_together_are_members_other_than_the_acting_one() {
        let acting = wallet(1, WalletClass::Hot, None);
        let hot = wallet(2, WalletClass::Hot, None);
        let cold = wallet(3, WalletClass::Offline, None);
        let programmatic = signer(4, None);
        let ledger = wallet(5, WalletClass::Hardware, None);
        let squad = Squad {
            program: SquadsProgram::V4,
            address: pk(40),
        };
        let multisig = wallet(
            6,
            WalletClass::SmartContract,
            Some(WalletRecord::squads("Team", squad, Vec::new(), 2).kind),
        );
        let outsider = wallet(7, WalletClass::Hot, None);
        let all = vec![
            acting.clone(),
            hot.clone(),
            cold.clone(),
            programmatic.clone(),
            ledger,
            multisig,
            outsider.clone(),
        ];

        // Members were not read from the chain: every kind that can be one.
        let unread = together_candidates(&all, Some(acting.id), &[]);
        assert_eq!(
            ids(&unread),
            vec![hot.id, cold.id, programmatic.id, outsider.id]
        );
        // Once they were, only wallets among them.
        let members = [pk(1), pk(2), pk(3), pk(4)];
        let read = together_candidates(&all, Some(acting.id), &members);
        assert_eq!(ids(&read), vec![hot.id, cold.id, programmatic.id]);
        // Whoever acts is not offered to approve with itself.
        let other = together_candidates(&all, Some(hot.id), &members);
        assert_eq!(ids(&other), vec![acting.id, cold.id, programmatic.id]);
    }

    #[test]
    fn each_note_about_approving_together_appears_under_its_own_condition() {
        let acting = wallet(1, WalletClass::Hot, None);
        let hot = wallet(2, WalletClass::Hot, None);
        let cold = wallet(3, WalletClass::Offline, None);
        let bare = signer(4, None);
        let ordered = signer(5, Some(pk(50)));
        let all = vec![
            acting.clone(),
            hot.clone(),
            cold.clone(),
            bare.clone(),
            ordered.clone(),
        ];
        let choice = |acting: &WalletSummary, with: &[&WalletSummary], nonce| {
            let with: Vec<WalletId> = with.iter().map(|wallet| wallet.id).collect();
            together_choice(&all, Some(acting.id), &with, nonce)
        };

        // Nobody ticked: nothing to say, whatever the acting member is.
        assert_eq!(choice(&acting, &[], None), TogetherChoice::default());
        assert_eq!(choice(&cold, &[], None), TogetherChoice::default());
        assert_eq!(
            together_choice(&all, None, &[hot.id], None),
            TogetherChoice::default()
        );

        // Hot keys need nothing.
        assert_eq!(
            choice(&acting, &[&hot], None),
            TogetherChoice {
                members: 2,
                wants_nonce: false,
                notes: Vec::new(),
            }
        );

        // No programmatic signer among them has a nonce account.
        assert_eq!(
            choice(&acting, &[&bare], None).notes,
            vec![TogetherNote::NoSignerNonce]
        );
        assert_eq!(choice(&bare, &[&ordered], None).notes, Vec::new());
        assert_eq!(choice(&acting, &[&ordered], None).notes, Vec::new());

        // An offline wallet, ticked or acting, asks for a durable nonce.
        for with_cold in [
            choice(&acting, &[&cold], None),
            choice(&cold, &[&hot], None),
        ] {
            assert!(with_cold.wants_nonce);
            assert_eq!(with_cold.notes, vec![TogetherNote::OfflineWithoutNonce]);
        }
        let named = choice(&acting, &[&cold], Some(pk(60)));
        assert!(named.wants_nonce);
        assert_eq!(named.notes, Vec::new());

        // An offline wallet beside a programmatic signer.
        let mixed = choice(&acting, &[&cold, &ordered], Some(pk(60)));
        assert_eq!(mixed.members, 3);
        assert_eq!(mixed.notes, vec![TogetherNote::OfflineBesideProgrammatic]);
        assert_eq!(
            choice(&acting, &[&cold, &bare], None).notes,
            vec![
                TogetherNote::NoSignerNonce,
                TogetherNote::OfflineWithoutNonce,
                TogetherNote::OfflineBesideProgrammatic,
            ]
        );
    }

    /// The transaction that sets up the Ed25519 account of `key`, paid by
    /// `payer`, and that account.
    fn set_up(key: &Pubkey, payer: &Pubkey) -> (Vec<u8>, Pubkey) {
        use wallet_core::vector::{address, initialize, SchemeId, PROGRAM_ID};
        let key = key.to_bytes();
        let instructions = initialize(payer, SchemeId::Ed25519, &key)
            .unwrap()
            .remove(0);
        let wire = wallet_core::compile_v1_budget(
            *payer,
            instructions,
            None,
            Some(solana_hash::Hash::new_from_array([5; 32])),
            wallet_core::ComputeBudgetSpec::default(),
        )
        .unwrap()
        .wire;
        (wire, address(&PROGRAM_ID, SchemeId::Ed25519, &key).unwrap())
    }

    #[test]
    fn only_a_set_up_sent_from_here_that_landed_and_succeeded_counts() {
        use app_core::{History, TxStatus};
        use wallet_core::{Cluster, KeypairSigner, LandedTx, WalletSigner};

        let devnet = Cluster::Devnet;
        let key = KeypairSigner::new_random().pubkey();
        let (wire, account) = set_up(&key, &pk(1));
        let (other_wire, other) = set_up(&KeypairSigner::new_random().pubkey(), &pk(1));
        let sent = |history: &mut History, n: u8, wire: &[u8], cluster: &Cluster| {
            let signature =
                wallet_core::TxId::Signature(solana_signature::Signature::from([n; 64]));
            history.record_sent(signature, cluster, wire, Vec::new(), "Sign", 1);
            signature
        };

        // Sent, and not landed yet.
        let mut history = History::default();
        let pending = sent(&mut history, 1, &wire, &devnet);
        assert!(!set_up_from_here(&history, &devnet, &account));
        // Replaced: it never landed, and goes.
        history.set_status(&pending, &TxStatus::Expired);
        assert!(history.entries().is_empty());
        assert!(!set_up_from_here(&history, &devnet, &account));
        // Landed and failed: nothing it did stayed.
        let failed = sent(&mut history, 2, &wire, &devnet);
        history.set_status(
            &failed,
            &TxStatus::Failed {
                error: "custom program error: 0x1".into(),
            },
        );
        assert!(!set_up_from_here(&history, &devnet, &account));
        // Another account's set-up, and this one's on another cluster.
        let elsewhere = sent(&mut history, 3, &other_wire, &devnet);
        history.set_status(&elsewhere, &TxStatus::Confirmed { slot: 9 });
        let testnet = sent(&mut history, 4, &wire, &Cluster::Testnet);
        history.set_status(&testnet, &TxStatus::Confirmed { slot: 9 });
        assert!(!set_up_from_here(&history, &devnet, &account));
        assert!(set_up_from_here(&history, &devnet, &other));
        assert!(set_up_from_here(&history, &Cluster::Testnet, &account));

        // Listed by the node, read from its own bytes, but not sent from
        // here: someone else set it up.
        let listed = wallet_core::TxId::Signature(solana_signature::Signature::from([5; 64]));
        history.merge_listed(
            &devnet,
            account,
            &[wallet_core::AddressSignature {
                signature: listed,
                slot: 10,
                block_time: None,
                err: None,
            }],
            2,
        );
        history.set_landed(
            &listed,
            &devnet,
            Some(LandedTx {
                slot: 10,
                block_time: None,
                wire: wire.clone(),
                err: None,
                fee: 5_000,
                loaded_writable: Vec::new(),
                loaded_readonly: Vec::new(),
                pre_balances: Vec::new(),
                post_balances: Vec::new(),
                token_balances: Vec::new(),
                logs: Vec::new(),
            }),
        );
        assert!(!set_up_from_here(&history, &devnet, &account));

        // Sent from here and landed: read from what was sent, then from the
        // node's bytes once it has them.
        let landed = sent(&mut history, 6, &wire, &devnet);
        history.set_status(&landed, &TxStatus::Confirmed { slot: 11 });
        assert!(set_up_from_here(&history, &devnet, &account));
        history.set_landed(
            &landed,
            &devnet,
            Some(LandedTx {
                slot: 11,
                block_time: None,
                wire: wire.clone(),
                err: None,
                fee: 5_000,
                loaded_writable: Vec::new(),
                loaded_readonly: Vec::new(),
                pre_balances: Vec::new(),
                post_balances: Vec::new(),
                token_balances: Vec::new(),
                logs: Vec::new(),
            }),
        );
        assert!(set_up_from_here(&history, &devnet, &account));
        // Bytes that do not read as a transaction set nothing up.
        let mut junk = History::default();
        let garbled = sent(&mut junk, 7, &[1, 2, 3], &devnet);
        junk.set_status(&garbled, &TxStatus::Confirmed { slot: 12 });
        assert!(!set_up_from_here(&junk, &devnet, &account));
    }

    #[test]
    fn a_kept_rotation_is_sent_again_only_at_a_nonce_it_was_signed_at() {
        use wallet_core::protocol::{KeyRotation, RotationSignature};
        let signed_at = |nonce: [u8; 32]| RotationSignature {
            nonce,
            signature: vec![1; 8],
        };
        let kept = KeyRotation {
            account: [9; 32],
            verifier: [0; 32],
            next_key: vec![3; 8],
            signed: vec![signed_at([1; 32]), signed_at([2; 32])],
        };
        let read = |nonce: [u8; 32], key: Vec<u8>| wallet_core::protocol::AccountState {
            account: [9; 32],
            verifier: [0; 32],
            nonce,
            leaf_floor: 4,
            key,
        };
        assert_eq!(
            kept_rotation_can_land(&kept, &read([1; 32], vec![4; 8])),
            Ok(())
        );
        assert_eq!(
            kept_rotation_can_land(&kept, &read([2; 32], vec![4; 8])),
            Ok(())
        );

        // The account moved on: only another attempt moves it, and it is not
        // made here unasked.
        let moved = kept_rotation_can_land(&kept, &read([7; 32], vec![4; 8])).unwrap_err();
        assert!(moved.contains("Nothing was sent"), "{moved}");
        assert!(moved.contains("confirm it"), "{moved}");
        assert!(moved.contains("node is wrong or behind"), "{moved}");

        // It already holds the key the rotation moves to.
        let landed = kept_rotation_can_land(&kept, &read([1; 32], vec![3; 8])).unwrap_err();
        assert!(landed.contains("already holds"), "{landed}");
        assert!(landed.contains("without signing"), "{landed}");
    }

    #[test]
    fn a_key_taken_restored_says_why_and_how_it_comes_back() {
        use wallet_core::vector::MoveUnproven;
        let text = |why, from| taken_restored_text("Tree", why, from);
        for from in [ProofFrom::Node, ProofFrom::Scanned] {
            let another = text(MoveUnproven::AnotherCopy, from);
            assert!(
                another.starts_with("The account of Tree moved"),
                "{another}"
            );
            assert!(another.contains("another copy"), "{another}");
            assert!(another.contains("press Rotate key"), "{another}");
            assert!(text(MoveUnproven::SignedSince, from).contains("has signed since"));
        }
        let node = text(MoveUnproven::NotShown, ProofFrom::Node);
        assert!(
            node.contains(&format!("last {}", wallet_flows::vector::MOVE_SEARCH)),
            "{node}"
        );
        assert!(node.contains("press Rotate key"), "{node}");
        // An older online device shows no proof of any move: rotating again
        // would come in restored again, so the text says to update it first.
        let scanned = text(MoveUnproven::NotShown, ProofFrom::Scanned);
        assert!(
            scanned.contains("rotating again does not help"),
            "{scanned}"
        );
        assert!(
            scanned.contains("Update it, then scan its account state again"),
            "{scanned}"
        );
        assert!(!scanned.ends_with("press Rotate key."), "{scanned}");
    }
}

/// Closing a Vector wallet through the real session, on a window with no
/// screen drawn, against a node written out in the test.
#[cfg(test)]
mod close_tests {
    use super::*;
    use crate::state::session::OnlineHooks;
    use crate::state::submit::SubmitHandle;
    use crate::state::use_session;
    use app_core::testing::{kit, Kit};
    use app_core::{Core, TxStatus};
    use dioxus::dioxus_core::{NoOpMutations, ScopeId, VirtualDom};
    use dioxus::prelude::*;
    use std::cell::Cell;
    use std::rc::Rc;
    use std::sync::Arc;
    use wallet_core::stake::STAKE_HISTORY_ID;
    use wallet_core::vector::{address, seed, system_pda, SchemeId, HEADER_LEN, PROGRAM_ID};
    use wallet_core::{
        Authority, KeypairSigner, NewSigner, Origin, RawAccount, SeedKind, SolanaRpc, WalletKind,
        WalletSigner,
    };
    use wallet_flows::testing::{pk, stake_history_account, FakeRpc};
    use wallet_flows::vector::{CloseAccount, CloseKeys};

    const CLOCK: Pubkey = Pubkey::from_str_const("SysvarC1ock11111111111111111111111111111111");
    const SYSVAR_OWNER: Pubkey =
        Pubkey::from_str_const("Sysvar1111111111111111111111111111111111111");
    const PHRASE: &str =
        "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon about";

    /// How long [`Screen::run`] waits for what it runs to end. The slowest,
    /// Rotate key's two reads 1.2 s apart and an XMSS signature, takes about
    /// a second on one busy core.
    const RUN_DEADLINE: std::time::Duration = std::time::Duration::from_secs(120);

    /// The node the window reads, which a test can change: the chain moves
    /// on between two presses.
    type Node = Arc<std::sync::Mutex<Arc<FakeRpc>>>;

    #[derive(Clone)]
    struct Held {
        core: Core,
        rpc: Node,
        session: Rc<Cell<Option<Session>>>,
    }

    fn app(held: Held) -> Element {
        let core = use_hook(|| CopyValue::new(held.core.clone()));
        let rpc = held.rpc.clone();
        let hooks = OnlineHooks::new(
            move || Ok(rpc.lock().unwrap().clone() as Arc<dyn SolanaRpc>),
            || {},
            || {},
            || Box::pin(async { Ok(String::new()) }),
        );
        let session = use_session(core, hooks, SubmitHandle::none());
        held.session.set(Some(session));
        rsx! {}
    }

    fn clock(slot: u64) -> RawAccount {
        let mut data = vec![0u8; 40];
        data[..8].copy_from_slice(&slot.to_le_bytes());
        RawAccount {
            lamports: 1,
            data,
            owner: SYSVAR_OWNER,
            executable: false,
            rent_epoch: 0,
        }
    }

    /// The Ed25519 account of `key`, created in slot `created`, holding
    /// `rent`.
    fn ed25519_account(key: &[u8], created: u64, rent: u64) -> RawAccount {
        let mut data = vec![0u8; SchemeId::Ed25519.account_len()];
        data[..32].copy_from_slice(&[4; 32]);
        data[32..64].copy_from_slice(&seed(SchemeId::Ed25519, key));
        data[64..96].copy_from_slice(SchemeId::Ed25519.verifier().as_ref());
        wallet_flows::testing::vector_lens(&mut data, SchemeId::Ed25519);
        data[96..104].copy_from_slice(&created.to_le_bytes());
        data[104] = 254;
        data[105] = 253;
        data[HEADER_LEN..].copy_from_slice(key);
        RawAccount {
            lamports: rent,
            data,
            owner: PROGRAM_ID,
            executable: false,
            rent_epoch: 0,
        }
    }

    /// A node at slot 10 with the stake history, and the account of `key`
    /// when `created` says it was made.
    fn node(key: &[u8], created: Option<u64>) -> FakeRpc {
        let rpc = FakeRpc::default()
            .with_account(CLOCK, clock(10))
            .with_account(STAKE_HISTORY_ID, stake_history_account());
        match created {
            Some(slot) => rpc.with_account(account_of(key), ed25519_account(key, slot, 900)),
            None => rpc,
        }
    }

    fn account_of(key: &[u8]) -> Pubkey {
        address(&PROGRAM_ID, SchemeId::Ed25519, key).unwrap()
    }

    /// A window over a vault with a hot key that pays fees, and a Vector
    /// wallet of an Ed25519 key another device holds, paid by it.
    struct Screen {
        _kit: Kit,
        dom: VirtualDom,
        session: Session,
        payer: Pubkey,
        vector: WalletId,
        key: Vec<u8>,
        node: Node,
    }

    impl Screen {
        async fn new(node: impl FnOnce(&[u8]) -> FakeRpc) -> Self {
            let kit = kit();
            kit.core.create_vault("pw").unwrap();
            let fees = WalletRecord::from_keypair_seed("Fees", [7; 32]);
            let payer = fees.address().unwrap();
            let signers = vec![NewSigner {
                pubkey: payer,
                label: "Fees".into(),
                origin: Origin::Imported,
                wallet: fees.clone(),
            }];
            kit.core
                .enroll(
                    "add_signers",
                    |data| data.add_signers(&signers),
                    |book, _| wallet_core::name_signers(book, &signers),
                )
                .unwrap();
            let key = KeypairSigner::new_random().pubkey().to_bytes().to_vec();
            let mut wallet = WalletRecord::vector(
                "Vector",
                SchemeId::Ed25519,
                PROGRAM_ID,
                key.clone(),
                Authority::Outside,
            );
            wallet.kind.set_fee_payer(Some(fees.id));
            let vector = wallet.id;
            let held = Rc::new(Cell::new(None));
            let node = Arc::new(std::sync::Mutex::new(Arc::new(node(&key))));
            let mut dom = VirtualDom::new_with_props(
                app,
                Held {
                    core: kit.core.clone(),
                    rpc: node.clone(),
                    session: held.clone(),
                },
            );
            dom.rebuild_in_place();
            let session = held.get().unwrap();
            dom.in_scope(ScopeId::ROOT, || session.add_contract_wallet(wallet))
                .unwrap();
            Self {
                _kit: kit,
                dom,
                session,
                payer,
                vector,
                key,
                node,
            }
        }

        /// The chain moves on: the window reads `rpc` from now on.
        fn set_node(&self, rpc: FakeRpc) {
            *self.node.lock().unwrap() = Arc::new(rpc);
        }

        fn act<R>(&self, then: impl FnOnce(Session) -> R) -> R {
            self.dom.in_scope(ScopeId::ROOT, || then(self.session))
        }

        /// Run `fut`, made with the session, inside the window until it ends.
        async fn run<F>(&mut self, fut: impl FnOnce(Session) -> F) -> F::Output
        where
            F: std::future::Future + 'static,
            F::Output: 'static,
        {
            let out = Rc::new(std::cell::RefCell::new(None));
            let put = out.clone();
            let fut = fut(self.session);
            self.dom.in_scope(ScopeId::ROOT, || {
                spawn(async move {
                    let done = fut.await;
                    *put.borrow_mut() = Some(done);
                })
            });
            // A wall-clock deadline, not a count of rounds: what runs off
            // the window (an XMSS key made, a steady read's pause) takes
            // longer on a busy runner, and a round ends early whenever the
            // window has work.
            let started = std::time::Instant::now();
            while started.elapsed() < RUN_DEADLINE {
                let _ = tokio::time::timeout(
                    std::time::Duration::from_millis(10),
                    self.dom.wait_for_work(),
                )
                .await;
                self.dom.render_immediate(&mut NoOpMutations);
                if let Some(done) = out.borrow_mut().take() {
                    return done;
                }
            }
            panic!("it did not end within {RUN_DEADLINE:?}");
        }

        fn on_sign(&self) -> Option<Vec<u8>> {
            self.act(|session| session.forms.sign.wire.peek().clone())
        }

        /// Note in this device's history that `wire` was sent from here and
        /// landed as `signature`.
        fn sent_and_landed(&self, signature: wallet_core::TxId, wire: &[u8]) {
            self.act(|session| {
                let cluster = session.cluster();
                session.history_deferred("test", |history| {
                    history.record_sent(signature, &cluster, wire, Vec::new(), "Sign", 1);
                    history.set_status(&signature, &TxStatus::Confirmed { slot: 11 })
                });
            });
        }
    }

    /// The close of `key`'s account to `receiver`, as the flow builds it on
    /// a node where the account is open.
    async fn close_wire(
        route: &wallet_core::SigningRoute,
        key: &[u8],
        receiver: Pubkey,
    ) -> Vec<u8> {
        let keys = CloseKeys {
            key: key.to_vec(),
            ..CloseKeys::default()
        };
        wallet_flows::vector::close(&node(key, Some(3)), route, &keys, receiver)
            .await
            .unwrap()
            .wire
    }

    #[tokio::test]
    async fn a_wallet_that_still_holds_sol_is_offered_no_close_and_the_flow_refuses_one() {
        let mut screen = Screen::new(|key| {
            let address = system_pda(&account_of(key));
            node(key, Some(3)).with_account(
                address,
                RawAccount {
                    lamports: 5_000,
                    data: Vec::new(),
                    owner: wallet_core::SYSTEM_PROGRAM_ID,
                    executable: false,
                    rent_epoch: 0,
                },
            )
        })
        .await;
        let id = screen.vector;
        let state = screen
            .run(move |session| vector_close_state(session, id))
            .await
            .unwrap();
        let VectorClose::Ready(ready) = state else {
            panic!("the account is open: {state:?}");
        };
        assert_eq!(ready.state, CloseAccount::Open { rent: 900 });
        assert_eq!(ready.lamports, 5_000);
        assert!(ready.refusal().unwrap().contains("Move everything out"));

        let payer = screen.payer;
        let refused = screen
            .run(move |session| close_vector(session, id, payer))
            .await
            .unwrap_err();
        assert!(refused.contains("still holds"), "{refused}");
        assert_eq!(screen.on_sign(), None);
    }

    #[tokio::test]
    async fn an_emptied_wallet_closes_to_its_fee_payer_on_the_sign_screen() {
        let mut screen = Screen::new(|key| node(key, Some(3))).await;
        let id = screen.vector;
        let state = screen
            .run(move |session| vector_close_state(session, id))
            .await
            .unwrap();
        let VectorClose::Ready(ready) = state else {
            panic!("the account is open: {state:?}");
        };
        assert!(ready.is_empty());
        assert_eq!(ready.refusal(), None);
        // The rent goes to the fee payer unless another is chosen.
        let receiver = screen.act(|session| close_receiver(session, id));
        assert_eq!(receiver, Some(screen.payer));

        // Not to the wallet's own address, in the flow's words.
        let own = ready.address;
        let refused = screen
            .run(move |session| close_vector(session, id, own))
            .await
            .unwrap_err();
        assert!(
            refused.contains("cannot go to the wallet's own address"),
            "{refused}"
        );
        assert_eq!(screen.on_sign(), None);

        let payer = screen.payer;
        screen
            .run(move |session| close_vector(session, id, payer))
            .await
            .unwrap();
        let wire = screen.on_sign().expect("the close is on the Sign screen");
        let tx = wallet_core::decode_v1_transaction(&wire).unwrap();
        assert_eq!(tx.fee_payer(), Some(screen.payer));
        assert!(wallet_core::relay::vector_accounts(&tx).contains(&account_of(&screen.key)));
    }

    #[tokio::test]
    async fn an_account_never_created_is_absent_and_not_closed() {
        let mut screen = Screen::new(|key| node(key, None)).await;
        let id = screen.vector;
        // Something else sent from here that landed is no close.
        let other = wallet_flows::testing::legacy_transfer(screen.payer, pk(9));
        screen.sent_and_landed(
            wallet_core::TxId::Signature(solana_signature::Signature::from([1; 64])),
            &other,
        );
        let state = screen
            .run(move |session| vector_close_state(session, id))
            .await
            .unwrap();
        assert_eq!(state, VectorClose::Absent);
    }

    #[tokio::test]
    async fn a_close_sent_from_here_that_landed_makes_the_missing_account_closed() {
        let mut screen = Screen::new(|key| node(key, None)).await;
        let id = screen.vector;
        let route = screen.act(|session| session.route_of(id)).unwrap();
        let wire = close_wire(&route, &screen.key, pk(9)).await;
        let signature = wallet_core::TxId::Signature(solana_signature::Signature::from([2; 64]));

        // Sent, and not landed yet: the account is only missing.
        screen.act(|session| {
            let cluster = session.cluster();
            session.history_deferred("test", |history| {
                history.record_sent(signature, &cluster, &wire, Vec::new(), "Sign", 1);
                true
            });
        });
        let state = screen
            .run(move |session| vector_close_state(session, id))
            .await
            .unwrap();
        assert_eq!(state, VectorClose::Absent);

        screen.sent_and_landed(signature, &wire);
        let state = screen
            .run(move |session| vector_close_state(session, id))
            .await
            .unwrap();
        assert_eq!(state, VectorClose::Closed(signature));
    }

    #[tokio::test]
    async fn a_closed_wallet_of_an_account_is_read_without_a_change_then_noted_closed_once() {
        let mut screen = Screen::new(|_| FakeRpc::default().with_account(CLOCK, clock(10))).await;
        let seed = screen
            .act(|session| session.add_seed("Treasury", PHRASE, "", true))
            .unwrap()
            .id;
        let kind = SeedKind::Vector {
            scheme: SchemeId::Ed25519,
        };
        let added = screen
            .run(move |session| async move {
                session.open_kind(seed, 0, kind, "Treasury · Vector").await
            })
            .await
            .unwrap();
        let id = *added.last().unwrap();
        let key = screen.act(|session| {
            session
                .wallet_summaries()
                .into_iter()
                .find(|wallet| wallet.id == id)
                .and_then(|wallet| wallet.contract)
                .as_ref()
                .and_then(WalletKind::vector_settings)
                .map(|settings| settings.key.to_vec())
                .unwrap()
        });
        let mut route = screen.act(|session| session.route_of(id)).unwrap();
        route.fee_payer.get_or_insert((screen.vector, screen.payer));
        let wire = close_wire(&route, &key, pk(9)).await;
        let signature = wallet_core::TxId::Signature(solana_signature::Signature::from([3; 64]));
        screen.sent_and_landed(signature, &wire);

        let wallets = |screen: &Screen| screen.act(|session| session.wallets.peek().clone());
        let closed = |screen: &Screen| {
            wallets(screen).seeds[0]
                .sub(0)
                .map(|open| open.closed.clone())
                .unwrap_or_default()
        };

        // The read changes nothing: the screens that read the wallets have
        // nothing new to render before its answer is shown.
        let before = wallets(&screen);
        for _ in 0..2 {
            let state = screen
                .run(move |session| vector_close_state(session, id))
                .await
                .unwrap();
            assert_eq!(state, VectorClose::Closed(signature));
        }
        assert!(Arc::ptr_eq(&before, &wallets(&screen)));
        assert_eq!(closed(&screen), Vec::<SeedKind>::new());

        // Noted once the answer is shown, and only once.
        screen.act(|session| note_closed(session, id));
        assert_eq!(closed(&screen), vec![kind]);
        let noted = wallets(&screen);
        screen.act(|session| note_closed(session, id));
        assert!(Arc::ptr_eq(&noted, &wallets(&screen)));
    }

    #[tokio::test]
    async fn a_closed_wallet_of_an_account_is_not_noted_while_the_vault_is_locked() {
        let mut screen = Screen::new(|_| FakeRpc::default().with_account(CLOCK, clock(10))).await;
        let seed = screen
            .act(|session| session.add_seed("Treasury", PHRASE, "", true))
            .unwrap()
            .id;
        let kind = SeedKind::Vector {
            scheme: SchemeId::Ed25519,
        };
        let id = *screen
            .run(move |session| async move {
                session.open_kind(seed, 0, kind, "Treasury · Vector").await
            })
            .await
            .unwrap()
            .last()
            .unwrap();
        screen.act(|session| session.lock());
        let before = screen.act(|session| session.wallets.peek().clone());
        screen.act(|session| note_closed(session, id));
        assert!(Arc::ptr_eq(
            &before,
            &screen.act(|session| session.wallets.peek().clone())
        ));
    }

    #[tokio::test]
    async fn a_nonce_account_the_vault_could_not_record_is_not_opened_to_sign() {
        let mut screen = Screen::new(|_| FakeRpc::default()).await;
        let (signer, cold) = screen.act(|session| {
            let payer = session.wallet_at(&screen.payer).unwrap().id;
            let mut signer = WalletRecord::programmatic("Signer", pk(3), None);
            signer.kind.set_fee_payer(Some(payer));
            let mut cold = WalletRecord::offline("Cold", pk(4));
            cold.kind.set_fee_payer(Some(payer));
            let ids = (signer.id, cold.id);
            session.add_contract_wallet(signer).unwrap();
            session.add_contract_wallet(cold).unwrap();
            ids
        });
        // The app locks itself while the node answers.
        screen.act(|session| session.lock());
        let made = screen
            .run(|session| async move { create_nonce(session, signer).await })
            .await;
        assert!(made.is_err());
        assert_eq!(screen.on_sign(), None);
        let made = screen
            .run(|session| async move { create_durable_nonce(session, cold).await })
            .await;
        assert!(made.is_err());
        assert_eq!(screen.on_sign(), None);
    }

    /// The XMSS account of `key` before its first key signed, at `nonce`.
    fn xmss_account(key: &[u8], nonce: [u8; 32]) -> RawAccount {
        moved_xmss_account(key, key, nonce)
    }

    /// The XMSS account made with `created`, holding `holds` before it
    /// signed, at `nonce`.
    fn moved_xmss_account(created: &[u8], holds: &[u8], nonce: [u8; 32]) -> RawAccount {
        use wallet_core::vector::xmss_next_key;
        let identity = xmss_next_key(holds, 0).unwrap();
        let created = xmss_next_key(created, 0).unwrap();
        let mut data = vec![0u8; SchemeId::Xmss.account_len()];
        data[..32].copy_from_slice(&nonce);
        data[32..64].copy_from_slice(&seed(SchemeId::Xmss, &created));
        data[64..96].copy_from_slice(SchemeId::Xmss.verifier().as_ref());
        wallet_flows::testing::vector_lens(&mut data, SchemeId::Xmss);
        data[96..104].copy_from_slice(&3u64.to_le_bytes());
        data[104] = 254;
        data[105] = 253;
        data[HEADER_LEN..].copy_from_slice(&identity);
        RawAccount {
            lamports: 900,
            data,
            owner: PROGRAM_ID,
            executable: false,
            rent_epoch: 0,
        }
    }

    /// The first XMSS key of number 0 of the account of [`PHRASE`], made
    /// once for every test.
    fn first_xmss_key() -> Vec<u8> {
        static KEY: std::sync::OnceLock<Vec<u8>> = std::sync::OnceLock::new();
        KEY.get_or_init(|| {
            wallet_core::vector::phrase_key(PHRASE, SchemeId::Xmss, 0)
                .unwrap()
                .0
        })
        .clone()
    }

    fn xmss_address(key: &[u8]) -> Pubkey {
        address(&PROGRAM_ID, SchemeId::Xmss, key).unwrap()
    }

    /// A node at slot 10, with the XMSS account of [`PHRASE`] when `held`.
    fn xmss_node(held: bool) -> FakeRpc {
        let rpc = FakeRpc::default().with_account(CLOCK, clock(10));
        if !held {
            return rpc;
        }
        let key = first_xmss_key();
        rpc.with_account(xmss_address(&key), xmss_account(&key, [6; 32]))
    }

    impl Screen {
        fn account(&self, made_here: bool) -> wallet_core::SeedId {
            self.act(|session| session.add_seed("Treasury", PHRASE, "", made_here))
                .unwrap()
                .id
        }

        async fn check(&mut self, seed: wallet_core::SeedId) -> XmssCheck {
            self.run(move |session| check_xmss(session, seed, 0))
                .await
                .unwrap()
        }

        async fn open(
            &mut self,
            seed: wallet_core::SeedId,
            check: XmssCheck,
            answer: Option<bool>,
        ) -> Result<XmssOpened, String> {
            self.run(move |session| async move {
                open_xmss(session, seed, 0, "Treasury · XMSS", check, answer).await
            })
            .await
        }

        /// The XMSS wallets on this device.
        fn xmss_wallets(&self) -> Vec<WalletId> {
            self.act(|session| {
                session
                    .wallet_summaries()
                    .into_iter()
                    .filter(|wallet| {
                        wallet
                            .contract
                            .as_ref()
                            .and_then(WalletKind::vector_settings)
                            .is_some_and(|settings| settings.scheme == SchemeId::Xmss)
                    })
                    .map(|wallet| wallet.id)
                    .collect()
            })
        }
    }

    #[tokio::test]
    async fn words_made_here_are_asked_for_too_and_nothing_is_added_unanswered() {
        let mut screen = Screen::new(|_| xmss_node(false)).await;
        let seed = screen.account(true);
        let check = screen.check(seed).await;
        assert_eq!(
            check.arrival,
            wallet_core::vector::XmssArrival::Ask(wallet_core::vector::XmssSeen::NoAccount)
        );
        let refused = screen.open(seed, check.clone(), None).await.unwrap_err();
        assert!(refused.contains("Answer whether"), "{refused}");
        assert!(screen.xmss_wallets().is_empty());

        let opened = screen.open(seed, check, Some(false)).await.unwrap();
        assert!(!opened.restored);
        assert_eq!(opened.note, None);
        assert_eq!(screen.xmss_wallets().len(), 1);
    }

    #[tokio::test]
    async fn a_yes_brings_the_wallet_in_restored() {
        let mut screen = Screen::new(|_| xmss_node(false)).await;
        let seed = screen.account(true);
        let check = screen.check(seed).await;
        let opened = screen.open(seed, check, Some(true)).await.unwrap();
        assert!(opened.restored);
    }

    #[tokio::test]
    async fn a_no_on_a_node_that_does_not_answer_adds_nothing() {
        let mut screen = Screen::new(|_| FakeRpc {
            offline: true,
            ..FakeRpc::default()
        })
        .await;
        let seed = screen.account(false);
        let check = screen.check(seed).await;
        assert_eq!(
            check.arrival,
            wallet_core::vector::XmssArrival::Ask(wallet_core::vector::XmssSeen::Unread)
        );
        let refused = screen
            .open(seed, check.clone(), Some(false))
            .await
            .unwrap_err();
        assert!(refused.contains("node did not answer"), "{refused}");
        assert!(screen.xmss_wallets().is_empty());
        // Yes needs no node: it is the careful answer.
        assert!(screen.open(seed, check, Some(true)).await.unwrap().restored);
        assert_eq!(screen.xmss_wallets().len(), 1);
    }

    #[tokio::test]
    async fn an_account_set_up_here_is_asked_for_and_one_set_up_elsewhere_is_not() {
        let key = first_xmss_key();
        let mut screen = Screen::new(|_| xmss_node(true)).await;
        let seed = screen.account(true);
        let check = screen.check(seed).await;
        assert_eq!(
            check.arrival,
            wallet_core::vector::XmssArrival::Restored(
                wallet_core::vector::XmssUse::SetUpElsewhere
            )
        );

        // Set up from here, landed: the person is asked, since this device
        // may have set it up for a wallet kept on another.
        let set_up = wallet_core::vector::initialize(&screen.payer, SchemeId::Xmss, &key)
            .unwrap()
            .remove(0);
        let wire = wallet_core::compile_v1_budget(
            screen.payer,
            set_up,
            None,
            Some(solana_hash::Hash::new_from_array([5; 32])),
            wallet_core::ComputeBudgetSpec::default(),
        )
        .unwrap()
        .wire;
        screen.sent_and_landed(
            wallet_core::TxId::Signature(solana_signature::Signature::from([8; 64])),
            &wire,
        );
        let asked = screen.check(seed).await;
        assert_eq!(
            asked.arrival,
            wallet_core::vector::XmssArrival::Ask(wallet_core::vector::XmssSeen::SetUpHere)
        );
        assert!(screen.open(seed, asked.clone(), None).await.is_err());
        let opened = screen.open(seed, asked, Some(false)).await.unwrap();
        assert!(!opened.restored);
        assert_eq!(opened.note, None);
    }

    #[tokio::test]
    async fn a_kept_rotation_of_a_restored_wallet_is_sent_again_with_no_new_signature() {
        let key = first_xmss_key();
        let account = xmss_address(&key);
        let mut screen = Screen::new(|_| xmss_node(true)).await;
        let seed = screen.account(false);
        let check = screen.check(seed).await;
        let opened = screen.open(seed, check, None).await.unwrap();
        assert!(opened.restored);
        let id = *opened.added.last().unwrap();
        // Its fees are paid by the hot key, picked in its Settings.
        let fees = screen.vector;
        screen.act(|session| {
            let (payer, _) = session.route_of(fees).unwrap().fee_payer.unwrap();
            session
                .update_wallet(id, |kind| kind.set_fee_payer(Some(payer)))
                .unwrap();
        });

        // Nothing kept yet: nothing to send again.
        let refused = screen
            .run(move |session| resend_kept_rotation(session, id))
            .await
            .unwrap_err();
        assert!(refused.contains("No rotation"), "{refused}");

        let pressed = screen
            .run(move |session| rotate_online(session, id, None))
            .await
            .unwrap();
        assert!(matches!(pressed, RotateOnline::Sent), "{pressed:?}");
        let kept = screen
            .act(|session| session.kept_rotation(&account))
            .unwrap();
        assert_eq!(kept.signed.len(), 1);
        assert_eq!(kept.signed[0].nonce, [6; 32]);
        let first = screen.on_sign().unwrap();

        // Sent again: the same rotation, no new signature, on Review and
        // Sign again.
        screen.act(|session| {
            let mut wire = session.forms.sign.wire;
            wire.set(None);
        });
        screen
            .run(move |session| resend_kept_rotation(session, id))
            .await
            .unwrap();
        assert_eq!(
            screen.act(|session| session.kept_rotation(&account)),
            Some(kept)
        );
        let again = screen.on_sign().unwrap();
        let verify = |wire: &[u8]| {
            wallet_core::decode_transaction(wire, &wallet_core::LookupTables::default())
                .unwrap()
                .native_instructions()
                .iter()
                .filter(|ix| ix.program_id == SchemeId::Xmss.verifier())
                .map(|ix| ix.data.clone())
                .collect::<Vec<_>>()
        };
        assert_eq!(verify(&again), verify(&first));
        assert!(!verify(&again).is_empty());
    }

    /// The account of [`PHRASE`]'s XMSS wallet, restored here, moved to its
    /// next key by the rotation Rotate key signed here, sent from here as
    /// `sent` and landed. The node from now on holds the account at the
    /// nonce that move leaves, and lists the move's transaction only when
    /// `shown`.
    struct MovedHere {
        id: WalletId,
        account: Pubkey,
        next: Vec<u8>,
        nonce: [u8; 32],
    }

    async fn moved_here(screen: &mut Screen, shown: bool) -> MovedHere {
        use wallet_core::{AddressSignature, LandedTx};

        let key = first_xmss_key();
        let account = xmss_address(&key);
        let seed = screen.account(false);
        let check = screen.check(seed).await;
        let opened = screen.open(seed, check, None).await.unwrap();
        let id = *opened.added.last().unwrap();
        let fees = screen.vector;
        screen.act(|session| {
            let (payer, _) = session.route_of(fees).unwrap().fee_payer.unwrap();
            session
                .update_wallet(id, |kind| kind.set_fee_payer(Some(payer)))
                .unwrap();
        });
        let pressed = screen
            .run(move |session| rotate_online(session, id, None))
            .await
            .unwrap();
        assert!(matches!(pressed, RotateOnline::Sent), "{pressed:?}");
        let rotation = screen
            .act(|session| session.kept_rotation(&account))
            .unwrap();
        let wire = screen.on_sign().unwrap();
        let sent = wallet_core::TxId::Signature(solana_signature::Signature::from([21; 64]));
        screen.sent_and_landed(sent, &wire);

        let next = rotation.next_key.clone();
        // What the next key's Initialize leaves: a nonce no one could tell
        // in advance.
        let nonce = [0x66; 32];
        let mut node = FakeRpc::default()
            .with_account(CLOCK, clock(11))
            .with_account(account, moved_xmss_account(&key, &next, nonce));
        if shown {
            node.history.insert(
                account,
                vec![AddressSignature {
                    signature: sent,
                    slot: 11,
                    block_time: None,
                    err: None,
                }],
            );
            node.landed.insert(
                sent,
                LandedTx {
                    slot: 11,
                    block_time: None,
                    wire,
                    err: None,
                    fee: 5_000,
                    loaded_writable: Vec::new(),
                    loaded_readonly: Vec::new(),
                    pre_balances: Vec::new(),
                    post_balances: Vec::new(),
                    token_balances: Vec::new(),
                    logs: Vec::new(),
                },
            );
        }
        screen.set_node(node);
        MovedHere {
            id,
            account,
            next,
            nonce,
        }
    }

    impl MovedHere {
        /// A transfer out of the wallet, for its key at leaf 0 at the
        /// nonce the move left, paid by `payer`.
        fn send(&self, payer: Pubkey) -> Vec<u8> {
            use wallet_core::relay::{wrap_for_vector, xmss_keep, VectorWrap};
            wrap_for_vector(
                &wallet_flows::testing::transfer(system_pda(&self.account), pk(5)),
                &[VectorWrap {
                    account: self.account,
                    scheme: SchemeId::Xmss,
                    nonce: self.nonce,
                    update: Some(xmss_keep(0).unwrap()),
                }],
                payer,
                solana_hash::Hash::new_from_array([3; 32]),
                1_000,
            )
            .unwrap()
        }
    }

    /// Whether `signed` is `unsigned` with its XMSS `Verify` signed: the
    /// same transaction, its `Verify`'s data written.
    fn xmss_signed(unsigned: &[u8], signed: &[u8]) -> bool {
        let verify = |wire: &[u8]| {
            wallet_core::decode_transaction(wire, &wallet_core::LookupTables::default())
                .unwrap()
                .native_instructions()
                .iter()
                .find(|ix| ix.program_id == SchemeId::Xmss.verifier())
                .map(|ix| ix.data.clone())
                .unwrap()
        };
        let (before, after) = (verify(unsigned), verify(signed));
        before.len() == after.len() && before != after
    }

    impl Screen {
        /// Press Sign on Review and Sign for `wire`, and wait until it is
        /// done: what is on screen then, and the error it gave.
        async fn press_sign(&mut self, wire: Vec<u8>) -> (Option<Vec<u8>>, Option<String>) {
            use crate::actions::sign_screen::{sign_loaded, BlockhashOnSign};
            use crate::state::forms::{SignLoad, TxSource};
            let busy = self.act(|session| {
                session.open_in_sign(SignLoad::new(wire.clone(), TxSource::Pasted));
                let busy = Signal::new(false);
                sign_loaded(session, busy, BlockhashOnSign::Keep);
                busy
            });
            let started = std::time::Instant::now();
            while started.elapsed() < RUN_DEADLINE {
                let _ = tokio::time::timeout(
                    std::time::Duration::from_millis(10),
                    self.dom.wait_for_work(),
                )
                .await;
                self.dom.render_immediate(&mut NoOpMutations);
                if !*busy.peek() {
                    let form = self.session.forms.sign;
                    return (form.wire.peek().clone(), form.error.peek().clone());
                }
            }
            panic!("Sign did not end within {RUN_DEADLINE:?}");
        }

        fn restored(&self, id: WalletId) -> bool {
            self.act(|session| session.recovery_left(id)).is_some()
        }
    }

    #[tokio::test]
    async fn a_send_right_after_its_own_move_landed_signs_with_the_next_key() {
        let mut screen = Screen::new(|_| xmss_node(true)).await;
        let moved = moved_here(&mut screen, true).await;
        assert!(screen.restored(moved.id));
        // Wallets was not opened: the move is not taken yet.
        let unseen = screen.act(|session| {
            session.vector_moves_landed_unseen(&[wallet_core::relay::VectorContext {
                account: moved.account,
                scheme: SchemeId::Xmss,
                nonce: Some(moved.nonce),
                key: Some(moved.next.clone()),
                leaf_floor: 0,
                cannot_sign: None,
            }])
        });
        assert_eq!(unseen, [moved.id]);

        let send = moved.send(screen.payer);
        let (signed, error) = screen.press_sign(send.clone()).await;
        assert_eq!(error, None);
        assert!(xmss_signed(&send, &signed.unwrap()));
        // Taken through the move proof: its own, whole again.
        assert!(!screen.restored(moved.id));
        assert_eq!(
            screen.act(|session| session.vector_recorded_key(moved.account)),
            Some(first_xmss_key())
        );
        assert_eq!(
            screen.act(|session| session.vector_prepared_next_key(moved.id)),
            None
        );
    }

    #[tokio::test]
    async fn a_send_after_a_move_the_node_does_not_show_gives_the_reason_it_was_taken_restored() {
        let mut screen = Screen::new(|_| xmss_node(true)).await;
        let moved = moved_here(&mut screen, false).await;
        let send = moved.send(screen.payer);
        let (_, error) = screen.press_sign(send.clone()).await;
        let error = error.unwrap();
        assert!(
            error.contains("the node did not show which signature moved it"),
            "{error}"
        );
        assert!(error.ends_with("Nothing was signed."), "{error}");
        assert!(!error.contains("A lost copy may have signed"), "{error}");
        // Taken, as a restored copy's: it signs only a move on.
        assert!(screen.restored(moved.id));
    }

    #[tokio::test]
    async fn a_site_request_signed_in_the_modal_right_after_the_move_takes_it_first() {
        use crate::actions::sign_screen::read_for_signing;
        let mut screen = Screen::new(|_| xmss_node(true)).await;
        let moved = moved_here(&mut screen, true).await;
        let send = moved.send(screen.payer);
        // What the modal's Sign does (`sign_for_site`): the accounts read
        // and the moves taken, then the vault's keys.
        let wire = send.clone();
        let read = screen
            .run(move |session| async move {
                let rpc = session.rpc().ok();
                read_for_signing(session, rpc.as_deref(), &wire, Vec::new()).await
            })
            .await;
        assert!(read.current);
        assert!(read.taken_restored.is_empty());
        let done = screen
            .act(|session| session.sign_locally(&send, &read.known))
            .unwrap();
        assert!(xmss_signed(&send, &done.wire));
        assert!(!screen.restored(moved.id));
    }

    #[tokio::test]
    async fn only_moves_sent_from_here_that_did_not_fail_on_this_cluster_are_asked_for_first() {
        use wallet_core::protocol::AccountState;
        use wallet_core::vector::rotation_message;
        let mut screen = Screen::new(|_| xmss_node(true)).await;
        let moved = moved_here(&mut screen, true).await;
        let state = AccountState {
            account: moved.account.to_bytes(),
            verifier: SchemeId::Xmss.verifier().to_bytes(),
            nonce: moved.nonce,
            leaf_floor: 0,
            key: moved.next.clone(),
        };
        let sent = wallet_core::TxId::Signature(solana_signature::Signature::from([21; 64]));
        assert_eq!(
            screen.act(|session| moves_sent_here(&session, &state)),
            [sent]
        );
        let the_move = screen.act(|session| {
            let history = session.history.peek();
            history.wire(history.get(&sent).unwrap()).unwrap()
        });
        // The same move, recorded four other ways.
        let (failed, listed, elsewhere, other_key) = (
            wallet_core::TxId::Signature(solana_signature::Signature::from([22; 64])),
            wallet_core::TxId::Signature(solana_signature::Signature::from([23; 64])),
            wallet_core::TxId::Signature(solana_signature::Signature::from([24; 64])),
            wallet_core::TxId::Signature(solana_signature::Signature::from([25; 64])),
        );
        let named = first_xmss_key();
        let elsewhere_move = {
            let update = wallet_core::vector::xmss_update(1);
            let message = rotation_message(moved.account, &update, &named, &[6; 32]).unwrap();
            let instructions = wallet_core::vector::rotation(
                moved.account,
                &update,
                &named,
                &message,
                &vec![7u8; SchemeId::Xmss.signature_len()],
            )
            .unwrap();
            wallet_core::compile_v1_budget(
                screen.payer,
                instructions,
                None,
                Some(solana_hash::Hash::new_from_array([5; 32])),
                wallet_core::ComputeBudgetSpec::default(),
            )
            .unwrap()
            .wire
        };
        screen.act(|session| {
            let cluster = session.cluster();
            session.history_deferred("test", |history| {
                // Sent from here and failed.
                history.record_sent(failed, &cluster, &the_move, Vec::new(), "Sign", 2);
                history.set_status(
                    &failed,
                    &TxStatus::Failed {
                        error: "failed".into(),
                    },
                );
                // Listed by the node, not sent from here.
                history.merge_listed(
                    &cluster,
                    moved.account,
                    &[wallet_core::AddressSignature {
                        signature: listed,
                        slot: 12,
                        block_time: None,
                        err: None,
                    }],
                    3,
                );
                // Sent from here on another cluster.
                history.record_sent(
                    elsewhere,
                    &wallet_core::Cluster::Testnet,
                    &the_move,
                    Vec::new(),
                    "Sign",
                    4,
                );
                // Sent from here, moving the account to another key.
                history.record_sent(other_key, &cluster, &elsewhere_move, Vec::new(), "Sign", 5);
                true
            });
        });
        assert_eq!(
            screen.act(|session| moves_sent_here(&session, &state)),
            [sent]
        );
    }
}
