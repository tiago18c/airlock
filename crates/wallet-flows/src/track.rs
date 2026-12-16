//! Poll a submitted transaction, by its id, until it confirms, fails,
//! expires, or times out. The id is a signature, or for a v2 transaction
//! (SIMD-0759) the hash of its message: how a node is asked about that one
//! is `wallet-rpc`'s to know.

use std::future::Future;
use std::pin::Pin;
use std::time::Duration;

use wallet_core::{RpcError, SignatureStatus, SolanaRpc, TxId};

/// Sleep future: `Send` on native (tokio), not on wasm.
#[cfg(not(target_arch = "wasm32"))]
type SleepFut = Pin<Box<dyn Future<Output = ()> + Send + 'static>>;
#[cfg(target_arch = "wasm32")]
type SleepFut = Pin<Box<dyn Future<Output = ()> + 'static>>;

/// How often to ask `getSignatureStatuses`.
pub const POLL_INTERVAL: Duration = Duration::from_secs(2);
/// Give up with [`TrackResult::Unknown`] after this long with no terminal status.
pub const TRACK_TIMEOUT: Duration = Duration::from_secs(5 * 60);

/// How long a transaction handed back to a site is watched for the site
/// sending it, before this app offers to send it instead.
pub const SITE_SEND_WINDOW: Duration = Duration::from_secs(10);
/// How often the node is asked while watching for a site's send.
pub const SITE_SEND_POLL: Duration = Duration::from_secs(1);

/// Terminal outcome of tracking one signature.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum TrackResult {
    Confirmed { slot: u64 },
    Failed { error: String },
    Expired,
    Unknown,
}

/// A node answers for at most this many signatures in one request.
const SIGNATURES_PER_REQUEST: usize = 256;
/// Confirmed blocks on top of the last one that could have taken a
/// transaction before it can be called expired: by then no fork is left
/// that may have it.
const SETTLED_BLOCKS: u64 = 32;

/// How `ids` are asked about in a search: those named by a signature
/// together, and each v2 transaction on its own, since what a node cannot
/// say of one (it may not know its name) says nothing of the others.
fn search_batches(ids: &[(usize, TxId)]) -> Vec<Vec<(usize, TxId)>> {
    let (signatures, hashes): (Vec<_>, Vec<_>) =
        ids.iter().partition(|(_, id)| id.signature().is_some());
    signatures
        .chunks(SIGNATURES_PER_REQUEST)
        .chain(hashes.chunks(1))
        .map(<[_]>::to_vec)
        .collect()
}

/// What `status` says for good. A processed transaction, failed or not, is on
/// a fork that may yet be dropped, so it says nothing.
fn settled(status: Option<SignatureStatus>) -> Option<TrackResult> {
    let status = status.filter(|s| s.confirmation.is_some_and(|c| c.at_least_confirmed()))?;
    Some(match status.err {
        Some(error) => TrackResult::Failed { error },
        None => TrackResult::Confirmed { slot: status.slot },
    })
}

/// One poll of status (and block height when a last-valid height is known).
/// Returns `Ok(None)` when the signature is still pending.
pub async fn poll_once(
    rpc: &dyn SolanaRpc,
    signature: &TxId,
    last_valid_height: Option<u64>,
) -> Result<Option<TrackResult>, RpcError> {
    let mut done = poll_many(rpc, &[(*signature, last_valid_height)]).await?;
    Ok(done.pop().flatten())
}

/// One poll of every signature in `watched`, each with the height its
/// blockhash expires at when that is known: one status request per 256
/// signatures, and one block height for all of them when one the node has not
/// seen can expire. Answers in the order asked, `None` for one still pending.
///
/// The statuses are the node's recent ones, so one missing from them may have
/// landed all the same. It is expired only once the chain is past its
/// blockhash and a node that has seen as much has nothing of it in its
/// history. One whose node cannot tell stays pending.
pub async fn poll_many(
    rpc: &dyn SolanaRpc,
    watched: &[(TxId, Option<u64>)],
) -> Result<Vec<Option<TrackResult>>, RpcError> {
    let mut statuses = Vec::with_capacity(watched.len());
    for batch in watched.chunks(SIGNATURES_PER_REQUEST) {
        let signatures: Vec<TxId> = batch.iter().map(|(signature, _)| *signature).collect();
        let mut answered = rpc.get_signature_statuses(&signatures).await?;
        answered.resize(batch.len(), None);
        statuses.extend(answered);
    }
    let unseen: Vec<(usize, u64)> = watched
        .iter()
        .zip(&statuses)
        .enumerate()
        .filter(|(_, (_, status))| status.is_none())
        .filter_map(|(index, ((_, last_valid_height), _))| Some((index, (*last_valid_height)?)))
        .collect();
    let mut out: Vec<Option<TrackResult>> = statuses.into_iter().map(settled).collect();
    if unseen.is_empty() {
        return Ok(out);
    }
    let Ok(tip) = rpc.get_epoch_info().await else {
        return Ok(out);
    };
    let past: Vec<(usize, TxId)> = unseen
        .into_iter()
        .filter(|(_, limit)| tip.block_height > limit.saturating_add(SETTLED_BLOCKS))
        .map(|(index, _)| (index, watched[index].0))
        .collect();
    for batch in search_batches(&past) {
        let signatures: Vec<TxId> = batch.iter().map(|(_, id)| *id).collect();
        let Ok((slot, found)) = rpc.search_signature_statuses(&signatures).await else {
            continue;
        };
        if found.len() != batch.len() {
            continue;
        }
        for ((index, _), status) in batch.into_iter().zip(found) {
            out[index] = match status {
                None if slot >= tip.slot => Some(TrackResult::Expired),
                other => settled(other),
            };
        }
    }
    Ok(out)
}

