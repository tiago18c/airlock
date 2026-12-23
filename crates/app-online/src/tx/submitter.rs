//! The only code that sends a transaction to a node.

use std::sync::Arc;

use app_core::diagnostics::TxLog;
use app_core::{FlowId, NoticeKind, PublicCore, TxStatus};
use app_ui_kit::{SiteSendFut, SubmitFut, TxSubmit};
use tokio::sync::oneshot;
use wallet_core::TxId;
use wallet_core::{parse_wire, Cluster, SolanaRpc};
use wallet_flows::send::{self, SendFailure};
use wallet_flows::track::{watch_landed, SITE_SEND_POLL, SITE_SEND_WINDOW};

use super::tracker::Tracker;
use crate::sync::wallet_addresses;

/// Sends a wire, logs it, pushes a notice, and hands the signature to the tracker.
#[derive(Clone)]
pub struct Submitter {
    core: PublicCore,
    tracker: Tracker,
}

impl Submitter {
    pub fn new(core: PublicCore, tracker: Tracker) -> Self {
        Self { core, tracker }
    }

    /// Submit `wire` on `rpc`, with a transaction notice for it. One the node
    /// took is tracked. So is one the node gave no answer about, which may
    /// still land, and whose outcome is unknown until it does or cannot.
    pub async fn send(
        &self,
        rpc: Arc<dyn SolanaRpc>,
        wire: &[u8],
        flow: FlowId,
        label: &str,
        cluster: &Cluster,
        last_valid_height: Option<u64>,
    ) -> Result<TxId, SendFailure> {
        let log = TxLog {
            flow,
            wire,
            cluster: Some(cluster),
        };
        let sent = send::submit(rpc.as_ref(), wire).await;
        let err = match sent {
            Ok(signature) => {
                log.log_sent(&signature.to_string());
                self.follow_sent(
                    rpc,
                    flow,
                    signature,
                    wire,
                    label,
                    cluster,
                    last_valid_height,
                );
                return Ok(signature);
            }
            Err(err) => err,
        };
        let text = err.to_string();
        let signature = id_of(wire);
        // A node that refuses one sent before, for a blockhash it has lost,
        // says nothing of the first try.
        let may_land = err.may_have_gone_out()
            || signature.is_some_and(|signature| self.may_have_landed(&signature));
        if let (true, Some(signature)) = (may_land, signature) {
            log.log_unanswered(&signature.to_string(), &text);
            self.follow_sent(
                rpc,
                flow,
                signature,
                wire,
                label,
                cluster,
                last_valid_height,
            );
            return Err(SendFailure::Unknown {
                signature,
                why: format!("Transaction {signature} may still land: {text}"),
            });
        }
        log.log_rejected(&text);
        if let Some(signature) = signature {
            self.core.notices_push(NoticeKind::Transaction {
                flow,
                signature,
                cluster: cluster.clone(),
                label: label.to_string(),
                status: TxStatus::Rejected {
                    error: text.clone(),
                },
            });
        }
        Err(SendFailure::Failed(text))
    }

    /// What the newest notice of `signature` says became of it.
    fn noticed(&self, signature: &TxId) -> Option<TxStatus> {
        let notices = self.core.slices().notices.get();
        notices
            .items()
            .iter()
            .find_map(|notice| match &notice.kind {
                NoticeKind::Transaction {
                    signature: known,
                    status,
                    ..
                } if known == signature => Some(status.clone()),
                _ => None,
            })
    }

    /// Whether a notice is waiting for what becomes of `signature`.
    fn is_followed(&self, signature: &TxId) -> bool {
        self.noticed(signature) == Some(TxStatus::Sent)
    }

    /// Whether `signature` went out before, and what became of it is not known.
    fn may_have_landed(&self, signature: &TxId) -> bool {
        matches!(
            self.noticed(signature),
            Some(TxStatus::Sent | TxStatus::Unknown)
        )
    }

    /// A notice for `signature`, unless this is the same one sent again, its
    /// place in the history, and the tracker on it.
    #[allow(clippy::too_many_arguments)]
    fn follow_sent(
        &self,
        rpc: Arc<dyn SolanaRpc>,
        flow: FlowId,
        signature: TxId,
        wire: &[u8],
        label: &str,
        cluster: &Cluster,
        last_valid_height: Option<u64>,
    ) {
        self.record_in_history(signature, wire, label, cluster);
        if !self.is_followed(&signature) {
            self.core.notices_push(NoticeKind::Transaction {
                flow,
                signature,
                cluster: cluster.clone(),
                label: label.to_string(),
                status: TxStatus::Sent,
            });
        }
        let deadline = self.tracker.fresh_deadline();
        self.tracker
            .follow(rpc, cluster, signature, last_valid_height, deadline);
    }
}

