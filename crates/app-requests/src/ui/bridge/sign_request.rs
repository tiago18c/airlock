//! A site asking for a signature: one transaction, or a batch of several
//! that goes back whole.

use super::prepared::{use_prepared_request, Prepared, PreparedRequest, ReadyWire, SignWire};
use app_ui_kit::actions::site_send::send_for_site;
use app_ui_kit::state::forms::{BatchItem, BlockhashClock, BrowserBatch, SignLoad};
use wallet_flows::offer::can_go_out;

use super::*;

#[component]
pub(in crate::ui) fn SignRequest(current: BridgePrompt, on_close: EventHandler<()>) -> Element {
    let session = use_context::<Session>();
    let prep = use_prepared_request(session, current.clone(), 0);
    let countdown_label = prep.countdown_label;
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    // Review would replace signatures on Sign: said once, then it goes on.
    let mut replacing = use_signal(|| false);

    let reject_id = current.id.clone();
    let review_id = current.id.clone();
    let sign_id = current.id.clone();
    let origin = current.origin.clone();
    let origin_for_sign = origin.clone();
    // The paid-here offer, when the user switched to it. Logged as a
    // transform only once Review or Sign actually uses it.
    let taken_for_review = prep.offered.clone().filter(|_| prep.replaced_payer);
    let taken_for_sign = taken_for_review.clone();
    let site_signs = prep.site_signs.clone();
    let for_review = prep.for_review.clone();
    let for_sign = prep.for_sign.clone();
    let clock = prep.clock;
    let replaced_payer = prep.replaced_payer;
    let sends = current.sends;
    let left_for_site = !can_go_out(sends, prep.site_signs.len());
    let waits = send_waits_for_network(session, &current);
    let can_sign = prep.can_sign && !left_for_site && !waits;
    let armed = use_armed(can_sign);
    let title = if sends {
        "Sign and send a transaction"
    } else {
        "Sign a transaction"
    };
    let label = sign_label(&current, None, prep.on_device);
    let sign_title = if prep.cautious_sign {
        CAUTIOUS_SIGN
    } else if prep.can_sign {
        ""
    } else {
        "Sign it in Review and Sign."
    };

    rsx! {
        BlockhashCountdown {
            clock: prep.clock,
            lifetime: prep.lifetime,
            expired: prep.clock_expired,
            label: countdown_label,
        }
        RequestHead { current: current.clone(), title: title.to_string(), on_close }
        div { class: "request-body",
            ChainNotice { current: current.clone() }
            if left_for_site {
                p { class: "warn",
                    "This site has not signed its part of this transaction, so Airlock cannot send it."
                }
            }
            if let Some(account) = prep.account {
                div { class: "chip-row",
                    span { class: "muted", "asked of" }
                    Address { pubkey: account }
                }
            }
            if prep.original.is_none() {
                p { class: "warn", "{current.detail}" }
            } else if prep.locked {
                LockedNotice {}
            } else {
                SimulatedDeltas { from: prep.simulation, {prepared_body(&prep)} }
            }
            if replacing() {
                p { class: "warn", role: "alert", "{REPLACES_SIGNED}" }
            }
            if let Some(text) = error() {
                p { class: "error", role: "alert", "{text}" }
            }
        }
        div { class: "btn-row",
            button {
                onclick: move |_| {
                    session.bridge_answer(&reject_id, BridgeAnswer::Rejected);
                },
                "Reject"
            }
            button {
                class: review_class(prep.can_sign, prep.cautious_sign),
                disabled: !prep.can_review,
                onclick: move |_| {
                    if !replacing() && session.forms.sign.holds_signed_work() {
                        replacing.set(true);
                        return;
                    }
                    let Some(ReadyWire { wire, adapted, tables, flow, onto_nonce, .. }) = for_review.clone() else {
                        return;
                    };
                    if let Some(paid) = &taken_for_review {
                        paid.log_taken(session);
                    }
                    let expiry = *clock.expiry.peek();
                    let vector = adapted
                        .as_ref()
                        .map(|adapted| adapted.context.clone())
                        .unwrap_or_default();
                    session.open_in_sign(
                        SignLoad::new(wire, TxSource::Browser {
                            id: review_id.clone(),
                            origin: origin.clone(),
                        })
                        // The request toast names the site. Say only what
                        // changed on the way here.
                        .with_note(review_note(adapted.is_some(), replaced_payer, onto_nonce))
                        .with_expiry(expiry)
                        .with_tables(tables)
                        .with_vector(vector)
                        .with_flow(flow),
                    );
                    on_close.call(());
                },
                if replacing() { "Review anyway" } else { "Review" }
            }
            button {
                class: sign_class(can_sign, prep.cautious_sign),
                disabled: !armed || busy(),
                title: sign_title,
                onclick: move |_| {
                    if *busy.peek() {
                        return;
                    }
                    let Some(sign) = for_sign.clone() else {
                        return;
                    };
                    error.set(None);
                    busy.set(true);
                    let (site_signs, taken_for_sign) = (site_signs.clone(), taken_for_sign.clone());
                    let (sign_id, origin_for_sign) = (sign_id.clone(), origin_for_sign.clone());
                    spawn(async move {
                        match sign_for_site(session, &sign, &site_signs).await {
                            Ok(wire) if sends => {
                                if let Some(paid) = &taken_for_sign {
                                    paid.log_taken(session);
                                }
                                let items = vec![(wire, sign.flow)];
                                if let Err(why) = send_for_site(&session, &sign_id, &origin_for_sign, items) {
                                    error.set(Some(why));
                                }
                            }
                            Ok(wire) => {
                                if let Some(paid) = &taken_for_sign {
                                    paid.log_taken(session);
                                }
                                log_returned(session, sign.flow, &wire, &origin_for_sign, &sign_id);
                                if !session.bridge_answer(&sign_id, BridgeAnswer::Signed(vec![wire])) {
                                    error.set(Some("The site stopped waiting for this request.".into()));
                                }
                            }
                            Err(err) if err == app_ui_kit::actions::device::CANCELLED => {}
                            Err(err) => error.set(Some(err)),
                        }
                        busy.set(false);
                    });
                },
                "{label}"
            }
        }
    }
}

