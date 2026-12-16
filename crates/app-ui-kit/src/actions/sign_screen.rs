//! What the Sign screen does with the transaction on it: take in what arrives,
//! simulate, sign and submit.

use crate::actions::idl_check::fetch_missing_idls;
use crate::actions::job::Job;
use crate::actions::sign::{prepare_request, rebuild_for_wallets, ReceivedMeta, ONTO_NONCE_NOTE};
use crate::actions::{sentence, spawn_app_task};
use crate::diagnostics::{next_flow_id, source_name, TxLog};
use crate::state::forms::{
    Asked, BlockhashExpiry, SignLoad, SimState, SiteSend, Submission, TxSource,
};
use crate::state::session::Session;
use app_core::bridge::BridgeAnswer;
use dioxus::prelude::*;
use solana_pubkey::Pubkey;
#[cfg(test)]
use wallet_core::decode_v1_transaction;
use wallet_core::protocol::{AccountState, MoveProof, QrObject, Signed, TxContext};
use wallet_core::relay::{
    accept_signature_in, authority_signature_objects, authority_slots_in, overlay_note,
    vector_signature_objects, AuthContext, SignatureUse, VectorContext,
};
use wallet_core::vector::FloorsFrom;
use wallet_core::{
    copy_signature, decode_transaction, decode_v1_like_transaction, parse_wire, renew,
    sha256_bytes, signing_status_in, Converted, DecodeError, DecodedTx, HardwareVendor,
    KeypairSigner, LocalKeys, LookupTables, Phrase, SignerRole, SignerState, TxFormat,
    WalletSigner,
};
use wallet_flows::adapt::rebuilt_note;
pub use wallet_flows::offer::BlockhashOnSign;
use wallet_flows::offer::{submits_on_sign, SignedFacts};
use wallet_flows::request::{
    accounts_created, one_time_signers, replaceable_signers, reshape_unsupported,
};
use wallet_flows::send::SendFailure;
use wallet_flows::sign::{Signed as SignedTx, VectorSigning};

#[cfg(test)]
mod tests;

/// Rebuild the transaction on Sign for the keyless wallet it asks to sign:
/// inside a Squads proposal, or behind a signer's authorization. A
/// transaction loaded in its place meanwhile is left alone. Like every
/// rebuild here, it goes on when the screen is left, so what it made is
/// there on the way back.
pub fn rebuild_loaded(session: Session) {
    let form = session.forms.sign;
    let (mut error, mut note, mut wire) = (form.error, form.note, form.wire);
    let Some(loaded) = form.wire.peek().clone() else {
        return;
    };
    let Some(job) = Job::start(session, form.rebuilding) else {
        return;
    };
    error.set(None);
    spawn_app_task(async move {
        let result = rebuild_for_wallets(session, loaded).await;
        if !job.unchanged() {
            return;
        }
        match result {
            Ok((rebuilt, Some(adapted), height)) => {
                wire.set(Some(rebuilt));
                let mut marked = form.rebuilt;
                marked.set(true);
                form.set_vector_context(adapted.context.clone());
                form.set_exact_blockhash_height(height);
                note.set(Some(rebuilt_note(&adapted)));
            }
            Ok((_, None, _)) => {}
            Err(err) => error.set(Some(err)),
        }
    });
}

/// Build the transaction on screen again with the XMSS account `account`
/// signing with leaf `leaf`, the one the device that holds its key asked for
/// when it refused the leaf named (`wallet_flows::adapt::rebuild_for_leaf`).
/// `account` is the program's account the `Advance` lists; the note names
/// the wallet by its address, the account's system PDA. Only on the user's
/// press. Signatures made before are cleared, and the note says so. A
/// transaction loaded in its place meanwhile is left alone.
pub fn build_for_leaf(session: Session, account: Pubkey, leaf: u32) {
    let form = session.forms.sign;
    let (mut error, mut note, mut wire) = (form.error, form.note, form.wire);
    let Some(loaded) = form.wire.peek().clone() else {
        return;
    };
    let Some(job) = Job::start(session, form.rebuilding) else {
        return;
    };
    let known = form.vector.peek().clone();
    let tables = form.tables.peek().clone();
    let flow = form.flow.peek().unwrap_or_else(next_flow_id);
    error.set(None);
    spawn_app_task(async move {
        let result = async {
            let rpc = session.rpc().map_err(sentence)?;
            let tx = decode_on_sign(&loaded, &tables).map_err(sentence)?;
            wallet_flows::adapt::rebuild_for_leaf(rpc.as_ref(), &tx, &known, &account, leaf)
                .await
                .map_err(sentence)
        }
        .await;
        if !job.unchanged() {
            return;
        }
        match result {
            Ok(built) => {
                let cluster = session.cluster();
                TxLog {
                    flow,
                    wire: &built.wire,
                    cluster: Some(&cluster),
                }
                .log_transformed("xmss_leaf", &message_hex(&loaded));
                wire.set(Some(built.wire));
                form.set_vector_context(built.context);
                form.set_exact_blockhash_height(Some(built.last_valid_height));
                note.set(Some(
                    Phrase::text("Rebuilt for ")
                        .a(wallet_core::vector::system_pda(&account))
                        .t(format!(" with leaf {leaf} on a fresh blockhash. Earlier signatures were cleared.")),
                ));
            }
            Err(err) => error.set(Some(err)),
        }
    });
}

/// Hex SHA-256 of the message in `wire`, as the log's `message` field has it.
fn message_hex(wire: &[u8]) -> String {
    parse_wire(wire)
        .map(|view| hex::encode(sha256_bytes(&view.message)))
        .unwrap_or_default()
}

/// Rebuild the Squads approval on screen so it carries what its proposal
/// holds, the Squads clear signing program's checks, for a device that
/// cannot ask a node (`wallet_flows::proposal_checks`). `shown` is what the
/// screen shows the node said the proposal stores: what is carried has to be
/// that. Only on the user's press. Signatures made over the transaction
/// before are void, and the note says so. A transaction loaded in its place
/// meanwhile is left alone; a refusal is kept for this message, to show in
/// place of the offer.
pub fn add_checks_loaded(session: Session, shown: wallet_core::squads::VaultTransaction) {
    let form = session.forms.sign;
    let (mut note, mut wire) = (form.note, form.wire);
    let mut refused = form.checks_refused;
    let Some(loaded) = form.wire.peek().clone() else {
        return;
    };
    let Some(job) = Job::start(session, form.rebuilding) else {
        return;
    };
    refused.set(None);
    spawn_app_task(async move {
        let result = with_checks(session, &loaded, shown).await;
        if !job.unchanged() {
            return;
        }
        match result {
            Ok(with) => {
                wire.set(Some(with.wire.clone()));
                form.set_exact_blockhash_height(with.last_valid_height);
                // Rebuilt for a keyless member again: signing for it needs
                // what the rebuild read.
                if let Some(adapted) = &with.adapted {
                    let mut marked = form.rebuilt;
                    marked.set(true);
                    form.set_vector_context(adapted.context.clone());
                }
                note.set(Some(wallet_flows::proposal_checks::checks_note(&with)));
            }
            Err(why) => {
                let digest = parse_wire(&loaded)
                    .map(|view| sha256_bytes(&view.message))
                    .unwrap_or_default();
                refused.set(Some((digest, why)));
            }
        }
    });
}