/// What the node's history has of each of `signatures`, which are not
/// followed any longer: how it ended, or [`TrackResult::Unknown`].
pub async fn last_look(rpc: &dyn SolanaRpc, signatures: &[TxId]) -> Vec<TrackResult> {
    let mut out = vec![TrackResult::Unknown; signatures.len()];
    let asked: Vec<(usize, TxId)> = signatures.iter().copied().enumerate().collect();
    for batch in search_batches(&asked) {
        let ids: Vec<TxId> = batch.iter().map(|(_, id)| *id).collect();
        let Ok((_, found)) = rpc.search_signature_statuses(&ids).await else {
            continue;
        };
        for ((index, _), status) in batch.into_iter().zip(found) {
            if let Some(result) = settled(status) {
                out[index] = result;
            }
        }
    }
    out
}

/// Poll every [`POLL_INTERVAL`] until a terminal result or `deadline_ms`.
///
/// `sleep` and `now_ms` come from the app's clock (or a manual clock in tests).
/// RPC errors are retried on the next poll; only a terminal status, expiry, or
/// the deadline stops the loop.
pub async fn track(
    rpc: &dyn SolanaRpc,
    signature: &TxId,
    last_valid_height: Option<u64>,
    deadline_ms: u64,
    mut sleep: impl FnMut(Duration) -> SleepFut,
    mut now_ms: impl FnMut() -> u64,
) -> TrackResult {
    loop {
        if now_ms() >= deadline_ms {
            return TrackResult::Unknown;
        }
        if let Ok(Some(done)) = poll_once(rpc, signature, last_valid_height).await {
            return done;
        }
        if now_ms() >= deadline_ms {
            return TrackResult::Unknown;
        }
        sleep(POLL_INTERVAL).await;
    }
}