/// What the node said it would do.
#[component]
fn ModalSimulation(simulation: Signal<SimState>) -> Element {
    let session = use_context::<Session>();
    match simulation() {
        SimState::Running => rsx! {
            p { class: "muted", role: "status", "Simulating…" }
        },
        SimState::Done(done) => match done.error {
            Some(error) => {
                let worded = wallet_core::word_simulation_error(&error, &session.reading_idls());
                let why = worded.trim_end_matches('.');
                rsx! {
                    p { class: "warn", role: "alert", "Simulation fails: {why}." }
                }
            }
            None => {
                let changes: Vec<Pubkey> = done
                    .balance_changes
                    .iter()
                    .filter(|change| change.before != change.after)
                    .map(|change| change.pubkey)
                    .collect();
                rsx! {
                    p { class: "hint",
                        "Simulation succeeds."
                        if !changes.is_empty() {
                            " It changes "
                            for (i, pubkey) in changes.into_iter().enumerate() {
                                span { key: "{pubkey}",
                                    if i > 0 {
                                        ", "
                                    }
                                    Address { pubkey, delta: true }
                                }
                            }
                            "."
                        }
                    }
                }
            }
        },
        SimState::Failed(why) => rsx! {
            p { class: "warn", "Could not simulate: {why}" }
        },
        _ => rsx! {},
    }
}

/// Why Sign is amber: it signs more than the modal could vouch for.
const CAUTIOUS_SIGN: &str = "Look at what this says first. Not every instruction was put in words by an IDL that ships with the app or that you imported. Sign signs it anyway. Review shows everything in it.";

/// Said once before Review takes the Sign screen from a signed transaction.
const REPLACES_SIGNED: &str =
    "Review and Sign holds a signed transaction. Reviewing this one replaces it, and its signatures are lost.";

/// The Sign button's look: amber when it signs without a trusted summary.
fn sign_class(can_sign: bool, unread: bool) -> &'static str {
    match (can_sign, unread) {
        (true, true) => "warn solid",
        (true, false) => "primary",
        (false, _) => "",
    }
}