/// Read the proposal again, hash each upgrade's buffer away from the window,
/// build, and log the change. A member voting through a keyless wallet is
/// rebuilt for it again, from the transaction as it was before its first
/// rebuild: a press of the user's either way.
async fn with_checks(
    session: Session,
    wire: &[u8],
    shown: wallet_core::squads::VaultTransaction,
) -> Result<wallet_flows::proposal_checks::WithChecks, String> {
    use wallet_flows::proposal_checks::{build_with_checks, read_for_checks, NOT_REBUILT};
    let rpc = session.rpc().map_err(sentence)?;
    let tables = session.forms.sign.tables.peek().clone();
    let tx = decode_on_sign(wire, &tables).map_err(sentence)?;
    let plan = read_for_checks(rpc.as_ref(), &tx, Some(&shown))
        .await
        .map_err(sentence)?;
    let rebuild = if plan.wrapped() {
        let plain = plan.plain_tx().map_err(sentence)?;
        let planned = session.plan_rebuild(&plain).map_err(sentence)?;
        Some(planned.ok_or_else(|| NOT_REBUILT.to_string())?)
    } else {
        None
    };
    let hashed = crate::rt::off_the_window(move || plan.hash()).await;
    let with = build_with_checks(
        rpc.as_ref(),
        hashed,
        wallet_core::squads::ClearSigningAccepts::DEPLOYED,
        rebuild.as_ref(),
    )
    .await
    .map_err(sentence)?;
    let flow = session.forms.sign.flow.peek().unwrap_or_else(next_flow_id);
    let cluster = session.cluster();
    TxLog {
        flow,
        wire: &with.wire,
        cluster: Some(&cluster),
    }
    .log_transformed("squads_checks", &hex::encode(sha256_bytes(&tx.message)));
    Ok(with)
}

/// What [`refresh_blockhash`] did besides moving to a new blockhash.
pub struct Refreshed {
    pub wire: Vec<u8>,
    /// One-time keys never used on chain, each with the key made here to
    /// take its place. The new key is kept and signs with this device's.
    pub replaced: Vec<(Pubkey, Pubkey)>,
    /// The height the new blockhash expires at.
    pub last_valid_height: u64,
}

/// Move `wire` onto the node's latest blockhash. Signatures over the
/// transaction are cleared, and an authorization inside it is left as it is.
/// The Sign form is not touched: by the time this answers, another transaction
/// may be on it.
///
/// A signature this device cannot make again blocks the move, with one
/// exception: a signer the chain has never seen is taken for a one-time key
/// (a new account, made by whoever built the transaction), and a key made
/// here takes its place. The result then has to simulate, or the move is
/// refused. The new key is kept, and signs with the rest of this device's.
pub async fn refresh_blockhash(session: Session, wire: &[u8]) -> Result<Refreshed, String> {
    let view = parse_wire(wire).map_err(sentence)?;
    let from_message = hex::encode(sha256_bytes(&view.message));
    let rpc = session.rpc().map_err(sentence)?;
    let local = session.local_signer_pubkeys();
    let tables = session.forms.sign.tables.peek().clone();
    let flow = session.forms.sign.flow.peek().unwrap_or_else(next_flow_id);
    let tx = decode_on_sign(wire, &tables).map_err(sentence)?;
    let created = accounts_created(Some(rpc.as_ref()), &tx, &local).await;
    let candidates = replaceable_signers(&tx, &local, &created);
    let one_time = one_time_signers(rpc.as_ref(), &candidates)
        .await
        .map_err(sentence)?;
    // An unsigned account the transaction creates that the node has seen is
    // left for whoever made it to sign.
    let signed_elsewhere = tx.signers.iter().filter(|slot| slot.valid);
    if let Some(signer) = signed_elsewhere
        .map(|slot| slot.pubkey)
        .find(|signer| candidates.contains(signer) && !one_time.contains(signer))
    {
        return Err(format!(
            "{signer} signed this transaction on another device and has been used on chain before, so its signature cannot be replaced here. Whoever made the transaction has to sign it again on a fresh blockhash."
        ));
    }
    let fresh: Vec<(Pubkey, KeypairSigner)> = one_time
        .into_iter()
        .map(|signer| (signer, KeypairSigner::new_random()))
        .collect();
    let (hash, last_valid_height) = rpc
        .get_latest_blockhash_with_height()
        .await
        .map_err(sentence)?;
    let swaps: Vec<(Pubkey, Pubkey)> = fresh
        .iter()
        .map(|(old, key)| (*old, key.pubkey()))
        .collect();
    let next = renew(wire, hash, &swaps).map_err(sentence)?;
    if !fresh.is_empty() {
        let renewed = decode_on_sign(&next, &tables).map_err(sentence)?;
        let simulation = wallet_flows::simulate::measure(rpc.as_ref(), &renewed)
            .await
            .map_err(sentence)?;
        if let Some(failure) = simulation.error {
            return Err(reshape_unsupported(&swaps, &failure));
        }
        session.keep_made_here(fresh.iter().map(|(old, key)| (*old, key)));
    }
    let cluster = session.cluster();
    TxLog {
        flow,
        wire: &next,
        cluster: Some(&cluster),
    }
    .log_transformed("refresh_blockhash", &from_message);
    Ok(Refreshed {
        wire: next,
        replaced: swaps,
        last_valid_height,
    })
}

/// Move the transaction on screen to a fresh blockhash, with nothing else to do:
/// one this device has nothing left to sign. Every other move happens on the
/// Sign press. One submitted meanwhile stays on screen as it was sent.
pub fn refresh_loaded(session: Session, busy: Signal<bool>) {
    let form = session.forms.sign;
    if form.is_sending() {
        return;
    }
    let mut error = form.error;
    let mut note = form.note;
    let mut stored = form.wire;
    let Some(wire) = form.wire.peek().clone() else {
        return;
    };
    let Some(job) = Job::start(session, busy) else {
        return;
    };
    error.set(None);
    spawn(async move {
        let refreshed = refresh_blockhash(session, &wire).await;
        if !job.unchanged() || form.submission.peek().is_some() {
            return;
        }
        match refreshed {
            Ok(Refreshed {
                wire,
                replaced,
                last_valid_height,
            }) => {
                stored.set(Some(wire));
                form.set_exact_blockhash_height(Some(last_valid_height));
                let mut text = Phrase::text("New blockhash. Signatures cleared.");
                for (old, new) in replaced {
                    text = text
                        .t(" Replaced one-time key ")
                        .a(old)
                        .t(" with ")
                        .a(new)
                        .t(", made on this device. The account is created at ")
                        .a(new)
                        .t(".");
                }
                note.set(Some(text));
            }
            Err(err) => error.set(Some(err)),
        }
    });
}

/// Take in every object of one transfer, in order: a transaction before the
/// note and signatures sent with it. In a transfer of several, a signature
/// the transaction on screen already holds is passed over: a transaction
/// sent with its own signatures carries each one twice.
pub fn accept_all(session: Session, objects: Vec<QrObject>, from: TxSource) {
    let bundled = objects.len() > 1;
    // A proof of a move goes with the account state of its account.
    let proof_of = |state: &AccountState| {
        objects.iter().find_map(|object| match object {
            QrObject::MoveProof(proof) if proof.account == state.account => Some(proof.clone()),
            _ => None,
        })
    };
    let has_state = |proof: &MoveProof| {
        objects.iter().any(
            |object| matches!(object, QrObject::AccountState(state) if state.account == proof.account),
        )
    };
    for object in objects.clone() {
        match &object {
            QrObject::Signature(signed) if bundled && holds_signature(session, signed) => continue,
            QrObject::AccountState(state) => {
                accept_state(session, state.clone(), proof_of(state));
                continue;
            }
            QrObject::MoveProof(proof) if has_state(proof) => continue,
            _ => {}
        }
        accept(session, object, from.clone());
    }
}

/// Take an account state the online device read, with the proof of the
/// move that left the account there when it was sent beside it. The key it
/// names may be any of the phrase's next 256, each made to compare: looked
/// for away from the window.
fn accept_state(session: Session, state: AccountState, proof: Option<MoveProof>) {
    let form = session.forms.sign;
    let (mut error, mut note, mut import) = (form.error, form.note, form.import);
    error.set(None);
    import.set(String::new());
    note.set(Some(
        "Looking for the key this account holds among its recovery phrase's keys…".into(),
    ));
    spawn(async move {
        let found = session.find_vector_key(&state).await;
        match session.adopt_account_state_found(state, found, proof) {
            Ok(adopted) => note.set(Some(adopted_text(&adopted).into())),
            Err(err) => {
                note.set(None);
                error.set(Some(err));
            }
        }
    });
}