/// Ask the node about `signatures` every `every`, over `window`, until it
/// knows every one. True for each it knows: that transaction landed, failed
/// or not. A poll the node does not answer finds nothing.
pub async fn watch_landed(
    rpc: &dyn SolanaRpc,
    signatures: &[TxId],
    window: Duration,
    every: Duration,
    mut sleep: impl FnMut(Duration) -> SleepFut,
) -> Vec<bool> {
    let mut seen = vec![false; signatures.len()];
    let polls = (window.as_millis() / every.as_millis().max(1)).max(1);
    for poll in 0..polls {
        if poll > 0 {
            sleep(every).await;
        }
        let pending: Vec<usize> = (0..signatures.len()).filter(|&i| !seen[i]).collect();
        let asked: Vec<TxId> = pending.iter().map(|&i| signatures[i]).collect();
        if let Ok(statuses) = rpc.get_signature_statuses(&asked).await {
            for (index, status) in pending.into_iter().zip(statuses) {
                seen[index] |= status.is_some();
            }
        }
        if seen.iter().all(|&known| known) {
            break;
        }
    }
    seen
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::FakeRpc;
    use std::sync::{Arc, Mutex};
    use wallet_core::ConfirmationLevel;

    fn sig(n: u8) -> TxId {
        TxId::Signature(solana_signature::Signature::from([n; 64]))
    }

    /// Sleep that advances a shared elapsed-ms counter.
    fn manual(elapsed: Arc<Mutex<u64>>) -> (impl FnMut(Duration) -> SleepFut, impl FnMut() -> u64) {
        let for_sleep = elapsed.clone();
        let sleep = move |d: Duration| {
            let elapsed = for_sleep.clone();
            Box::pin(async move {
                *elapsed.lock().unwrap() += d.as_millis() as u64;
            }) as SleepFut
        };
        let for_now = elapsed;
        let now = move || *for_now.lock().unwrap();
        (sleep, now)
    }

    #[test]
    fn poll_once_to_confirmed() {
        let rpc = FakeRpc::default().with_signature_status(
            sig(1),
            SignatureStatus {
                slot: 9,
                err: None,
                confirmation: Some(ConfirmationLevel::Confirmed),
            },
        );
        let done = pollster::block_on(poll_once(&rpc, &sig(1), None)).unwrap();
        assert_eq!(done, Some(TrackResult::Confirmed { slot: 9 }));
    }

    /// A v2 transaction is followed by the hash of its message, beside the
    /// ones followed by a signature, to the same outcomes.
    #[test]
    fn a_v2_transaction_is_tracked_to_confirmed_by_its_message_hash() {
        let v2 = TxId::of_v2_message(&[0x82, 1, 2, 3]);
        let rpc = FakeRpc::default().with_block_height(100);
        // Not seen yet: pending, then expired once its blockhash is.
        assert_eq!(
            pollster::block_on(poll_many(&rpc, &[(v2, Some(150)), (sig(1), None)])).unwrap(),
            [None, None]
        );
        rpc.set_signature_status(
            v2,
            Some(SignatureStatus {
                slot: 12,
                err: None,
                confirmation: Some(ConfirmationLevel::Confirmed),
            }),
        );
        let elapsed = Arc::new(Mutex::new(0));
        let (sleep, now) = manual(elapsed);
        let done = pollster::block_on(track(&rpc, &v2, Some(150), 60_000, sleep, now));
        assert_eq!(done, TrackResult::Confirmed { slot: 12 });

        let other = TxId::of_v2_message(&[0x82, 9]);
        rpc.set_block_height(150 + SETTLED_BLOCKS + 1);
        assert_eq!(
            pollster::block_on(poll_once(&rpc, &other, Some(150))).unwrap(),
            Some(TrackResult::Expired)
        );
        assert_eq!(
            pollster::block_on(watch_landed(
                &rpc,
                &[v2, other],
                Duration::from_secs(1),
                Duration::from_secs(1),
                |_| Box::pin(async {}) as SleepFut,
            )),
            [true, false]
        );
    }

    #[test]
    fn poll_once_keeps_failed_error_text() {
        let rpc = FakeRpc::default().with_signature_status(
            sig(2),
            SignatureStatus {
                slot: 3,
                err: Some("InstructionError(0, Custom(1))".into()),
                confirmation: Some(ConfirmationLevel::Confirmed),
            },
        );
        let done = pollster::block_on(poll_once(&rpc, &sig(2), None)).unwrap();
        assert_eq!(
            done,
            Some(TrackResult::Failed {
                error: "InstructionError(0, Custom(1))".into(),
            })
        );
    }

    #[test]
    fn many_signatures_are_one_status_request_and_one_height() {
        let rpc = FakeRpc::default()
            .with_block_height(100)
            .with_signature_status(
                sig(1),
                SignatureStatus {
                    slot: 9,
                    err: None,
                    confirmation: Some(ConfirmationLevel::Confirmed),
                },
            );
        let done = pollster::block_on(poll_many(
            &rpc,
            &[
                (sig(1), Some(50)),
                (sig(2), Some(50)),
                (sig(3), Some(200)),
                (sig(4), None),
            ],
        ))
        .unwrap();
        assert_eq!(
            done,
            vec![
                Some(TrackResult::Confirmed { slot: 9 }),
                Some(TrackResult::Expired),
                None,
                None
            ]
        );
        // The statuses, the height, and a search for the one past it.
        assert_eq!(rpc.asked(), 3);
    }

    #[test]
    fn poll_once_expires_past_last_valid_height() {
        let rpc = FakeRpc::default().with_block_height(100);
        let done = pollster::block_on(poll_once(&rpc, &sig(3), Some(50))).unwrap();
        assert_eq!(done, Some(TrackResult::Expired));
        // Only once the blocks that could have it are settled.
        rpc.set_block_height(82);
        let done = pollster::block_on(poll_once(&rpc, &sig(3), Some(50))).unwrap();
        assert_eq!(done, None);
    }

    #[test]
    fn a_last_look_says_how_it_ended_or_that_nobody_knows() {
        let rpc = FakeRpc::default();
        rpc.keep_signature_status(sig(1), status(None, ConfirmationLevel::Finalized));
        let look = |rpc: &FakeRpc| pollster::block_on(last_look(rpc, &[sig(1), sig(2)]));
        assert_eq!(
            look(&rpc),
            [TrackResult::Confirmed { slot: 9 }, TrackResult::Unknown]
        );
        rpc.set_search_fails(Some(RpcError::Timeout));
        assert_eq!(look(&rpc), [TrackResult::Unknown, TrackResult::Unknown]);
    }

    fn status(err: Option<&str>, at: ConfirmationLevel) -> SignatureStatus {
        SignatureStatus {
            slot: 9,
            err: err.map(str::to_owned),
            confirmation: Some(at),
        }
    }

    /// One poll of a signature whose blockhash expired at height 50.
    fn poll_expired(rpc: &FakeRpc) -> Option<TrackResult> {
        pollster::block_on(poll_once(rpc, &sig(1), Some(50))).unwrap()
    }

    #[test]
    fn one_a_node_has_seen_is_not_expired_however_high_the_chain_is() {
        let rpc = FakeRpc::default()
            .with_block_height(1_000)
            .with_signature_status(sig(1), status(None, ConfirmationLevel::Processed));
        assert_eq!(poll_expired(&rpc), None);
        // Its fork died, and the node has nothing of it any more.
        rpc.set_signature_status(sig(1), None);
        assert_eq!(poll_expired(&rpc), Some(TrackResult::Expired));
    }

    #[test]
    fn one_out_of_the_recent_statuses_is_found_in_the_history() {
        for (err, found) in [
            (None, TrackResult::Confirmed { slot: 9 }),
            (
                Some("boom"),
                TrackResult::Failed {
                    error: "boom".into(),
                },
            ),
        ] {
            let rpc = FakeRpc::default().with_block_height(1_000);
            rpc.keep_signature_status(sig(1), status(err, ConfirmationLevel::Finalized));
            assert_eq!(poll_expired(&rpc), Some(found));
        }
    }

    #[test]
    fn a_node_that_cannot_tell_does_not_make_it_expired() {
        let rpc = FakeRpc::default().with_block_height(1_000);
        rpc.set_search_fails(Some(RpcError::Message("no history here".into())));
        assert_eq!(poll_expired(&rpc), None);
        // The height came from a node ahead of the one that has not seen it.
        rpc.set_search_fails(None);
        rpc.slot.store(100, std::sync::atomic::Ordering::SeqCst);
        rpc.tip_slot.store(120, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(poll_expired(&rpc), None);
        rpc.slot.store(120, std::sync::atomic::Ordering::SeqCst);
        assert_eq!(poll_expired(&rpc), Some(TrackResult::Expired));
    }

    #[test]
    fn a_failure_on_a_fork_that_may_yet_die_is_not_the_end() {
        let rpc = FakeRpc::default()
            .with_signature_status(sig(1), status(Some("boom"), ConfirmationLevel::Processed));
        assert_eq!(poll_expired(&rpc), None);
        rpc.set_signature_status(
            sig(1),
            Some(status(Some("boom"), ConfirmationLevel::Confirmed)),
        );
        assert!(matches!(
            poll_expired(&rpc),
            Some(TrackResult::Failed { .. })
        ));
    }

    #[test]
    fn a_watch_stops_once_every_signature_is_known() {
        let landed = SignatureStatus {
            slot: 9,
            err: None,
            confirmation: None,
        };
        let rpc = FakeRpc::default()
            .with_signature_status(sig(1), landed.clone())
            .with_signature_status(sig(2), landed);
        let elapsed = Arc::new(Mutex::new(0));
        let (sleep, _) = manual(elapsed.clone());
        let seen = pollster::block_on(watch_landed(
            &rpc,
            &[sig(1), sig(2)],
            SITE_SEND_WINDOW,
            SITE_SEND_POLL,
            sleep,
        ));
        assert_eq!(seen, vec![true, true]);
        assert_eq!(rpc.asked(), 1);
        assert_eq!(*elapsed.lock().unwrap(), 0);
    }

    #[test]
    fn a_watch_gives_up_on_what_never_lands_after_its_window() {
        let rpc = FakeRpc::default().with_signature_status(
            sig(1),
            SignatureStatus {
                slot: 9,
                err: Some("InstructionError(0, Custom(1))".into()),
                confirmation: Some(ConfirmationLevel::Confirmed),
            },
        );
        let elapsed = Arc::new(Mutex::new(0));
        let (sleep, _) = manual(elapsed.clone());
        let seen = pollster::block_on(watch_landed(
            &rpc,
            &[sig(1), sig(2)],
            Duration::from_secs(10),
            Duration::from_secs(1),
            sleep,
        ));
        // A failed transaction landed all the same.
        assert_eq!(seen, vec![true, false]);
        assert_eq!(rpc.asked(), 10);
        assert_eq!(*elapsed.lock().unwrap(), 9_000);
    }
}