/// The Review button's look: the primary unless Sign signs from a trusted
/// summary. Beside an amber Sign it stays the way the modal points to.
fn review_class(can_sign: bool, unread: bool) -> &'static str {
    if can_sign && !unread {
        ""
    } else {
        "primary"
    }
}

/// What the Sign screen says about a transaction Review hands it: only what
/// changed on the way there.
fn review_note(rebuilt: bool, replaced_payer: bool, onto_nonce: bool) -> String {
    let changed = match (rebuilt, replaced_payer) {
        (true, true) => "Rebuilt for the wallet it asks to sign; one of your wallets pays the fee instead of the site's. Read it again.",
        (true, false) => "Rebuilt for the wallet it asks to sign. Read it again.",
        (false, true) => "One of your wallets pays the fee instead of the site's. Read it again.",
        (false, false) => "",
    };
    match (changed.is_empty(), onto_nonce) {
        (_, false) => changed.to_owned(),
        (true, true) => ONTO_NONCE_NOTE.to_owned(),
        (false, true) => format!("{changed} {ONTO_NONCE_NOTE}"),
    }
}

/// Sign a prepared transaction with this device's keys: the vault's, then
/// each hardware wallet's in the device dialog. Answers the signed wire only
/// when nothing but the site's own signatures is left in it.
async fn sign_for_site(
    session: Session,
    SignWire {
        wire,
        tables,
        known,
        flow,
    }: &SignWire,
    site_signs: &[Pubkey],
) -> Result<Vec<u8>, String> {
    // The accounts as the chain has them now, not only as the rebuild read
    // them when the modal opened: a Vector account moved or closed since is
    // refused before a key signs or an XMSS leaf is recorded. A move to a
    // next key made here that landed is taken first, as on Review and Sign.
    let rpc = session.rpc().ok();
    let read = app_ui_kit::actions::sign_screen::read_for_signing(
        session,
        rpc.as_deref(),
        wire,
        known.clone(),
    )
    .await;
    let known = &read.known;
    let devices = session.local_device_keys();
    let only_devices = wallet_core::decode_transaction(wire, tables).is_ok_and(|tx| {
        let local = wallet_core::LocalKeys {
            keys: &session.local_signer_pubkeys(),
            vector: &session.local_vector_accounts(),
            devices: &devices,
        };
        let ctx = wallet_core::relay::AuthContext { vector: known };
        let status = wallet_core::signing_status_in(&tx, &local, &ctx);
        status.signable == 0 && status.on_devices() > 0
    });
    let (hot_wire, by) = if only_devices {
        (wire.clone(), "ledger")
    } else {
        let done = session
            .sign_locally(wire, known)
            .map_err(|err| sentence(read.refusal(err.to_string())))?;
        (done.wire, "hot key")
    };
    let (signed_wire, on_devices) = app_ui_kit::actions::sign_screen::sign_on_devices(
        session, &hot_wire, tables, known, &devices,
    )
    .await?;
    let by = if on_devices > 0 { "ledger" } else { by };
    let ctx = wallet_core::relay::AuthContext { vector: known };
    let complete = wallet_core::decode_transaction(&signed_wire, tables).is_ok_and(|tx| {
        // The site adds what is left for it.
        tx.signers
            .iter()
            .all(|slot| slot.valid || site_signs.contains(&slot.pubkey))
            && (!tx.format.is_v1_like()
                || wallet_core::relay::authority_slots_in(&tx, &ctx)
                    .iter()
                    .all(|slot| slot.signed))
    });
    if !complete {
        return Err("Signing here did not complete the transaction. Review it instead.".into());
    }
    let cluster = session.cluster();
    app_core::diagnostics::TxLog {
        flow: *flow,
        wire: &signed_wire,
        cluster: Some(&cluster),
    }
    .log_signed(by);
    Ok(signed_wire)
}

/// Log that `wire` goes back to the site of request `id`.
fn log_returned(session: Session, flow: u64, wire: &[u8], origin: &str, id: &str) {
    let cluster = session.cluster();
    let code = crate::bridge::request_code(id);
    app_core::diagnostics::TxLog {
        flow,
        wire,
        cluster: Some(&cluster),
    }
    .log_returned(origin, &code);
}