/// What is said once an account state was taken.
pub fn adopted_text(adopted: &wallet_core::vector::Adopted) -> String {
    if let Some(why) = adopted.why {
        return crate::actions::wallets::taken_restored_text(
            &adopted.label,
            why,
            crate::actions::wallets::ProofFrom::Scanned,
        );
    }
    match adopted.index {
        Some(index) => format!(
            "Took the state of the account of {}. It holds key number {index} of its recovery phrase, which signs for it from now on.",
            adopted.label
        ),
        None => format!(
            "Took the state of the account of {}: its nonce and the leaves it has used.",
            adopted.label
        ),
    }
}

/// Whether the transaction on screen already carries `signed`.
fn holds_signature(session: Session, signed: &Signed) -> bool {
    let form = session.forms.sign;
    let tables = form.tables.peek().clone();
    let Some(tx) = form
        .wire
        .peek()
        .as_ref()
        .and_then(|wire| decode_on_sign(wire, &tables).ok())
    else {
        return false;
    };
    let known = form.vector.peek().clone();
    let ctx = AuthContext { vector: &known };
    wallet_core::signature_objects(&tx)
        .into_iter()
        .chain(authority_signature_objects(&tx))
        .chain(vector_signature_objects(&tx, &ctx))
        .any(|held| held.signed == *signed)
}

/// Whether this device is signing the transaction on screen. What it is about to
/// put there would replace a signature added meanwhile, so none is taken, and
/// that is said.
fn waits_for_signing(session: Session) -> bool {
    let form = session.forms.sign;
    let signing = *form.signing.peek();
    if signing {
        let mut error = form.error;
        error.set(Some(
            "Not added while this device signs. Add it once that is done.".into(),
        ));
    }
    signing
}

/// Take the signatures of `bytes` when it is the transaction on screen come
/// back, as another device shows it once it signed: the same message. What the
/// screen knows of it stays, with the request it answers and its place in a
/// batch. A slot signed here already keeps its signature, and one that does
/// not verify is left out. Answers whether it was that transaction.
fn add_signatures_of(session: Session, bytes: &[u8]) -> bool {
    let form = session.forms.sign;
    let (mut wire, mut import, mut note) = (form.wire, form.import, form.note);
    let Some(mut next) = form.wire.peek().clone() else {
        return false;
    };
    let (Ok(open), Ok(arrived)) = (parse_wire(&next), parse_wire(bytes)) else {
        return false;
    };
    if open.message != arrived.message {
        return false;
    }
    if waits_for_signing(session) {
        return true;
    }
    let mut added = Vec::new();
    for slot in 0..arrived.num_required_signatures {
        if open.slot_valid(slot) || !arrived.slot_valid(slot) {
            continue;
        }
        if let Ok(with) = copy_signature(&next, &arrived, slot) {
            next = with;
            added.push(arrived.static_keys[slot]);
        }
    }
    let Some((first, others)) = added.split_first() else {
        // Set all the same, so the inbox closes on what was read.
        wire.set(Some(next));
        import.set(String::new());
        note.set(Some("Already open. It brought no new signatures.".into()));
        return true;
    };
    let mut said = Phrase::default()
        .t(if others.is_empty() {
            "Added the signature of "
        } else {
            "Added the signatures of "
        })
        .a(*first);
    for other in others {
        said = said.t(", ").a(*other);
    }
    signatures_added(session, next, said.t("."));
    true
}

/// Put `next`, the transaction on screen with signatures from another device
/// added, in its place, and say `said`. The signature that completes a site's
/// transaction sends it back, however it arrived.
fn signatures_added(session: Session, next: Vec<u8>, mut said: Phrase) {
    let form = session.forms.sign;
    let (mut wire, mut import, mut note) = (form.wire, form.import, form.note);
    let known = form.vector.peek().clone();
    let ctx = AuthContext { vector: &known };
    let flow = form.flow.peek().unwrap_or_else(next_flow_id);
    let cluster = session.cluster();
    TxLog {
        flow,
        wire: &next,
        cluster: Some(&cluster),
    }
    .log_signed("imported");
    wire.set(Some(next.clone()));
    import.set(String::new());
    let tables = form.tables.peek().clone();
    let complete = decode_on_sign(&next, &tables).is_ok_and(|tx| {
        tx.signers.iter().all(|slot| slot.valid)
            && authority_slots_in(&tx, &ctx).iter().all(|slot| slot.signed)
    });
    let handed = if complete {
        return_to_browser(&session, &next)
    } else {
        HandBack::Nothing
    };
    if let Some(text) = handed.note() {
        said = said.t(format!(" {text}"));
    }
    note.set(Some(said));
}

/// Take in whatever arrived: a transaction replaces the one on screen, unless
/// it is that one with more signatures, and a signature or a context note is
/// added to it.
pub fn accept(session: Session, object: QrObject, from: TxSource) {
    let form = session.forms.sign;
    let mut error = form.error;
    let mut note = form.note;
    let mut import = form.import;
    error.set(None);
    match object {
        QrObject::Transaction(bytes) => {
            let format = match parse_wire(&bytes) {
                Ok(view) => view.format,
                Err(err) => {
                    error.set(Some(sentence(err)));
                    return;
                }
            };
            // A site's request is always one of its own.
            if !matches!(from, TxSource::Browser { .. }) && add_signatures_of(session, &bytes) {
                return;
            }
            if from == TxSource::Scanned && format == TxFormat::V2 {
                error.set(Some(
                    "Scanning v2 transactions is not supported yet. Paste it instead.".into(),
                ));
                return;
            }
            if from == TxSource::Scanned && !format.crosses_devices() {
                error.set(Some(
                    "Scanning legacy and v0 transactions is not supported. Paste them instead, or use a v1 QR."
                        .into(),
                ));
                return;
            }
            if format.is_v1_like() {
                form.load(SignLoad::new(bytes, from));
                return;
            }
            // Legacy and v0 take the same route as a browser request: signed
            // as is when only hot keys are missing, otherwise rewritten as v1.
            // A pasted or scanned one has no site to sign after this device.
            let site_signs = matches!(from, TxSource::Browser { .. });
            // The newest arrival wins, whichever is ready first.
            let mine = form.begin_replacing();
            spawn(async move {
                let source = source_name(&from);
                match prepare_request(
                    session,
                    bytes,
                    Some(ReceivedMeta {
                        source,
                        origin: None,
                        code: None,
                    }),
                    None,
                    site_signs,
                )
                .await
                {
                    Ok(prepared) if form.still_on_screen(mine) => {
                        let mut what = loaded_note(format, prepared.converted.as_ref());
                        if prepared.onto_nonce {
                            what = format!("{what} {ONTO_NONCE_NOTE}");
                        }
                        form.load(
                            SignLoad::new(prepared.wire, from)
                                .with_note(what)
                                .with_expiry(prepared.last_valid_height.map(BlockhashExpiry::exact))
                                .with_tables(prepared.tables)
                                .with_flow(prepared.flow),
                        );
                    }
                    Ok(_) => {}
                    Err(err) => form.report(mine, err),
                }
            });
        }
        QrObject::Signature(signed) => {
            let Some(current) = form.wire.peek().clone() else {
                error.set(Some(
                    "Load the transaction first, then the signatures for it.".into(),
                ));
                return;
            };
            if waits_for_signing(session) {
                return;
            }
            let known = form.vector.peek().clone();
            let ctx = AuthContext { vector: &known };
            match accept_signature_in(&current, &signed, &ctx) {
                Ok((next, used)) => {
                    let who = Pubkey::new_from_array(match signed {
                        Signed::Transaction { pubkey, .. } => pubkey,
                        Signed::Authorization { authority, .. } => authority,
                        Signed::AccountAuthorization { account, .. } => account,
                    });
                    let said = match used {
                        SignatureUse::Transaction => {
                            Phrase::default().t("Added the signature of ").a(who).t(".")
                        }
                        SignatureUse::Authorization { dropped: 0 } => Phrase::default()
                            .t("Added the authorization signed by ")
                            .a(who)
                            .t("."),
                        SignatureUse::Authorization { dropped } => Phrase::default()
                            .t("Added the authorization signed by ")
                            .a(who)
                            .t(format!(
                                ". That changed the transaction, so {dropped} signature(s) made over it earlier were removed and have to be made again."
                            )),
                    };
                    signatures_added(session, next, said);
                }
                Err(err) => error.set(Some(sentence(err))),
            }
        }
        QrObject::Context(context) => attach_context(session, context),
        QrObject::PublicKey { verifier, key } => match session.accept_next_public_key(verifier, key)
        {
            Ok(label) => {
                import.set(String::new());
                note.set(Some(
                    format!("Stored the next public key on {label}.").into(),
                ));
            }
            Err(err) => error.set(Some(sentence(err))),
        },
        QrObject::AccountState(state) => accept_state(session, state, None),
        QrObject::MoveProof(_) => error.set(Some(
            "This says which signature moved an account to its key, and is read only with the account state it was shown with. Scan or paste the two together, as the online device shows them."
                .into(),
        )),
        QrObject::KeyRotation(rotation) => {
            import.set(String::new());
            let mine = form.generation();
            spawn(async move {
                if let Err(err) = crate::actions::wallets::send_rotation(session, rotation).await {
                    form.report(mine, err);
                }
            });
        }
        QrObject::WalletKeys(_) => error.set(Some(
            "These are the keys of wallets on another device. Add them on Wallets: Add wallet, then From another device."
                .into(),
        )),
        QrObject::SeedKeys(_) => error.set(Some(
            "These are the keys of an account on another device. Add them on Wallets: Add wallet, then From another device."
                .into(),
        )),
    }
}

