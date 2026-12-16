//! Sending what a site asked to have signed and sent. The site gets the
//! signature of what went out, which is the rebuilt transaction when it had to
//! be rebuilt, not the one it sent.

use app_core::bridge::SendPlan;
use app_core::FlowId;
use bridge_protocol::reply::SendError;
use dioxus::prelude::*;
use wallet_core::{parse_wire, TxFormat, TxId};
use wallet_flows::send::{
    send_each, wait_for_commitment, SendFailure, COMMITMENT_POLL, COMMITMENT_TIMEOUT,
};

use super::{sentence, spawn_app_task};
use crate::state::session::Session;

/// Why `wires` cannot go out as they are.
fn missing_signature(wires: &[(Vec<u8>, FlowId)]) -> Option<String> {
    wires.iter().enumerate().find_map(|(index, (wire, _))| {
        let complete = parse_wire(wire)
            .is_ok_and(|view| (0..view.num_required_signatures).all(|slot| view.slot_valid(slot)));
        (!complete).then(|| {
            format!(
                "Transaction {} still needs a signature, so it cannot be sent.",
                index + 1
            )
        })
    })
}

/// Why `wires` would not land, as the node has their Vector accounts now: an
/// account moved by `Migrate`, or still being created, since the request
/// was signed (`refuse_moved_signers`). A node that cannot answer refuses
/// nothing: sending asks it again.
async fn moved_in(rpc: &dyn wallet_core::SolanaRpc, wires: &[(Vec<u8>, FlowId)]) -> Option<String> {
    for (wire, _) in wires {
        let Ok(tx) = wallet_core::decode_v1_like_transaction(wire) else {
            continue;
        };
        if let Err(why) = wallet_flows::vector::refuse_moved_signers(rpc, &tx, &[]).await {
            return Some(why);
        }
    }
    None
}

/// Why `wires` cannot be sent for a site: one of them is a v2 transaction
/// (SIMD-0759), as a transaction whose fee payer is an ML-DSA-44 key's own
/// wallet is. A site is answered with the signature a transaction is named
/// by, 64 bytes, and a v2 transaction is named by no signature. Nothing is
/// made up to stand for one: it is refused before anything goes out.
fn not_named_by_a_signature(wires: &[(Vec<u8>, FlowId)]) -> Option<String> {
    wires
        .iter()
        .any(|(wire, _)| parse_wire(wire).is_ok_and(|view| view.format == TxFormat::V2))
        .then(|| {
            "This is a v2 transaction (SIMD-0759), which is named by no signature, and a site is answered with the signature of what was sent. Choose a fee payer that is not an ML-DSA-44 key to send it for this site."
                .to_owned()
        })
}

/// What the site hears about one transaction.
fn site_result(result: Result<TxId, SendFailure>) -> Result<[u8; 64], SendError> {
    match result {
        Ok(TxId::Signature(signature)) => Ok(signature.into()),
        // Not reached, as below: a v2 transaction is refused before it is
        // sent ([`not_named_by_a_signature`]). The site is told what is known.
        Ok(id @ TxId::MessageHash(_)) => Err(SendError::Failed(format!(
            "Sent as v2 transaction {id}, which is named by no signature."
        ))),
        Err(why @ SendFailure::Failed(_)) => Err(SendError::Failed(sentence(why))),
        Err(SendFailure::Unknown { signature, why }) => Err(match signature {
            TxId::Signature(signature) => SendError::Unknown {
                signature: signature.into(),
                why: sentence(why),
            },
            TxId::MessageHash(_) => SendError::Failed(sentence(why)),
        }),
    }
}