/// The vault is locked, and preparing needs its wallets.
#[component]
fn LockedNotice() -> Element {
    let session = use_context::<Session>();
    rsx! {
        p { class: "warn", "The vault is locked." }
        div { class: "btn-row",
            button {
                onclick: move |_| {
                    session.when_unlocked("Unlock to prepare and sign.", || {});
                },
                "Unlock"
            }
        }
    }
}

/// What the modal says about one prepared transaction: what was done to it,
/// what it does, and what signing it here takes.
fn prepared_body(prep: &PreparedRequest) -> Element {
    let mut attempt = prep.attempt;
    let mut paid_here = prep.paid_here;
    let fetching = prep.fetching;
    let countdown_label = prep.countdown_label;
    match prep.state.clone() {
        Prepared::Working => rsx! {
            p { class: "muted", role: "status", "Preparing the transaction…" }
        },
        Prepared::Failed(problem) => rsx! {
            p { class: "error", role: "alert", "{problem}" }
            div { class: "btn-row",
                button {
                    onclick: move |_| attempt.set(attempt() + 1),
                    "Try again"
                }
            }
        },
        Prepared::Refused(problem) => rsx! {
            p { class: "error", role: "alert", "{problem}" }
        },
        Prepared::Ready { .. } => rsx! {
            if let Some(note) = prep.shown.as_ref().and_then(|tx| tx.too_large_note(true)) {
                p { class: "error", role: "alert", "{note}" }
            }
            // Not said again when it is the one wallet the site asked.
            if !prep.signs_with.is_empty()
                && prep.signs_with.as_slice() != prep.account.as_slice()
            {
                div { class: "chip-row",
                    span { class: "muted", "signs with" }
                    for key in prep.signs_with.clone() {
                        Address { key: "{key}", pubkey: key }
                    }
                }
            }
            if prep.onto_nonce {
                p { class: "hint", "{ONTO_NONCE_NOTE}" }
            }
            // A rebuild says what became of the transaction. Without one,
            // the rewrite as v1 is all that was done to it.
            if let Some(adapted) = prep.adapted.clone() {
                AdaptedNotice {
                    // The converted notice says it already, when it counts
                    // as many.
                    voided_said: prep.converted.as_ref().is_some_and(|converted| {
                        converted.voided > 0 && converted.voided >= adapted.voided
                    }),
                    adapted,
                }
            }
            if let Some(converted) = prep.converted.clone() {
                ConvertedNotice { converted, rebuilt: prep.adapted.is_some() }
            }
            if let Some(paid) = prep.offered.clone() {
                div { class: "callout",
                    if paid_here() {
                        p {
                            Address { pubkey: paid.to }
                            " pays the fee in place of "
                            Address { pubkey: paid.from }
                            ". The site may refuse the changed transaction."
                        }
                        div { class: "btn-row",
                            button {
                                onclick: move |_| paid_here.set(false),
                                "Keep the site's fee payer"
                            }
                        }
                    } else {
                        p {
                            "The key of the fee payer, "
                            Address { pubkey: paid.from }
                            ", is not on this device. "
                            Address { pubkey: paid.to }
                            " can pay instead."
                        }
                        div { class: "btn-row",
                            button {
                                onclick: move |_| paid_here.set(true),
                                "Pay with this wallet instead"
                            }
                        }
                    }
                }
            }
            ReadingNote { waiting: prep.reading, gave_up: prep.gave_up }
            if let (Some(tx), Some(explained), Some(verdict)) = (prep.shown.clone(), prep.explained.clone(), prep.verdict) {
                // Why Sign is not offered for it is Sign's tooltip.
                if verdict.risky > 0 {
                    RiskNotice { explained: explained.clone() }
                }
                BorrowedIdlsNote { instructions: explained.instructions.clone() }
                if fetching() {
                    p { class: "muted", role: "status", "Looking for the IDLs of its programs…" }
                } else if verdict.cleartext() {
                    h4 { "What it does" }
                    InstructionList { instructions: explained.instructions.clone(), inspect: false, paid: wallet_core::refill::PaidFee::of(&tx) }
                    FeeLine { tx: tx.clone() }
                    StageLine {
                        step: prep.step,
                        lifetime: prep.lifetime,
                        expired: prep.modal_expired,
                        label: countdown_label,
                    }
                    // The summary is only as good as the IDLs it was read
                    // with. One read from the chain was written by whoever
                    // controls the program: only that is said, not the
                    // usual case.
                    // Another network's IDL counts no more than one from
                    // the chain, and the note above says which those are.
                    if !verdict.vetted() {
                        p { class: "warn",
                            if wallet_core::borrowed_idls_in(&explained.instructions).is_some() {
                                "{verdict.unvetted} instruction(s) are explained by an IDL of another network, or by one from the chain, written by whoever controls the program. Review before signing."
                            } else {
                                "{verdict.unvetted} instruction(s) are explained by an IDL from the chain, written by whoever controls the program. Review before signing."
                            }
                        }
                    }
                } else {
                    p { class: "warn",
                        "{verdict.unread} instruction(s) could not be explained. Use Review to see everything."
                    }
                }
                ModalSimulation { simulation: prep.simulation }
                if !prep.site_signs.is_empty() {
                    p { class: "hint",
                        "The site signs for {prep.site_signs.len()} account(s) it creates, once this device has signed."
                    }
                }
                if verdict.elsewhere > prep.site_signs.len() {
                    p { class: "hint",
                        "{verdict.elsewhere - prep.site_signs.len()} signature(s) have to come from other devices. Review collects them."
                    }
                } else if verdict.signable == 0 {
                    p { class: "hint", "Nothing in this transaction is left for this device to sign." }
                }
            } else if !prep.reading {
                p { class: "error", "The transaction could not be read." }
            }
        },
    }
}