fn loaded_note(format: TxFormat, converted: Option<&Converted>) -> String {
    let name = if format == TxFormat::Legacy {
        "legacy"
    } else {
        "v0"
    };
    let Some(converted) = converted else {
        return format!("Loaded a {name} transaction. Only hot keys on this device sign it.");
    };
    let mut text = format!(
        "Rewritten from {name} to v1 so another device can read it. Blockhash and compute price unchanged. {}",
        converted.limit_from.describe(converted.cu_limit)
    );
    for (old, new) in &converted.replaced {
        text.push_str(&format!(
            " Replaced one-time key {old} with {new}, made on this device. The account is created at {new}."
        ));
    }
    if converted.voided > 0 {
        text.push_str(&format!(
            " {} signature(s) it held no longer apply.",
            converted.voided
        ));
    }
    text
}

/// Fetch the IDLs of `missing`, programs of the transaction on screen, and add
/// what came of it to its note.
pub fn fetch_idls(session: Session, missing: Vec<Pubkey>, fetching: Signal<bool>) {
    let mut note = session.forms.sign.note;
    let Some(job) = Job::start(session, fetching) else {
        return;
    };
    spawn(async move {
        let report = fetch_missing_idls(&session, &missing).await;
        if !job.still_asked() {
            return;
        }
        let mut extra = Vec::new();
        if !report.imported.is_empty() {
            extra.push(format!("Fetched {}.", report.imported.join(", ")));
        }
        match report.missing {
            0 => {}
            1 => extra.push("No on-chain IDL for 1 program.".into()),
            count => extra.push(format!("No on-chain IDL for {count} programs.")),
        }
        if let Some(err) = report.errors.first() {
            extra.push(err.clone());
        }
        if extra.is_empty() {
            return;
        }
        let line = extra.join(" ");
        // The screen can be left and opened again on the same
        // transaction, which asks again. Say it once.
        if note
            .peek()
            .as_ref()
            .is_some_and(|existing| existing.plain().contains(&line))
        {
            return;
        }
        let next = match note.peek().clone() {
            Some(existing) if !existing.0.is_empty() => existing.t(format!(" {line}")),
            _ => line.into(),
        };
        note.set(Some(next));
    });
}

/// Decode the wire on the Sign screen with its stored lookup tables.
pub fn decode_on_sign(wire: &[u8], tables: &LookupTables) -> Result<DecodedTx, DecodeError> {
    decode_transaction(wire, tables)
}

/// Ask the node what is stored behind `targets`. The answer is dropped if another
/// transaction is on screen, or another network in use, by the time it arrives.
/// A node that cannot be asked has said nothing, which leaves it to the user.
pub fn read_stored_behind(
    session: Session,
    targets: Vec<wallet_core::StoredTarget>,
    reading: Signal<bool>,
) {
    let form = session.forms.sign;
    let Some(job) = Job::start(session, reading) else {
        return;
    };
    spawn(async move {
        let found = match session.rpc() {
            Ok(rpc) => wallet_flows::squads::read_stored(rpc.as_ref(), &targets)
                .await
                .unwrap_or_default(),
            Err(_) => Default::default(),
        };
        if job.still_asked() {
            let mut behind = form.stored_behind;
            behind.set(Some(found));
        }
    });
}

pub fn attach_context(session: Session, context: TxContext) {
    let form = session.forms.sign;
    let mut error = form.error;
    let mut note = form.note;
    let mut stored = form.context;
    let mut checked = form.blind_checked;
    let mut import = form.import;
    let tables = form.tables.peek().clone();
    let tx = form
        .wire
        .peek()
        .as_ref()
        .and_then(|wire| decode_on_sign(wire, &tables).ok())
        .filter(|tx| wallet_core::context_is_for(&context, tx));
    let Some(tx) = tx else {
        error.set(Some(
            "This context note is for a different transaction.".into(),
        ));
        return;
    };
    // It may say something else of what the user said they had checked.
    checked.set(None);
    // A note's authorizations overlay what a rebuild already knew: the
    // nonces and leaf floors come from the note, the scheme from the
    // transaction's own verifier, which must agree with the rebuild and with
    // a wallet here.
    let mut known = form.vector.peek().clone();
    let wallets = session.wallets.peek().clone();
    let recorded = |account: &Pubkey| {
        wallets
            .summaries
            .iter()
            .filter(|wallet| {
                wallet
                    .contract
                    .as_ref()
                    .and_then(wallet_core::WalletKind::vector_account)
                    == Some(*account)
            })
            .find_map(|wallet| wallet.contract.as_ref()?.vector_settings())
            .map(|settings| settings.scheme)
    };
    if let Err(err) = overlay_note(&mut known, &tx, &context.authorizations, recorded) {
        error.set(Some(err.to_string()));
        return;
    }
    form.set_vector_context(known);
    stored.set(Some(context));
    import.set(String::new());
    note.set(Some("Context note attached.".into()));
}