impl Submitter {
    /// Watch the node for the transactions in `returned`, each with its flow,
    /// which went back to `origin`, a site that may send them itself. One
    /// that lands gets a transaction notice and is tracked as if sent here;
    /// one that does not gets a notice saying so. Answers whether each
    /// signed one landed.
    pub async fn watch_site_send(
        &self,
        rpc: Arc<dyn SolanaRpc>,
        returned: &[(Vec<u8>, FlowId)],
        origin: &str,
        cluster: &Cluster,
    ) -> Vec<(TxId, bool)> {
        let watched: Vec<(TxId, FlowId, &[u8])> = returned
            .iter()
            .filter_map(|(wire, flow)| Some((id_of(wire)?, *flow, wire.as_slice())))
            .collect();
        let signatures: Vec<TxId> = watched.iter().map(|(signature, ..)| *signature).collect();
        let clock = self.core.ports().clock.clone();
        let landed = watch_landed(
            rpc.as_ref(),
            &signatures,
            SITE_SEND_WINDOW,
            SITE_SEND_POLL,
            |every| clock.sleep(every),
        )
        .await;
        for (&(signature, flow, wire), &landed) in watched.iter().zip(&landed) {
            let (label, status) = if landed {
                TxLog {
                    flow,
                    wire,
                    cluster: Some(cluster),
                }
                .log_sent(&signature.to_string());
                (format!("Sent by {origin}"), TxStatus::Sent)
            } else {
                (format!("Returned to {origin}"), TxStatus::NotSent)
            };
            self.core.notices_push(NoticeKind::Transaction {
                flow,
                signature,
                cluster: cluster.clone(),
                label,
                status,
            });
            if landed {
                self.record_in_history(signature, wire, &format!("Sent by {origin}"), cluster);
                let deadline = self.tracker.fresh_deadline();
                self.tracker
                    .follow(rpc.clone(), cluster, signature, None, deadline);
            }
        }
        signatures.into_iter().zip(landed).collect()
    }
}

impl Submitter {
    /// Put a transaction sent from here in the history at once, read from
    /// `wire`, under the wallets it names. The tracker settles its outcome.
    fn record_in_history(&self, signature: TxId, wire: &[u8], label: &str, cluster: &Cluster) {
        let named = parse_wire(wire)
            .map(|view| view.static_keys)
            .unwrap_or_default();
        let addresses: Vec<_> = wallet_addresses(&self.core.slices().wallets.get())
            .into_iter()
            .filter(|address| named.contains(address))
            .collect();
        let now = (self.core.ports().clock.now_ms() / 1000) as i64;
        self.core.history_deferred("history_sent", |history| {
            history.record_sent(signature, cluster, wire, addresses, label, now);
            true
        });
    }
}

impl TxSubmit for Submitter {
    fn submit(
        &self,
        rpc: Arc<dyn SolanaRpc>,
        wire: Vec<u8>,
        flow: FlowId,
        label: String,
        cluster: Cluster,
        last_valid_height: Option<u64>,
    ) -> SubmitFut {
        // On the core's spawner, not in the caller's scope: a screen that
        // closes while the node answers would otherwise drop the send, and a
        // transaction that landed would get no notice and no tracking.
        let this = self.clone();
        let (reply, answer) = oneshot::channel();
        self.core.ports().spawner.spawn(Box::pin(async move {
            let sent = this
                .send(rpc, &wire, flow, &label, &cluster, last_valid_height)
                .await;
            let _ = reply.send(sent);
        }));
        Box::pin(async move {
            answer
                .await
                .unwrap_or_else(|_| Err(SendFailure::Failed("the submit task stopped".into())))
        })
    }

    fn watch_site_send(
        &self,
        rpc: Arc<dyn SolanaRpc>,
        returned: Vec<(Vec<u8>, FlowId)>,
        origin: String,
        cluster: Cluster,
    ) -> SiteSendFut {
        // On the core's spawner, like a send: the notices come whether or
        // not the screen that asked is still open.
        let this = self.clone();
        let (reply, answer) = oneshot::channel();
        self.core.ports().spawner.spawn(Box::pin(async move {
            let landed = this
                .watch_site_send(rpc, &returned, &origin, &cluster)
                .await;
            let _ = reply.send(landed);
        }));
        Box::pin(async move { answer.await.unwrap_or_default() })
    }
}

/// The id `wire` is on chain by, once its fee payer has signed: that
/// signature, or for a v2 transaction the hash of its message.
fn id_of(wire: &[u8]) -> Option<TxId> {
    parse_wire(wire).ok()?.id()
}