/// Where one transaction of a batch stands, as its card tells the modal.
#[derive(Clone, PartialEq)]
struct BatchReport {
    can_review: bool,
    can_sign: bool,
    cautious_sign: bool,
    review: Option<ReadyWire>,
    sign: Option<SignWire>,
    /// The paid-here offer, when the user switched to it.
    taken: Option<PaidHere>,
    site_signs: Vec<Pubkey>,
    clock: BlockhashClock,
}

/// A site asking for several transactions in one request. Each is prepared
/// and explained on its own card. Sign signs them all and answers only once
/// every one is signed; Review takes them to the Sign screen, one at a time.
#[component]
pub(in crate::ui) fn SignBatch(current: BridgePrompt, on_close: EventHandler<()>) -> Element {
    let session = use_context::<Session>();
    let count = current.transactions;
    let reports = use_signal(|| vec![None::<BatchReport>; count]);
    let mut busy = use_signal(|| false);
    let mut error = use_signal(|| None::<String>);
    // Review would replace signatures on Sign: said once, then it goes on.
    let mut replacing = use_signal(|| false);
    // Preparing rebuilds around a wallet's keys, so nothing is prepared
    // until the vault is open.
    let locked = session.is_initialized() && !session.is_unlocked();

    let ready: Option<Vec<BatchReport>> = reports().into_iter().collect();
    let can_review = !locked
        && ready
            .as_ref()
            .is_some_and(|ready| ready.iter().all(|item| item.can_review));
    let sends = current.sends;
    let waits = send_waits_for_network(session, &current);
    let can_sign = can_review
        && !waits
        && ready.as_ref().is_some_and(|ready| {
            ready
                .iter()
                .all(|item| item.can_sign && can_go_out(sends, item.site_signs.len()))
        });
    let armed = use_armed(can_sign);
    let send_note = match current.request.send_plan() {
        SendPlan::Serial => {
            "Each waits for the one before it to confirm, and a failure stops the rest."
        }
        SendPlan::Independent => "Each goes out whatever becomes of the others.",
        SendPlan::InOrder => "A rejected one stops the rest.",
    };
    let label = sign_label(&current, Some(count), None);
    let cautious_sign = can_sign
        && ready
            .as_ref()
            .is_some_and(|ready| ready.iter().any(|item| item.cautious_sign));
    let to_sign = ready
        .as_ref()
        .map_or(0, |ready| ready.iter().filter(|item| item.can_sign).count());

    let reject_id = current.id.clone();
    let review_id = current.id.clone();
    let sign_id = current.id.clone();
    let origin = current.origin.clone();
    let origin_for_sign = origin.clone();
    let for_review = ready.clone();
    let for_sign = ready;

    rsx! {
        RequestHead { current: current.clone(), title: if sends { format!("Sign and send {count} transactions") } else { format!("Sign {count} transactions") }, on_close }
        div { class: "request-body",
            ChainNotice { current: current.clone() }
            p { class: "muted",
                if sends {
                    "Sent once every one is signed, or none. {send_note}"
                } else {
                    "The site gets them back once every one is signed, or none."
                }
            }
            if locked {
                LockedNotice {}
            } else {
                for index in 0..count {
                    BatchCard { key: "{index}", current: current.clone(), index, reports }
                }
            }
            if let Some(text) = error() {
                p { class: "error", role: "alert", "{text}" }
            }
        }
        if replacing() {
            p { class: "warn", role: "alert", "{REPLACES_SIGNED}" }
        }
        div { class: "btn-row",
            button {
                onclick: move |_| {
                    session.bridge_answer(&reject_id, BridgeAnswer::Rejected);
                },
                "Reject"
            }
            button {
                class: review_class(can_sign, cautious_sign),
                disabled: !can_review,
                onclick: move |_| {
                    if !replacing() && session.forms.sign.holds_signed_work() {
                        replacing.set(true);
                        return;
                    }
                    let Some(reports) = for_review.clone() else {
                        return;
                    };
                    let mut items = Vec::with_capacity(reports.len());
                    for report in &reports {
                        let Some(ReadyWire { wire, adapted, tables, flow, onto_nonce, .. }) = report.review.clone() else {
                            return;
                        };
                        let note = review_note(adapted.is_some(), report.taken.is_some(), onto_nonce);
                        items.push(BatchItem {
                            wire,
                            tables,
                            vector: adapted
                                .as_ref()
                                .map(|adapted| adapted.context.clone())
                                .unwrap_or_default(),
                            expiry: *report.clock.expiry.peek(),
                            flow,
                            note: (!note.is_empty()).then(|| note.into()),
                            signed: false,
                        });
                    }
                    for paid in reports.iter().filter_map(|report| report.taken.as_ref()) {
                        paid.log_taken(session);
                    }
                    session.open_batch_in_sign(BrowserBatch {
                        id: review_id.clone(),
                        origin: origin.clone(),
                        items,
                        current: 0,
                    });
                    on_close.call(());
                },
                if replacing() { "Review anyway" } else { "Review" }
            }
            button {
                class: sign_class(can_sign, cautious_sign),
                disabled: !armed || busy(),
                title: if cautious_sign {
                    CAUTIOUS_SIGN
                } else if !locked && !can_sign && to_sign < count {
                    "Sign is offered when this device can finish every transaction. Review opens them in Review and Sign one at a time, and returns them together after the last."
                } else {
                    ""
                },
                onclick: move |_| {
                    if *busy.peek() {
                        return;
                    }
                    let Some(reports) = for_sign.clone() else {
                        return;
                    };
                    error.set(None);
                    busy.set(true);
                    let (sign_id, origin_for_sign) = (sign_id.clone(), origin_for_sign.clone());
                    spawn(async move {
                    // Every one is signed before any goes back. A hardware
                    // wallet confirms them one at a time, in order.
                    let mut signed = Vec::with_capacity(reports.len());
                    for (index, report) in reports.iter().enumerate() {
                        let Some(sign) = &report.sign else {
                            busy.set(false);
                            return;
                        };
                        match sign_for_site(session, sign, &report.site_signs).await {
                            Ok(wire) => signed.push((sign.flow, wire)),
                            Err(err) => {
                                error.set(Some(format!(
                                    "Transaction {}: {err} Nothing was sent to the site.",
                                    index + 1
                                )));
                                busy.set(false);
                                return;
                            }
                        }
                    }
                    for paid in reports.iter().filter_map(|report| report.taken.as_ref()) {
                        paid.log_taken(session);
                    }
                    if sends {
                        let items = signed.into_iter().map(|(flow, wire)| (wire, flow)).collect();
                        if let Err(why) = send_for_site(&session, &sign_id, &origin_for_sign, items) {
                            error.set(Some(why));
                        }
                        busy.set(false);
                        return;
                    }
                    for (flow, wire) in &signed {
                        log_returned(session, *flow, wire, &origin_for_sign, &sign_id);
                    }
                    let wires = signed.into_iter().map(|(_, wire)| wire).collect();
                    if !session.bridge_answer(&sign_id, BridgeAnswer::Signed(wires)) {
                        error.set(Some("The site stopped waiting for this request.".into()));
                    }
                    busy.set(false);
                    });
                },
                "{label}"
            }
        }
    }
}