/// Ask the node what `tx` would do. The answer is dropped if another
/// transaction is on screen, or another network in use, by the time it
/// arrives. A failure of a transaction a key made here signs in place of a
/// site's one-time key says that reshaping it is not supported.
///
/// The probe runs at the highest compute limit so a rebuild's earlier
/// estimate cannot cut it short, then both limits are written back from what
/// the node used, if the transaction on screen is still the very one asked
/// about: anything else, such as a signature added since, would be lost.
/// Authorization signatures stay on the wire. A signature over the transaction
/// itself is left alone: fitting would void it. Legacy and v0 are simulated as
/// they are.
pub fn start_simulation(session: Session, tx: DecodedTx) {
    let form = session.forms.sign;
    let mut state = form.simulation;
    let mut error = form.error;
    let mut wire_signal = form.wire;
    let replaced = form.made_here_in(&tx);
    let mut marked = form.simulated_for;
    let key = form.simulation_key(&tx.message);
    let asked = form.asked();
    marked.set(Some(key));

    let mut proposal = form.proposal_simulation;
    if !matches!(session.plan_adaptation(&tx), Ok(None)) {
        state.set(SimState::Waiting(
            "Simulation runs once the transaction is rebuilt for the wallet it asks to sign."
                .into(),
        ));
        proposal.set(SimState::Idle);
        return;
    }
    let known = form.vector.peek().clone();
    let ctx = AuthContext { vector: &known };
    if authority_slots_in(&tx, &ctx)
        .iter()
        .any(|slot| !slot.signed)
    {
        state.set(SimState::Waiting(
            "Simulation runs once the authorization is signed.".into(),
        ));
        proposal.set(SimState::Idle);
        return;
    }
    state.set(SimState::Running);
    start_proposal_simulation(session, &tx, asked);
    let rpc = session.rpc();
    // Only v1 and v2 state their limits in a header that fitting can
    // rewrite. Legacy and v0 are signed as they came, and a v0 wire needs
    // the tables the decoded transaction already holds, so they simulate as
    // they are.
    let current_wire = wire_signal
        .peek()
        .clone()
        .filter(|_| tx.format.is_v1_like());
    spawn(async move {
        let mut answer_for = key;
        let result = match (rpc, current_wire) {
            (Ok(rpc), Some(wire)) => {
                match wallet_flows::adapt::simulate_fitting(rpc.as_ref(), &wire).await {
                    Ok((fitted, simulation)) => {
                        let still_this_one =
                            form.still_asked(asked) && wire_signal.peek().as_ref() == Some(&wire);
                        if fitted != wire && still_this_one {
                            if let Ok(fitted_tx) = decode_v1_like_transaction(&fitted) {
                                answer_for = form.simulation_key(&fitted_tx.message);
                                marked.set(Some(answer_for));
                            }
                            wire_signal.set(Some(fitted));
                            // What this app made it fits as a matter of course.
                            // Anyone else's should hear what was changed in it.
                            let from_app = matches!(
                                *form.source.peek(),
                                Some(TxSource::Build { .. } | TxSource::Wallets | TxSource::Stake)
                            );
                            if !from_app {
                                const FITTED: &str =
                                    "Its compute limits were set from what it used in simulation.";
                                let said = match form.note.peek().clone() {
                                    Some(note) if !note.plain().is_empty() => {
                                        note.t(format!(" {FITTED}"))
                                    }
                                    _ => FITTED.into(),
                                };
                                let mut note = form.note;
                                note.set(Some(said));
                            }
                        }
                        Ok(simulation)
                    }
                    Err(err) => Err(err.to_string()),
                }
            }
            (Ok(rpc), None) => wallet_flows::simulate::simulate(rpc.as_ref(), &tx)
                .await
                .map_err(|err| err.to_string()),
            (Err(err), _) => Err(err.to_string()),
        };
        if *marked.peek() != Some(answer_for) {
            return;
        }
        if let (Ok(simulation), false) = (&result, replaced.is_empty()) {
            if let Some(failure) = &simulation.error {
                error.set(Some(reshape_unsupported(&replaced, failure)));
            }
        }
        state.set(match result {
            Ok(simulation) => SimState::Done(simulation),
            Err(err) => SimState::Failed(err),
        });
    });
}

/// Ask the node what the vault would do, for a transaction that stores one
/// Squads vault transaction and does not execute it
/// (`wallet_core::stored_for_later`): the stored instructions run as the
/// vault, the transaction's fee payer paying (`wallet_core::squads::VaultRun`).
/// Idle for any other transaction, and for one that stores more than one.
fn start_proposal_simulation(session: Session, tx: &DecodedTx, asked: Asked) {
    let form = session.forms.sign;
    let mut state = form.proposal_simulation;
    let stored = wallet_core::stored_for_later(tx);
    let (Some(fee_payer), [stored]) = (tx.fee_payer(), stored.as_slice()) else {
        state.set(SimState::Idle);
        return;
    };
    let run = match stored.run_now(fee_payer) {
        Ok(run) => run,
        Err(why) => {
            state.set(SimState::Waiting(why.to_string()));
            return;
        }
    };
    let rpc = match session.rpc() {
        Ok(rpc) => rpc,
        Err(err) => {
            state.set(SimState::Failed(err.to_string()));
            return;
        }
    };
    state.set(SimState::Running);
    spawn(async move {
        let result = wallet_flows::simulate::simulate_vault_run(rpc.as_ref(), &run).await;
        if form.still_asked(asked) {
            state.set(match result {
                Ok(simulation) => SimState::Done(simulation),
                Err(err) => SimState::Failed(err.to_string()),
            });
        }
    });
}

/// What became of a transaction this device finished signing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum HandBack {
    /// No site is waiting for it.
    Nothing,
    /// It went back to the site, with the rest of its batch when it had one.
    Returned { count: usize },
    /// The app is sending it for the site.
    Sending { count: usize },
    /// A site asked to have it sent, and it cannot be.
    Refused(String),
    /// It waits with its batch for the others, and transaction `next` of it
    /// is on screen now.
    Kept {
        signed: usize,
        of: usize,
        next: usize,
    },
}

impl HandBack {
    /// What to tell the user, after what signing said.
    pub fn note(&self) -> Option<String> {
        match self {
            Self::Nothing => None,
            Self::Sending { count: 1 } => Some("Sending it for the site.".into()),
            Self::Sending { count } => Some(format!("Sending all {count} for the site.")),
            Self::Refused(why) => Some(why.clone()),
            Self::Returned { count: 1 } => Some("Returned it to the browser.".into()),
            Self::Returned { count } => Some(format!("Returned all {count}.")),
            Self::Kept { signed, of, next } => Some(format!(
                "{signed} of {of} signed. Now on transaction {}.",
                next + 1
            )),
        }
    }
}

/// Give a signed transaction back to the site that asked for it, when its
/// request is still waiting. One of a batch is kept until every transaction
/// of the batch is signed, and the screen moves on to the next one; the last
/// sends them all.
pub fn return_to_browser(session: &Session, wire: &[u8]) -> HandBack {
    let form = session.forms.sign;
    let Some(TxSource::Browser { id, origin }) = form.source.peek().clone() else {
        return HandBack::Nothing;
    };
    if session.bridge.peek().get(&id).is_none() {
        return HandBack::Nothing;
    }
    let code = bridge_protocol::request_code(&id);
    let cluster = session.cluster();
    let batch = form.batch.peek().clone().filter(|batch| batch.id == id);
    let sends = session
        .bridge
        .peek()
        .get(&id)
        .is_some_and(|request| request.sends());
    let Some(mut batch) = batch else {
        let flow = form.flow.peek().unwrap_or_else(next_flow_id);
        if sends {
            return send_from_form(session, &id, &origin, vec![(wire.to_vec(), flow)]);
        }
        TxLog {
            flow,
            wire,
            cluster: Some(&cluster),
        }
        .log_returned(&origin, &code);
        if !session.bridge_answer(&id, BridgeAnswer::Signed(vec![wire.to_vec()])) {
            return HandBack::Nothing;
        }
        let mut marked = form.returned;
        marked.set(true);
        watch_site_send(session, origin, vec![(wire.to_vec(), flow)]);
        return HandBack::Returned { count: 1 };
    };

    let current = batch.current;
    if let Some(item) = batch.items.get_mut(current) {
        item.wire = wire.to_vec();
        item.vector = form.vector.peek().clone();
        item.expiry = *form.clock.expiry.peek();
        item.signed = true;
    }
    if let Some(next) = batch.next_unsigned() {
        let (signed, of) = (batch.signed(), batch.len());
        batch.current = next;
        form.load_batch(batch);
        return HandBack::Kept { signed, of, next };
    }
    if sends {
        let items: Vec<(Vec<u8>, u64)> = batch
            .items
            .iter()
            .map(|item| (item.wire.clone(), item.flow))
            .collect();
        return send_from_form(session, &id, &origin, items);
    }
    for item in &batch.items {
        TxLog {
            flow: item.flow,
            wire: &item.wire,
            cluster: Some(&cluster),
        }
        .log_returned(&origin, &code);
    }
    let wires: Vec<Vec<u8>> = batch.items.iter().map(|item| item.wire.clone()).collect();
    let returned: Vec<(Vec<u8>, u64)> = batch
        .items
        .iter()
        .map(|item| (item.wire.clone(), item.flow))
        .collect();
    let count = wires.len();
    let mut kept = form.batch;
    kept.set(Some(batch));
    if !session.bridge_answer(&id, BridgeAnswer::Signed(wires)) {
        return HandBack::Nothing;
    }
    let mut marked = form.returned;
    marked.set(true);
    watch_site_send(session, origin, returned);
    HandBack::Returned { count }
}

