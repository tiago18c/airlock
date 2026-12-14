//! Optional network capability for panes that have an online form.

use std::sync::Arc;

use dioxus::prelude::*;
use wallet_core::{RpcError, SeedId, SeedKind, SolanaRpc};

use crate::state::session::Session;
use crate::state::slices::NetworkStatus;

/// Access to the node: status and an RPC client. Provided by the online shell.
#[derive(Clone, Copy)]
pub struct Network {
    session: Session,
}

impl Network {
    pub fn new(session: Session) -> Self {
        Self { session }
    }

    pub fn status(&self) -> Arc<NetworkStatus> {
        (self.session.network)()
    }

    pub fn rpc(&self) -> Result<Arc<dyn SolanaRpc>, RpcError> {
        self.session.rpc()
    }

    /// What the chain has where each kind of number `sub` of the account
    /// would be, in one read (`wallet_flows::seeds::read_status`). Vector
    /// kinds are listed only while Vector wallets are offered. A screen calls
    /// it once per sub-account and keeps what it gives. The offline build
    /// has no network, so no such call.
    pub async fn seed_status(
        &self,
        seed: SeedId,
        sub: u32,
    ) -> Result<Vec<wallet_flows::seeds::KindStatus>, String> {
        let open = self
            .session
            .seed_sub(seed, sub)
            .ok_or("That sub-account is not open.")?;
        let vector = self.session.vector_offered();
        let program = wallet_core::vector::PROGRAM_ID;
        // An ML-DSA-44 key is 20 KB to expand into its address.
        let candidates = crate::rt::off_the_window(move || {
            wallet_core::seed_status::candidates(&open, &program)
        })
        .await
        .map_err(|err| err.to_string())?;
        let candidates: Vec<_> = candidates
            .into_iter()
            .filter(|candidate| match candidate.kind {
                SeedKind::Key | SeedKind::Signer => true,
                SeedKind::Vector { .. } => vector,
            })
            .collect();
        let rpc = self.rpc().map_err(|err| err.to_string())?;
        wallet_flows::seeds::read_status(rpc.as_ref(), &program, &candidates)
            .await
            .map_err(|err| err.to_string())
    }
}

/// The network capability, when this shell provides one.
pub fn use_network() -> Option<Network> {
    use_context::<Option<Network>>()
}

/// Whether this is an app with no network at all: Airlock Offline, or the
/// phone's offline mode. Its shell provides `None` for the network; one that
/// provides nothing (a test) is not taken for offline.
pub fn use_offline_build() -> bool {
    try_use_context::<Option<Network>>().is_some_and(|network| network.is_none())
}