/// One transaction of a batch: prepared, explained, and reported to the
/// modal.
#[component]
fn BatchCard(
    current: BridgePrompt,
    index: usize,
    mut reports: Signal<Vec<Option<BatchReport>>>,
) -> Element {
    let session = use_context::<Session>();
    let prep = use_prepared_request(session, current.clone(), index);
    let mut open = use_signal(|| true);

    let report = BatchReport {
        can_review: prep.can_review,
        can_sign: prep.can_sign,
        cautious_sign: prep.cautious_sign,
        review: prep.for_review.clone(),
        sign: prep.for_sign.clone(),
        taken: prep.offered.clone().filter(|_| prep.replaced_payer),
        site_signs: prep.site_signs.clone(),
        clock: prep.clock,
    };
    use_effect(use_reactive!(|(report)| {
        reports.with_mut(|reports| {
            if let Some(slot) = reports.get_mut(index) {
                *slot = Some(report);
            }
        });
    }));

    let (chip, chip_text) = match (&prep.state, prep.original.is_some()) {
        (_, false) => ("chip danger", "unreadable"),
        (Prepared::Working, _) => ("chip", "preparing…"),
        (Prepared::Failed(_), _) => ("chip danger", "cannot be prepared"),
        (Prepared::Refused(_), _) => ("chip danger", "refused"),
        (Prepared::Ready { .. }, _) if prep.cautious_sign => ("chip warn", "sign without summary"),
        (Prepared::Ready { .. }, _) if prep.can_sign => ("chip ok", "can sign here"),
        (Prepared::Ready { .. }, _) => ("chip warn", "review"),
    };
    let number = index + 1;
    let count = current.transactions;
    let detail = crate::bridge::sign_detail(current.request.transactions().get(index));

    rsx! {
        BlockhashCountdown {
            clock: prep.clock,
            lifetime: prep.lifetime,
            expired: prep.clock_expired,
            label: prep.countdown_label,
        }
        details { class: "accordion batch-card", open: open(),
            summary { class: "accordion-header",
                onclick: move |e| {
                    e.prevent_default();
                    open.set(!open());
                },
                span { class: "chip-row",
                    span { class: "accordion-title", "Transaction {number} of {count}" }
                    span { class: chip, "{chip_text}" }
                }
                span { class: "accordion-chevron", aria_hidden: "true" }
            }
            if open() {
                div { class: "accordion-body",
                    if let Some(account) = prep.account {
                        div { class: "chip-row",
                            span { class: "muted", "asked of" }
                            Address { pubkey: account }
                        }
                    }
                    if prep.original.is_none() {
                        p { class: "warn", "{detail}" }
                    } else {
                        SimulatedDeltas { from: prep.simulation, {prepared_body(&prep)} }
                    }
                }
            }
        }
    }
}