/// Send what the Sign screen finished, for the site that asked. A toast
/// follows each from here, so the screen is done with it.
fn send_from_form(
    session: &Session,
    id: &str,
    origin: &str,
    items: Vec<(Vec<u8>, u64)>,
) -> HandBack {
    let count = items.len();
    match super::site_send::send_for_site(session, id, origin, items) {
        Ok(()) => {
            session.forms.sign.clear();
            HandBack::Sending { count }
        }
        Err(why) => HandBack::Refused(why),
    }
}

/// The site at `origin` has the transactions in `returned`, each with its
/// flow, and may send them itself. Submit waits for each while the node is
/// watched for it, and stays off for one that landed.
fn watch_site_send(session: &Session, origin: String, returned: Vec<(Vec<u8>, u64)>) {
    let Ok(rpc) = session.rpc() else {
        return;
    };
    let form = session.forms.sign;
    let signatures: Vec<_> = returned
        .iter()
        .filter_map(|(wire, _)| parse_wire(wire).ok()?.signature())
        .collect();
    if signatures.is_empty() {
        return;
    }
    for signature in &signatures {
        form.set_site_send(*signature, SiteSend::Watching);
    }
    let cluster = session.cluster();
    let watch = session
        .submitter()
        .watch_site_send(rpc, returned, &origin, &cluster);
    // In the app's scope: the answer is kept when the screen has closed.
    crate::actions::spawn_app_task(async move {
        let landed = watch.await;
        for signature in signatures {
            let landed = landed
                .iter()
                .any(|(other, landed)| *other == signature && *landed);
            let send = if landed {
                SiteSend::Landed
            } else {
                SiteSend::NotSent
            };
            form.set_site_send(signature, send);
        }
    });
}

/// Take the batch transaction on screen as it is, with nothing for this
/// device to sign in it, and go on to the next.
pub fn keep_batch_item(session: Session) {
    let form = session.forms.sign;
    let Some(wire) = form.wire.peek().clone() else {
        return;
    };
    let handed = return_to_browser(&session, &wire);
    let mut error = form.error;
    let mut note = form.note;
    match handed.note() {
        Some(text) => note.set(Some(text.into())),
        None => error.set(Some("The site stopped waiting for this request.".into())),
    }
}

/// What a press of Sign goes by, on Review and Sign or in a site's
/// request: the Vector accounts as [`read_known`] reads them, and, when the
/// node answered and the vault is open, each move to a next key made here
/// taken first ([`crate::actions::wallets::take_moves_before_signing`]).
pub struct ReadForSigning {
    pub known: Vec<wallet_core::relay::VectorContext>,
    /// The node answered: `known` is the chain's, not what was told.
    pub current: bool,
    /// Keys a move was taken to as a restored copy's, with why.
    pub taken_restored: Vec<crate::actions::wallets::TakenRestored>,
}

/// [`ReadForSigning`] for `wire`, over what `told` says.
pub async fn read_for_signing(
    session: Session,
    rpc: Option<&dyn wallet_core::SolanaRpc>,
    wire: &[u8],
    told: Vec<wallet_core::relay::VectorContext>,
) -> ReadForSigning {
    let (known, current) = read_known(rpc, wire, told).await;
    let vault_open = !session.is_initialized() || session.is_unlocked();
    let taken_restored = if current && vault_open {
        crate::actions::wallets::take_moves_before_signing(session, &known).await
    } else {
        Vec::new()
    };
    ReadForSigning {
        known,
        current,
        taken_restored,
    }
}

impl ReadForSigning {
    /// What to say when signing refused with `err`. A key just taken as a
    /// restored copy is refused as restored, and the reason it was taken so
    /// is the one to give, not that a lost copy may have signed.
    pub fn refusal(&self, err: String) -> String {
        if self.taken_restored.is_empty() {
            return err;
        }
        let said: Vec<&str> = self
            .taken_restored
            .iter()
            .map(|taken| taken.said.as_str())
            .collect();
        let restated = self.taken_restored.iter().any(|taken| {
            [true, false].into_iter().any(|read_here| {
                wallet_core::vector::LeafError::RestoredMustRotate {
                    label: taken.label.clone(),
                    read_here,
                }
                .to_string()
                    == err
            })
        });
        if restated {
            format!("{} Nothing was signed.", said.join(" "))
        } else {
            format!("{} {err}", said.join(" "))
        }
    }
}

/// The Vector accounts `wire` acts as, as `rpc` has them now, over what
/// `told` (a rebuild, or a context note) says, and whether the node
/// answered. Without a node, or when it cannot answer, what `told` says.
/// Signing goes by this: an account the chain says was moved or is still
/// being created is refused before any key signs or records a leaf.
pub async fn read_known(
    rpc: Option<&dyn wallet_core::SolanaRpc>,
    wire: &[u8],
    told: Vec<wallet_core::relay::VectorContext>,
) -> (Vec<wallet_core::relay::VectorContext>, bool) {
    match (rpc, decode_v1_like_transaction(wire)) {
        (Some(rpc), Ok(tx)) => match wallet_flows::vector::read_context(rpc, &tx, &told).await {
            Ok(read) => (read, true),
            Err(_) => (told, false),
        },
        _ => (told, false),
    }
}

/// Sign what is loaded with this device's keys, once the vault is unlocked. The
/// press was for what is on screen now, so nothing is signed if that has changed
/// by then. When every signature left is a device's (a hardware wallet, the
/// phone's Seed Vault), the vault stays locked: none of its keys would sign,
/// and the device asks the user itself.
pub fn sign_loaded(session: Session, busy: Signal<bool>, blockhash: BlockhashOnSign) {
    if session.is_initialized() && !session.is_unlocked() && needs_vault_keys(session) {
        let form = session.forms.sign;
        let asked = form.asked();
        session.when_unlocked("Unlock the vault to sign with its keys.", move || {
            if form.still_asked(asked) {
                sign_unlocked(session, busy, blockhash);
            }
        });
        return;
    }
    sign_unlocked(session, busy, blockhash);
}

/// Whether signing what is on screen needs the vault open: a key it holds,
/// or a Vector key kept here, signs or authorizes. False only when devices of
/// this vault sign and nothing else of this device does.
fn needs_vault_keys(session: Session) -> bool {
    let form = session.forms.sign;
    let Some(wire) = form.wire.peek().clone() else {
        return true;
    };
    let tables = form.tables.peek().clone();
    let Ok(tx) = decode_on_sign(&wire, &tables) else {
        return true;
    };
    let devices = session.local_device_keys();
    if devices.is_empty() {
        return true;
    }
    let keys = session.local_signer_pubkeys();
    let vector = session.local_vector_accounts();
    let known = form.vector.peek().clone();
    let local = LocalKeys {
        keys: &keys,
        vector: &vector,
        devices: &devices,
    };
    signing_status_in(&tx, &local, &AuthContext { vector: &known }).needs_vault()
}

