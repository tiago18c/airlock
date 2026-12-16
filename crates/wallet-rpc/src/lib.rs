//! Everything the app asks a Solana node.
//!
//! [`Rpc`] is one client for one node. Underneath it is Agave's
//! `solana-client` on desktop and a small JSON-RPC client of our own in a
//! browser. Each backend answers in the types of `wallet-core`, so nothing
//! above this crate knows which one is in use. This crate only asks and
//! translates: what the app does with the answers is in `wallet-flows`.
//!
//! A v2 transaction (SIMD-0759) is not named by a signature, and no client
//! reads one. [`v2`] asks about it by its bytes and its id, and [`naming`]
//! holds every guess about how a node writes that id.

#[cfg(not(target_arch = "wasm32"))]
#[path = "activity_native.rs"]
mod activity;
#[cfg(target_arch = "wasm32")]
#[path = "activity_web.rs"]
mod activity;
#[cfg(not(target_arch = "wasm32"))]
#[path = "native.rs"]
mod backend;
#[cfg(target_arch = "wasm32")]
#[path = "web.rs"]
mod backend;
mod convert;
pub mod naming;
mod v2;
/// The browser's backend, for its tests.
#[cfg(all(test, not(target_arch = "wasm32")))]
mod web;
#[cfg(all(test, not(target_arch = "wasm32")))]
mod web_tests;

pub use activity::{subscribe_activity, ActivityStream};
pub use naming::{TxNameForm, TxNaming};

use backend::Backend;
use solana_hash::Hash;
use solana_pubkey::Pubkey;
use std::sync::Arc;
use std::time::Duration;
use wallet_core::simulate::{SimulationReply, SimulationRequest};
use wallet_core::stake::{EpochInfo, StakeReward};
use wallet_core::{
    AddressSignature, DiscoveredTokenAccount, LandedTx, RawAccount, RpcError, SignatureStatus,
    SolanaRpc, TxId, TOKEN_2022_PROGRAM_ID, TOKEN_PROGRAM_ID,
};

/// How long the probe that decides online or offline may take.
const PROBE_TIMEOUT: Duration = Duration::from_secs(8);
/// How long any other request may take.
const RPC_TIMEOUT: Duration = Duration::from_secs(30);

/// A node answers for at most this many accounts in one request.
const ACCOUNTS_PER_REQUEST: usize = 100;

/// What the node's WebSocket told about a watched address, at the confirmed
/// commitment.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Activity {
    /// A transaction mentions the address.
    Transaction {
        address: Pubkey,
        /// The transaction, as the node names it.
        signature: String,
        /// The transaction landed but failed.
        failed: bool,
        slot: u64,
    },
    /// The address's balance changed. An account that is gone holds nothing.
    Balance {
        address: Pubkey,
        lamports: u64,
        slot: u64,
    },
}

impl Activity {
    pub fn address(&self) -> Pubkey {
        match self {
            Self::Transaction { address, .. } | Self::Balance { address, .. } => *address,
        }
    }

    /// The slot the node told this at.
    pub fn slot(&self) -> u64 {
        match self {
            Self::Transaction { slot, .. } | Self::Balance { slot, .. } => *slot,
        }
    }
}

/// A client for the node at one URL. Cloning it shares the connection.
#[derive(Clone)]
pub struct Rpc {
    url: Arc<str>,
    backend: Arc<Backend>,
    /// How this node names v2 transactions, as far as it has shown.
    naming: Arc<TxNaming>,
}

impl Rpc {
    pub fn connect(url: &str) -> Self {
        Self {
            url: url.into(),
            backend: Arc::new(Backend::new(url, RPC_TIMEOUT)),
            naming: TxNaming::of_node(url),
        }
    }

    /// How this node names v2 transactions, as far as it has shown: what
    /// it answered a send with, and the form it is known to take.
    pub fn naming(&self) -> &TxNaming {
        &self.naming
    }

    /// Any request, by its method and parameters, answered with the node's
    /// `result` as it wrote it. For what [`SolanaRpc`] does not ask, and for
    /// a test that has to see a node's own words.
    pub async fn raw(
        &self,
        method: &'static str,
        params: serde_json::Value,
    ) -> Result<serde_json::Value, RpcError> {
        self.backend.raw(v2::Raw::Other(method), params).await
    }

    pub fn url(&self) -> &str {
        &self.url
    }