/// Send `items`, each a finished transaction with its flow, for request `id`,
/// and tell the site how it went. Each gets a transaction toast. An `Err` means
/// nothing went out and the request still waits.
pub fn send_for_site(
    session: &Session,
    id: &str,
    origin: &str,
    items: Vec<(Vec<u8>, FlowId)>,
) -> Result<(), String> {
    if let Some(why) = missing_signature(&items) {
        return Err(why);
    }
    if let Some(why) = not_named_by_a_signature(&items) {
        return Err(why);
    }
    let cluster = session.cluster();
    // The user may have changed the network since the modal opened.
    let chains = session
        .bridge
        .peek()
        .get(id)
        .map(|request| request.chains())
        .unwrap_or_default();
    if let Some(chain) = chains
        .iter()
        .find(|chain| cluster.differs_from_chain(chain))
    {
        return Err(format!(
            "This site is on {chain}, and Airlock is on {}. Change the network to send this.",
            cluster.name()
        ));
    }
    let rpc = session.rpc().map_err(sentence)?;
    let Some(sending) = session.command(|core| core.bridge_begin_send(id, items.len())) else {
        return Err("The site stopped waiting for this request.".into());
    };
    let plan = match sending.request.send_plan() {
        SendPlan::InOrder => wallet_flows::send::SendPlan::InOrder,
        SendPlan::Independent => wallet_flows::send::SendPlan::Independent,
        SendPlan::Serial => wallet_flows::send::SendPlan::Serial,
    };
    let commitments = sending.request.send_commitments();
    let submitter = session.submitter();
    let clock = session.core().ports().clock.clone();
    let label = format!("Sent for {origin}");
    let session = *session;
    spawn_app_task(async move {
        // Nothing goes out when one would not land: the site hears why for
        // each.
        if let Some(why) = moved_in(rpc.as_ref(), &items).await {
            let results = items
                .iter()
                .map(|_| Err(SendError::Failed(why.clone())))
                .collect();
            session.command(|core| core.bridge_send_finished(sending, results));
            return;
        }
        let results = send_each(
            plan,
            &commitments,
            |index| {
                let (wire, flow) = &items[index];
                submitter.submit(rpc.clone(), wire, *flow, &label, &cluster, None)
            },
            |signature, level| {
                let rpc = rpc.clone();
                let clock = clock.clone();
                async move {
                    wait_for_commitment(
                        rpc.as_ref(),
                        signature,
                        level,
                        COMMITMENT_TIMEOUT,
                        COMMITMENT_POLL,
                        || clock.now_ms(),
                        |every| clock.sleep(every),
                    )
                    .await
                }
            },
        )
        .await;
        let results = results.into_iter().map(site_result).collect();
        session.command(|core| core.bridge_send_finished(sending, results));
    });
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use wallet_core::WalletSigner;

    #[test]
    fn a_send_that_may_still_land_reaches_the_site_as_that() {
        let signature = wallet_core::TxId::Signature(solana_signature::Signature::from([1; 64]));
        assert_eq!(site_result(Ok(signature)), Ok([1; 64]));
        assert_eq!(
            site_result(Err(SendFailure::Failed("the node said no".into()))),
            Err(SendError::Failed("The node said no.".into()))
        );
        assert_eq!(
            site_result(Err(SendFailure::Unknown {
                signature,
                why: "it may still land".into(),
            })),
            Err(SendError::Unknown {
                signature: [1; 64],
                why: "It may still land.".into(),
            })
        );
    }

    /// A site's transaction whose Ed25519 Vector account was moved to
    /// another key since it was signed is not sent, with nothing told of it
    /// but the transaction: its account's own seed says so. The same
    /// account, not moved, goes out.
    #[tokio::test]
    async fn a_transaction_of_a_moved_vector_account_is_not_sent() {
        use wallet_flows::testing::{vector_ed25519_account, vector_transfer, FakeRpc};
        let key = wallet_core::KeypairSigner::new_random()
            .pubkey()
            .to_bytes()
            .to_vec();
        let (wire, account) = vector_transfer(&key);
        let items = [(wire, 1)];

        let rpc = FakeRpc::default().with_account(account, vector_ed25519_account(&key, &key));
        assert_eq!(moved_in(&rpc, &items).await, None);

        let rpc = FakeRpc::default().with_account(account, vector_ed25519_account(&key, &[9; 32]));
        let refused = moved_in(&rpc, &items).await.expect("moved");
        assert!(
            refused.contains("moved to another Ed25519 key"),
            "{refused}"
        );
    }

    #[test]
    fn a_transaction_goes_out_only_with_every_signature() {
        let payer = wallet_core::KeypairSigner::new_random();
        let compiled = wallet_core::compile_v1(
            payer.pubkey(),
            vec![solana_system_interface::instruction::transfer(
                &payer.pubkey(),
                &solana_pubkey::Pubkey::new_from_array([2; 32]),
                1,
            )],
            None,
            Some(solana_hash::Hash::new_from_array([1; 32])),
        )
        .unwrap();
        let unsigned = compiled.wire;
        assert!(missing_signature(&[(unsigned.clone(), 1)])
            .unwrap()
            .contains("Transaction 1"));
        assert!(missing_signature(&[(vec![1, 2, 3], 1)]).is_some());

        let view = parse_wire(&unsigned).unwrap();
        let signature = payer.try_sign_message(&view.message).unwrap();
        let signed =
            wallet_core::insert_signature(&unsigned, &payer.pubkey(), signature.as_array())
                .unwrap();
        assert_eq!(missing_signature(&[(signed, 1)]), None);
    }
}