/// Sign what is on screen. If another transaction has taken its place by the
/// time the signatures exist, they are not used: nothing goes to the screen, and
/// nothing to a site, since the request a site is told about is the one on screen.
///
/// The press that signs the transaction and leaves nothing missing submits it
/// straight away, online ([`submits_on_sign`]). A site's goes back to the site
/// instead, which sends it, or has this app send it, as it asked.
///
/// Leaving the screen stops none of it: a hash-based key may have spent a leaf
/// by then, and what the press made is there on the way back.
fn sign_unlocked(mut session: Session, busy: Signal<bool>, blockhash: BlockhashOnSign) {
    let form = session.forms.sign;
    if form.is_sending() {
        return;
    }
    let mut error = form.error;
    let mut note = form.note;
    let mut stored = form.wire;
    let Some(loaded) = form.wire.peek().clone() else {
        return;
    };
    let Some(job) = Job::start(session, busy) else {
        return;
    };
    error.set(None);
    // Without a network, the transaction is signed on the blockhash it has.
    let rpc = session.rpc().ok();
    let told = form.vector.peek().clone();
    let tables = form.tables.peek().clone();
    let flow = form.flow.peek().unwrap_or_else(next_flow_id);
    let from_site = matches!(*form.source.peek(), Some(TxSource::Browser { .. }));
    spawn_app_task(async move {
        // The move is kept only with the signatures made on it, so a
        // simulation started in between cannot write over them.
        let mut moved = None;
        let wire = match blockhash {
            BlockhashOnSign::Keep => loaded,
            _ => match refresh_blockhash(session, &loaded).await {
                Ok(refreshed) => {
                    let cleared = decode_on_sign(&loaded, &tables)
                        .map(|tx| tx.signers.iter().filter(|slot| slot.valid).count())
                        .unwrap_or(0);
                    moved = Some((refreshed.replaced, cleared, refreshed.last_valid_height));
                    refreshed.wire
                }
                Err(err) if blockhash == BlockhashOnSign::Required => {
                    job.report(err);
                    return;
                }
                Err(_) => loaded,
            },
        };
        // Online, what a hash-based key signs is recorded against the
        // accounts as the chain has them now, not as a note said.
        // A move to the next key made here that landed is taken as the
        // Wallets line takes it, before keys are chosen.
        let read = read_for_signing(session, rpc.as_deref(), &wire, told).await;
        let known_is_current = read.current;
        let known = read.known.clone();
        // Before a hash-based key spends a leaf on what is no longer on screen.
        if !job.still_asked() {
            return;
        }
        let signers = session.local_signers_for(&wire);
        let typed = session.typed_signers_for(&wire);
        let signers: Vec<&dyn WalletSigner> = signers
            .iter()
            .map(|signer| signer as &dyn WalletSigner)
            .chain(typed.iter().map(|signer| signer as &dyn WalletSigner))
            .collect();
        let floors = if known_is_current {
            FloorsFrom::Chain
        } else {
            FloorsFrom::Note
        };
        // Locked, only devices sign (`needs_vault_keys`): no Vector key is
        // asked, and the vault is not read for one.
        let vault_open = !session.is_initialized() || session.is_unlocked();
        let vector_keys = if vault_open {
            match session.vector_keys_for_sign(&wire, &signers, &known, floors) {
                Ok(keys) => keys,
                Err(err) => {
                    job.report(sentence(read.refusal(err.to_string())));
                    return;
                }
            }
        } else {
            Vec::new()
        };
        let mut cache = session.xmss_retries.peek().clone();
        let mut vector = VectorSigning {
            keys: &vector_keys,
            known: &known,
            cache: Some(&mut cache),
            known_is_current,
        };
        let node = rpc.as_deref();
        let devices = session.local_device_keys();
        // Only keys on a device are left to sign: no vault key signs, so
        // nothing is signed before the device is asked.
        // An authorization a device signs holds the transaction for the
        // next press, so the vault's keys sign this one only if they
        // authorize too.
        let hot_signs = decode_on_sign(&wire, &tables).is_ok_and(|tx| {
            let keys: Vec<Pubkey> = signers.iter().map(|signer| signer.pubkey()).collect();
            let held: Vec<Pubkey> = vector_keys.iter().map(|key| key.account).collect();
            let local = LocalKeys {
                keys: &keys,
                vector: &held,
                devices: &devices,
            };
            let status = signing_status_in(&tx, &local, &AuthContext { vector: &known });
            let device_authorizes = !device_authorities(&tx, &known, &devices).is_empty();
            status.authorizations_here() > 0 || (!device_authorizes && status.signable > 0)
        });
        let signed = if hot_signs || devices.is_empty() {
            wallet_flows::sign::sign_with(node, &wire, &signers, &mut vector).await
        } else {
            Ok(device_only(session, &wire, &tables, &known, &devices, moved.is_some()).await)
        };
        match signed {
            Ok(mut done) => {
                session.xmss_retries.set(cache);
                done.refreshed |= moved.is_some();
                let hot_signatures = done.signatures;
                // Then the keys on hardware wallets, one after another, unless
                // an authorization signed now holds the transaction back.
                let mut device_error = None;
                // The authorities whose keys are on a device, when no vault
                // key authorized on this press.
                if done.authorizations == 0 && job.still_asked() {
                    match authorize_on_devices(session, &done.wire, &tables, &known, &devices).await
                    {
                        Ok((wire, count)) if count > 0 => {
                            done.wire = wire;
                            done.authorizations += count;
                            let tx = decode_on_sign(&done.wire, &tables).ok();
                            let ctx = AuthContext { vector: &known };
                            done.authorized = tx.as_ref().is_some_and(|tx| {
                                authority_slots_in(tx, &ctx).iter().all(|slot| slot.signed)
                            });
                            // The transaction is signed on the next press, once
                            // it has been simulated with the authorization in.
                            done.transaction_next = tx
                                .as_ref()
                                .is_some_and(|tx| tx.signers.iter().any(|slot| !slot.valid));
                        }
                        Ok(_) => {}
                        Err(why) => device_error = Some(why),
                    }
                }
                if !done.transaction_next && device_error.is_none() && job.still_asked() {
                    match sign_on_devices(session, &done.wire, &tables, &known, &devices).await {
                        Ok((wire, count)) => {
                            done.wire = wire;
                            done.signatures += count;
                        }
                        Err(why) => device_error = Some(why),
                    }
                }
                let cluster = session.cluster();
                let by = if done.signatures > hot_signatures {
                    "hardware wallet"
                } else if done.authorizations > 0 && done.signatures == 0 {
                    "Vector key"
                } else {
                    "hot key"
                };
                TxLog {
                    flow,
                    wire: &done.wire,
                    cluster: Some(&cluster),
                }
                .log_signed(by);
                if !job.still_asked() {
                    tracing::info!(
                        target: "airlock::tx",
                        flow,
                        "signed, but another transaction or network is in use: not used"
                    );
                    return;
                }
                // Nothing was signed: the device said no, or was not ready.
                if let Some(why) = device_error
                    .as_ref()
                    .filter(|_| done.signatures == 0 && done.authorizations == 0)
                {
                    // Closed by the user: nothing to say.
                    if why != crate::actions::device::CANCELLED {
                        job.report(why.clone());
                    }
                    return;
                }
                let mut text = done.note();
                if let Some(why) = device_error {
                    text.push_str(&format!(" The hardware wallet did not sign: {why}"));
                }
                let moved_to = moved.as_ref().map(|(_, _, height)| *height);
                if let Some(height) = done.last_valid_height.or(moved_to) {
                    form.set_exact_blockhash_height(Some(height));
                }
                let mut phrase = Phrase::text(text);
                if let Some((replaced, cleared, _)) = moved {
                    if cleared > 0 {
                        phrase = phrase.t(format!(
                            " {cleared} signature(s) made on the old blockhash were cleared and have to be made again."
                        ));
                    }
                    for (old, new) in replaced {
                        phrase = phrase
                            .t(" Replaced one-time key ")
                            .a(old)
                            .t(" with ")
                            .a(new)
                            .t(", made on this device. The account is created at ")
                            .a(new)
                            .t(".");
                    }
                }
                let finished = done.authorized && !done.transaction_next;
                let complete = finished
                    && decode_on_sign(&done.wire, &tables)
                        .is_ok_and(|tx| tx.signers.iter().all(|slot| slot.valid));
                let submit = submits_on_sign(SignedFacts {
                    online: rpc.is_some(),
                    from_site,
                    signed_transaction: done.signatures > 0,
                    complete,
                });
                stored.set(Some(done.wire.clone()));
                // The site gets it back once this device has nothing left
                // to sign: not between the authorization and the transaction.
                let handed = if finished {
                    return_to_browser(&session, &done.wire)
                } else {
                    HandBack::Nothing
                };
                match handed {
                    // The next transaction of the batch is on screen, with
                    // its own note. What signing said is about the last one.
                    HandBack::Kept { .. } => {
                        let mut next = Phrase::text(handed.note().unwrap_or_default());
                        if let Some(own) = note.peek().clone() {
                            next = next.t(" ");
                            next.0.extend(own.0);
                        }
                        note.set(Some(next));
                    }
                    _ => {
                        if let Some(text) = handed.note() {
                            phrase = if phrase.plain().is_empty() {
                                Phrase::text(text)
                            } else {
                                phrase.t(format!(" {text}"))
                            };
                        }
                        note.set(Some(phrase));
                    }
                }
                if submit {
                    // Submit takes `busy` from here, and says how it goes.
                    drop(job);
                    submit_loaded(session, busy);
                }
            }
            Err(err) => job.report(sentence(err)),
        }
    });
}