    /// `getGenesisHash` against `url`, with a short timeout. An answer means
    /// the node is reachable. A timeout or any other failure means it is not.
    pub async fn probe(url: &str) -> Result<Hash, RpcError> {
        Backend::new(url, PROBE_TIMEOUT).genesis_hash().await
    }
}

#[cfg_attr(not(target_arch = "wasm32"), async_trait::async_trait)]
#[cfg_attr(target_arch = "wasm32", async_trait::async_trait(?Send))]
impl SolanaRpc for Rpc {
    async fn get_balance(&self, pubkey: &Pubkey) -> Result<u64, RpcError> {
        self.backend.balance(pubkey).await
    }

    async fn get_account(&self, pubkey: &Pubkey) -> Result<Option<RawAccount>, RpcError> {
        self.backend.account(pubkey).await
    }

    async fn get_accounts(&self, pubkeys: &[Pubkey]) -> Result<Vec<Option<RawAccount>>, RpcError> {
        let mut out = Vec::with_capacity(pubkeys.len());
        for batch in pubkeys.chunks(ACCOUNTS_PER_REQUEST) {
            out.extend(self.backend.accounts(batch).await?);
        }
        Ok(out)
    }

    /// A `dataSlice` of each account and the length the node gives beside it.
    async fn get_account_heads(
        &self,
        pubkeys: &[Pubkey],
        len: usize,
    ) -> Result<Vec<Option<(RawAccount, usize)>>, RpcError> {
        let mut out = Vec::with_capacity(pubkeys.len());
        for batch in pubkeys.chunks(ACCOUNTS_PER_REQUEST) {
            let heads = self.backend.account_heads(batch, len).await?;
            // A node that does not say how long an account is: read it
            // whole.
            let no_length: Vec<Pubkey> = batch
                .iter()
                .zip(&heads)
                .filter(|(_, head)| matches!(head, Some(None)))
                .map(|(pubkey, _)| *pubkey)
                .collect();
            let mut whole = if no_length.is_empty() {
                Vec::new()
            } else {
                self.backend.accounts(&no_length).await?
            }
            .into_iter();
            for head in heads {
                out.push(match head {
                    None => None,
                    Some(Some(head)) => Some(head),
                    Some(None) => whole.next().flatten().map(|mut account| {
                        let full = account.data.len();
                        account.data.truncate(len);
                        (account, full)
                    }),
                });
            }
        }
        Ok(out)
    }

    async fn get_lamports(&self, pubkeys: &[Pubkey]) -> Result<Vec<Option<u64>>, RpcError> {
        Ok(self.get_lamports_since(pubkeys, 0).await?.1)
    }

    async fn get_lamports_since(
        &self,
        pubkeys: &[Pubkey],
        min_slot: u64,
    ) -> Result<(u64, Vec<Option<u64>>), RpcError> {
        let mut out = Vec::with_capacity(pubkeys.len());
        let mut slot = u64::MAX;
        for batch in pubkeys.chunks(ACCOUNTS_PER_REQUEST) {
            let (answered, lamports) = self.backend.lamports(batch, min_slot).await?;
            slot = slot.min(answered);
            out.extend(lamports);
        }
        Ok((if out.is_empty() { min_slot } else { slot }, out))
    }

    async fn get_token_accounts_by_owner(
        &self,
        owner: &Pubkey,
    ) -> Result<Vec<DiscoveredTokenAccount>, RpcError> {
        self.get_token_accounts_by_owner_since(owner, 0).await
    }

    async fn get_token_accounts_by_owner_since(
        &self,
        owner: &Pubkey,
        min_slot: u64,
    ) -> Result<Vec<DiscoveredTokenAccount>, RpcError> {
        let mut out = Vec::new();
        for program in [TOKEN_PROGRAM_ID, TOKEN_2022_PROGRAM_ID] {
            out.extend(
                self.backend
                    .token_accounts(owner, program, min_slot)
                    .await?,
            );
        }
        Ok(out)
    }

    async fn get_program_accounts(
        &self,
        program: &Pubkey,
        data_size: u64,
        offset: usize,
        address: &Pubkey,
    ) -> Result<Vec<(Pubkey, RawAccount)>, RpcError> {
        self.backend
            .program_accounts(program, data_size, offset, address)
            .await
    }

    async fn get_latest_blockhash(&self) -> Result<Hash, RpcError> {
        self.backend.latest_blockhash().await
    }

    async fn get_latest_blockhash_with_height(&self) -> Result<(Hash, u64), RpcError> {
        self.backend.latest_blockhash_with_height().await
    }