/// How long the blockhash has left, under the summary. A leaf, because it
/// reads the countdown label that changes every second; the modal above it
/// does not.
#[component]
fn StageLine(
    step: Option<wallet_core::NextSignature>,
    lifetime: Option<wallet_core::TxLifetime>,
    expired: bool,
    label: Signal<String>,
) -> Element {
    let Some(line) = modal_stage_line(step, lifetime, expired, Some(label())) else {
        return rsx! {};
    };
    rsx! {
        p { class: "muted", "{line}" }
    }
}

fn modal_stage_line(
    step: Option<wallet_core::NextSignature>,
    lifetime: Option<wallet_core::TxLifetime>,
    expired: bool,
    countdown: Option<String>,
) -> Option<String> {
    // An authorization does not expire, and a transaction with nothing left
    // to sign here says so further down.
    match (step?, lifetime?) {
        (wallet_core::NextSignature::Transaction, wallet_core::TxLifetime::Blockhash(_)) => {
            Some(if expired {
                "The blockhash has expired. Ask the site to send it again.".into()
            } else {
                let when = countdown.unwrap_or_else(|| "…".into());
                format!("Blockhash expires in {when}.")
            })
        }
        _ => None,
    }
}

/// What converting a legacy or v0 request to v1 did, that a person signing
/// has to know: that the site gets another transaction back than it sent,
/// which a rebuild's own notice says already (`rebuilt`), the signatures of
/// the site's that no longer apply, and each account that is created at
/// another address than the site shows. Nothing when there is none of these.
#[component]
pub(in crate::ui) fn ConvertedNotice(converted: wallet_core::Converted, rebuilt: bool) -> Element {
    let format = converted.from.name();
    let voided = converted.voided;
    if rebuilt && voided == 0 && converted.replaced.is_empty() {
        return rsx! {};
    }
    rsx! {
        div { class: "callout",
            if !rebuilt {
                p { "Rewritten from {format} to v1, so every device that signs can read it." }
            }
            if voided > 0 {
                p { class: "warn", "{voided} signature(s) the site had added no longer apply." }
            }
            for (old, new) in converted.replaced.iter().copied() {
                p {
                    Address { pubkey: new }
                    ", a key made here, takes the place of the site's one-time key "
                    Address { pubkey: old }
                    ": the account is created at the new address."
                }
            }
        }
    }
}