/// What a press that only keys on a device sign starts from: nothing signed
/// yet, on a fresh blockhash when this app relays it and nobody has signed.
async fn device_only(
    session: Session,
    wire: &[u8],
    tables: &LookupTables,
    known: &[VectorContext],
    devices: &[(Pubkey, HardwareVendor)],
    moved: bool,
) -> SignedTx {
    let mut wire = wire.to_vec();
    let mut refreshed = false;
    let mut last_valid_height = None;
    let keys: Vec<Pubkey> = devices.iter().map(|(key, _)| *key).collect();
    let relayed = decode_on_sign(&wire, tables)
        .is_ok_and(|tx| wallet_flows::sign::wants_fresh_blockhash(&tx, &keys));
    if relayed && !moved {
        if let Ok(fresh) = refresh_blockhash(session, &wire).await {
            refreshed = fresh.wire != wire;
            last_valid_height = Some(fresh.last_valid_height);
            wire = fresh.wire;
        }
    }
    let authorized = decode_on_sign(&wire, tables).is_ok_and(|tx| {
        !tx.format.is_v1_like()
            || authority_slots_in(&tx, &AuthContext { vector: known })
                .iter()
                .all(|slot| slot.signed)
    });
    SignedTx {
        wire,
        authorizations: 0,
        signatures: 0,
        dropped: 0,
        refreshed,
        last_valid_height,
        authorized,
        transaction_next: false,
    }
}

/// Sign `wire` with each key a hardware wallet of this vault holds for it,
/// fee payer first, through the device dialog. Answers the wire with their
/// signatures in, and how many there are.
pub async fn sign_on_devices(
    session: Session,
    wire: &[u8],
    tables: &LookupTables,
    known: &[VectorContext],
    devices: &[(Pubkey, HardwareVendor)],
) -> Result<(Vec<u8>, usize), String> {
    let Ok(tx) = decode_on_sign(wire, tables) else {
        return Ok((wire.to_vec(), 0));
    };
    let accounts = device_lines(&tx, known, devices);
    if accounts.is_empty() {
        return Ok((wire.to_vec(), 0));
    }
    let signed =
        crate::actions::device::sign_message_bytes(session, &accounts, &tx.message).await?;
    let mut wire = wire.to_vec();
    for (account, signature) in &signed {
        wire = wallet_core::insert_signature(&wire, account, signature).map_err(sentence)?;
    }
    Ok((wire, signed.len()))
}

/// Sign each authorization whose authority's key is on a hardware wallet of
/// this vault, through the device dialog. A device signs it as a v1
/// message, blind. Answers the wire with the signatures in, and how many.
pub async fn authorize_on_devices(
    session: Session,
    wire: &[u8],
    tables: &LookupTables,
    known: &[VectorContext],
    devices: &[(Pubkey, HardwareVendor)],
) -> Result<(Vec<u8>, usize), String> {
    let Ok(tx) = decode_on_sign(wire, tables) else {
        return Ok((wire.to_vec(), 0));
    };
    let authorities = device_authorities(&tx, known, devices);
    let mut wire = wire.to_vec();
    let total = authorities.len();
    for (at, authority) in authorities.iter().enumerate() {
        let tx = decode_on_sign(&wire, tables).map_err(sentence)?;
        let Some(bytes) = wallet_core::relay::authorization_to_sign(&tx, authority) else {
            continue;
        };
        let signature = crate::actions::device::sign_authorization(
            session,
            *authority,
            &bytes,
            (total > 1).then_some((at + 1, total)),
        )
        .await?;
        let ctx = AuthContext { vector: known };
        wire =
            wallet_core::relay::insert_authority_signature_in(&wire, authority, &signature, &ctx)
                .map_err(sentence)?
                .wire;
    }
    Ok((wire, total))
}

/// The programmatic signers' authorities a hardware wallet of this vault
/// holds and that have not signed their authorization.
pub fn device_authorities(
    tx: &DecodedTx,
    known: &[VectorContext],
    devices: &[(Pubkey, HardwareVendor)],
) -> Vec<Pubkey> {
    let local = LocalKeys {
        keys: &[],
        vector: &[],
        devices,
    };
    signing_status_in(tx, &local, &AuthContext { vector: known })
        .lines
        .iter()
        .filter(|line| line.state == SignerState::Device)
        .filter_map(|line| match line.key {
            wallet_core::SignerKey::Authority(wallet_core::relay::AuthorityId::Ed25519(key)) => {
                Some(key)
            }
            _ => None,
        })
        .collect()
}

/// The transaction's signers a hardware wallet of this vault holds and that
/// have not signed, in the transaction's order, fee payer first.
pub fn device_lines(
    tx: &DecodedTx,
    known: &[VectorContext],
    devices: &[(Pubkey, HardwareVendor)],
) -> Vec<Pubkey> {
    let local = LocalKeys {
        keys: &[],
        vector: &[],
        devices,
    };
    signing_status_in(tx, &local, &AuthContext { vector: known })
        .lines
        .iter()
        .filter(|line| {
            line.state == SignerState::Device
                && matches!(line.role, SignerRole::FeePayer | SignerRole::Signer)
        })
        .map(|line| line.key.shown_as())
        .collect()
}

/// Send what is on screen. The toast follows it from then on, whatever the screen
/// does. The screen says what became of it ([`Submission`]) and keeps the
/// transaction until the user moves on: to History, to a clear screen, or
/// back to it when it did not land. That is said even when the screen was left
/// meanwhile. One already on its way is not sent again.
pub fn submit_loaded(session: Session, busy: Signal<bool>) {
    let form = session.forms.sign;
    if form.is_sending() {
        return;
    }
    let mut error = form.error;
    let mut last = form.last_signature;
    let mut submission = form.submission;
    let Some(wire) = form.wire.peek().clone() else {
        return;
    };
    // The site that has it back may be sending it, or has.
    if matches!(
        form.site_send(&wire),
        Some(SiteSend::Watching | SiteSend::Landed)
    ) {
        return;
    }
    let Some(job) = Job::start(session, busy) else {
        return;
    };
    let flow = form.flow.peek().unwrap_or_else(next_flow_id);
    let cluster = session.cluster();
    let last_valid_height = form
        .clock
        .expiry
        .peek()
        .as_ref()
        .map(|expiry| expiry.last_valid_height);
    error.set(None);
    submission.set(Some(Submission::Sending));
    let rpc = session.rpc();
    let submitter = session.submitter();
    let built = form.vector.peek().clone();
    spawn_app_task(async move {
        // A Vector account moved since the transaction was built: a device
        // that signed it with no node could not tell, and it cannot land.
        if let (Ok(rpc), Ok(tx)) = (&rpc, decode_v1_like_transaction(&wire)) {
            if let Err(moved) =
                wallet_flows::vector::refuse_moved_signers(rpc.as_ref(), &tx, &built).await
            {
                if job.still_on_screen() {
                    submission.set(Some(Submission::Refused(moved)));
                }
                return;
            }
        }
        let submitted = match rpc {
            Ok(rpc) => {
                submitter
                    .submit(rpc, &wire, flow, "Sign", &cluster, last_valid_height)
                    .await
            }
            Err(err) => Err(SendFailure::Failed(err.to_string())),
        };
        if !job.still_on_screen() {
            return;
        }
        match submitted {
            // Its notice follows the transaction from here, and the screen
            // with it.
            Ok(signature) => {
                last.set(Some(signature.to_string()));
                submission.set(Some(Submission::Sent(signature)));
            }
            // It may still land, and its notice will say. If the node never
            // got it, sending it again is how to send it.
            Err(SendFailure::Unknown { signature, .. }) => {
                submission.set(Some(Submission::Sent(signature)));
            }
            Err(err) => {
                submission.set(Some(Submission::Refused(sentence(err))));
            }
        }
    });
}