    async fn get_block_height(&self) -> Result<u64, RpcError> {
        self.backend.block_height().await
    }

    async fn is_blockhash_valid(&self, blockhash: &Hash) -> Result<bool, RpcError> {
        self.backend.blockhash_valid(blockhash).await
    }

    async fn send_transaction(&self, wire: &[u8]) -> Result<TxId, RpcError> {
        if v2::is_v2(wire) {
            return v2::send(&self.backend, &self.naming, wire).await;
        }
        self.backend.send(wire).await.map(TxId::Signature)
    }

    /// The transactions named by a signature are asked about together, as
    /// ever. A v2 transaction is asked about on its own, by the names
    /// [`naming`] gives.
    async fn get_signature_statuses(
        &self,
        signatures: &[TxId],
    ) -> Result<Vec<Option<SignatureStatus>>, RpcError> {
        let by_signature: Vec<_> = signatures.iter().filter_map(TxId::signature).collect();
        let mut answered = if by_signature.is_empty() {
            Vec::new()
        } else {
            self.backend.signature_statuses(&by_signature).await?
        }
        .into_iter();
        let mut out = Vec::with_capacity(signatures.len());
        for id in signatures {
            out.push(match id {
                TxId::Signature(_) => answered.next().flatten(),
                TxId::MessageHash(hash) => v2::status(&self.backend, &self.naming, hash).await?,
            });
        }
        Ok(out)
    }

    /// As [`Self::get_signature_statuses`]. The slot is the earliest any of
    /// them was answered at.
    async fn search_signature_statuses(
        &self,
        signatures: &[TxId],
    ) -> Result<(u64, Vec<Option<SignatureStatus>>), RpcError> {
        let by_signature: Vec<_> = signatures.iter().filter_map(TxId::signature).collect();
        let (mut slot, answered) = if by_signature.is_empty() {
            (u64::MAX, Vec::new())
        } else {
            self.backend
                .search_signature_statuses(&by_signature)
                .await?
        };
        let mut answered = answered.into_iter();
        let mut out = Vec::with_capacity(signatures.len());
        for id in signatures {
            out.push(match id {
                TxId::Signature(_) => answered.next().flatten(),
                TxId::MessageHash(hash) => {
                    let (at, status) = v2::search(&self.backend, &self.naming, hash).await?;
                    slot = slot.min(at);
                    status
                }
            });
        }
        Ok((if out.is_empty() { 0 } else { slot }, out))
    }

    async fn get_signatures_for_address(
        &self,
        address: &Pubkey,
        limit: usize,
    ) -> Result<Vec<TxId>, RpcError> {
        self.backend
            .signatures_for_address(&self.naming, address, limit)
            .await
    }

    async fn get_address_history(
        &self,
        address: &Pubkey,
        limit: usize,
        before: Option<&TxId>,
    ) -> Result<Vec<AddressSignature>, RpcError> {
        if let Some(TxId::MessageHash(before)) = before {
            return v2::history_before(&self.backend, &self.naming, address, limit, before).await;
        }
        let before = before.and_then(TxId::signature);
        self.backend
            .address_history(&self.naming, address, limit, before.as_ref())
            .await
    }

    async fn get_landed_transaction(&self, signature: &TxId) -> Result<Option<LandedTx>, RpcError> {
        match signature {
            TxId::Signature(signature) => self.backend.landed_transaction(signature).await,
            TxId::MessageHash(hash) => v2::landed(&self.backend, &self.naming, hash).await,
        }
    }

    async fn simulate(&self, request: &SimulationRequest) -> Result<SimulationReply, RpcError> {
        if v2::is_v2(&request.wire) {
            return v2::simulate(&self.backend, request).await;
        }
        self.backend.simulate(request).await
    }

    async fn get_epoch_info(&self) -> Result<EpochInfo, RpcError> {
        self.backend.epoch_info().await
    }

    async fn get_rent_exemption(&self, data_len: usize) -> Result<u64, RpcError> {
        self.backend.rent_exemption(data_len).await
    }

    async fn get_stake_minimum_delegation(&self) -> Result<u64, RpcError> {
        self.backend.stake_minimum_delegation().await
    }

    async fn get_stake_rewards(
        &self,
        accounts: &[Pubkey],
        epoch: u64,
    ) -> Result<Vec<StakeReward>, RpcError> {
        self.backend.inflation_rewards(accounts, epoch).await
    }
}

#[cfg(all(test, not(target_arch = "wasm32")))]
mod tests;