/// What was done to the site's transaction before it was shown.
#[component]
pub(in crate::ui) fn AdaptedNotice(
    adapted: Adapted,
    #[props(default)] voided_said: bool,
) -> Element {
    rsx! {
        div { class: "callout",
            for (i, step) in adapted.steps.iter().cloned().enumerate() {
                match step {
                    AdaptedStep::Squads { vault, member, index, voters, executor, held_back, .. } => {
                        let wait = held_back.as_ref().map(held_back_note);
                        // One member votes: the one that creates it.
                        let alone = voters.len() <= 1;
                        rsx! {
                            p { key: "{i}",
                                "Rebuilt as proposal #{index} of "
                                Address { pubkey: vault }
                                ", which "
                                Address { pubkey: member }
                                match (voters.len(), executor.is_some()) {
                                    (0, _) => " creates.",
                                    (1, true) => " creates, approves and executes.",
                                    (1, false) => " creates and approves.",
                                    (_, true) => " creates. Approved and executed by",
                                    (_, false) => " creates. Approved by",
                                }
                                if !alone {
                                    for voter in voters.iter().copied() {
                                        span { key: "{i}-v-{voter}",
                                            " "
                                            Address { pubkey: voter }
                                        }
                                    }
                                }
                            }
                            if let Some(executor) = executor {
                                if !voters.contains(&executor) {
                                    p { class: "muted", key: "{i}-exec",
                                        Address { pubkey: executor }
                                        " executes it."
                                    }
                                }
                            }
                            if let Some(wait) = wait {
                                p { class: "muted", key: "{i}-wait", "{wait}" }
                            }
                        }
                    },
                    AdaptedStep::SquadsSync { vault, signers, .. } => rsx! {
                        p { key: "{i}",
                            "Rebuilt to run at once as "
                            Address { pubkey: vault }
                            ", approved by"
                            for signer in signers.iter().copied() {
                                span { key: "{i}-s-{signer}",
                                    " "
                                    Address { pubkey: signer }
                                }
                            }
                        }
                    },
                    AdaptedStep::Programmatic { authority, address, .. } => rsx! {
                        p { key: "{i}",
                            "Rebuilt to run as "
                            Address { pubkey: address }
                            ", authorized by "
                            Address { pubkey: authority }
                            "."
                        }
                    },
                    AdaptedStep::Vector { scheme, address, .. } => rsx! {
                        p { key: "{i}",
                            "Rebuilt to run as "
                            Address { pubkey: address }
                            ", authorized by its {scheme.label()} key."
                        }
                    },
                }
            }
            // Who pays is the fee line's to say, under the summary.
            if adapted.voided > 0 && !voided_said {
                p { class: "warn",
                    "{adapted.voided} signature(s) the site had added no longer apply."
                }
            }
        }
    }
}
