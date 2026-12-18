//! From a wallet to the key that signs for it, and who pays.
//!
//! A hot wallet signs for itself, and so does a typed signer, a key of
//! another scheme at the address SIMD-0759 gives it. A hardware wallet is signed for on a device
//! connected here, once the user confirms on it. An offline wallet is signed
//! for on another device. A programmatic signer is signed for by its authority key, which is
//! a wallet of its own or, for a Vector account, may be kept in the signer's
//! record. A Squads multisig is acted on by one of its members, which may
//! itself be a programmatic signer. So the longest chain is
//!
//! ```text
//! Squads multisig  →  programmatic signer  →  hot key
//! ```
//!
//! and the fee payer is a separate question: the key at the end of the chain
//! may hold no funds at all.

use crate::cluster::Cluster;
use crate::ids::WalletId;
use crate::keys::typed::TypedSigners;
use crate::wallets::hardware::HardwareVendor;
use crate::wallets::programmatic::programmatic_signer_address;
use crate::wallets::record::{Authority, Protocol, SquadAbsence, WalletKind, WalletRecord};
use crate::wallets::squads::Squad;
use crate::wallets::typed_signer::typed_signers_of;
use crate::wallets::vector::SchemeId;
use solana_pubkey::Pubkey;
use thiserror::Error;

#[cfg(test)]
mod tests;

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum RouteStep {
    /// A multisig, acted on as `member`.
    Squads {
        wallet: WalletId,
        squad: Squad,
        vault: Pubkey,
        member: Pubkey,
    },
    /// A programmatic signer: `authority` signs a message, `address` acts.
    Programmatic {
        wallet: WalletId,
        authority: Pubkey,
        address: Pubkey,
        nonce: Option<Pubkey>,
    },
    /// A Vector account: the key that controls it signs the message of the
    /// transaction's advance, its verifier checks that in a `Verify`, and the
    /// wallet acts as `account`'s system PDA.
    Vector {
        wallet: WalletId,
        scheme: SchemeId,
        account: Pubkey,
    },
    /// A key in this vault that signs the transaction: an Ed25519 key, or
    /// a typed signer at its address, which signs a v2 transaction.
    Key { wallet: WalletId, pubkey: Pubkey },
    /// A key on a hardware wallet of this vault: a device connected here
    /// signs once the user confirms on it.
    DeviceKey {
        wallet: WalletId,
        pubkey: Pubkey,
        vendor: HardwareVendor,
    },
    /// A key in this vault that is no wallet of its own: it is kept in the
    /// record of the one account it controls, and has no address.
    HeldKey { wallet: WalletId },
    /// A key kept somewhere else. Its signature has to be brought in.
    OutsideKey { pubkey: Pubkey },
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SigningRoute {
    /// The address that acts: where the funds are and what programs see.
    pub address: Pubkey,
    /// From the wallet itself down to the key that signs.
    pub steps: Vec<RouteStep>,
    /// The wallet that pays fees and signs the transaction that reaches the
    /// chain: a hot wallet, or an offline one whose signature is brought in
    /// from the device that holds its key. `None` when none is set and the
    /// key at the end of the chain is not on this device.
    pub fee_payer: Option<(WalletId, Pubkey)>,
    /// The durable nonce a new transaction lives on: set for an offline
    /// wallet that signs for itself and has one. A chain through a
    /// programmatic signer, a Vector account or a multisig has its own
    /// ordering and leaves this `None`. Deprecated once the programmatic
    /// signer or Vector is on mainnet.
    pub durable_nonce: Option<Pubkey>,
    /// The typed signers among the wallets the route was resolved in
    /// (SIMD-0759): what a transaction for this wallet is built with, so
    /// that it is a v2 one when its fee payer or the key that signs is a
    /// typed signer, and the v1 one it always was otherwise.
    pub typed: TypedSigners,
}

impl SigningRoute {
    /// The key at the end of the chain.
    pub fn signing_key(&self) -> Option<Pubkey> {
        match self.steps.last()? {
            RouteStep::Key { pubkey, .. }
            | RouteStep::DeviceKey { pubkey, .. }
            | RouteStep::OutsideKey { pubkey } => Some(*pubkey),
            _ => None,
        }
    }

    /// Every step can be signed on this device.
    pub fn is_local(&self) -> bool {
        matches!(
            self.steps.last(),
            Some(RouteStep::Key { .. } | RouteStep::DeviceKey { .. } | RouteStep::HeldKey { .. })
        )
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum RouteError {
    #[error("That wallet is no longer in the vault.")]
    UnknownWallet,
    #[error("Choose which wallet acts as a member of {0}.")]
    NoMember(String),
    #[error("{member} is not a member of {squad}.")]
    NotAMember { squad: String, member: String },
    #[error("A multisig cannot be the member of a multisig here. Pick a hot wallet or a programmatic signer.")]
    NestedSquads,
    #[error("{0} is set as a fee payer but is not a key. Pick a hot, hardware or offline wallet.")]
    FeePayerNotAKey(String),
    #[error("{0} cannot sign: the passphrase kept with it does not make its address.")]
    WrongKey(String),
    #[error("{0} is not created yet: its transaction was not seen on chain.")]
    NotCreated(String),
    #[error("{0} is not on this network.")]
    NotHere(String),
    #[error(
        "{wallet} is {} {scheme} key, which signs only for its own address. Pick an Ed25519 key.",
        article(scheme)
    )]
    NotEd25519 {
        wallet: String,
        scheme: &'static str,
    },
    /// The fee payer is a key's own wallet (SIMD-0759), which signs v2
    /// transactions, on a network that does not take them: what it paid
    /// for would be built and signed, and refused by the node.
    #[error("{payer} pays the fees here, and it cannot on this network, which does not take {scheme} signatures yet (SIMD-0759). Choose another fee payer in the wallet's Settings.")]
    PayerNotTaken { payer: String, scheme: &'static str },
    #[error("These wallets refer to each other in a loop.")]
    Loop,
    #[error("{0} keeps its authority key in its own record, which only a Vector wallet can.")]
    HeldAuthority(String),
}

/// "a" or "an" before a scheme's name.
fn article(scheme: &str) -> &'static str {
    SchemeId::ALL
        .into_iter()
        .find(|known| known.label() == scheme)
        .map_or("a", SchemeId::article)
}

/// Refuses `route` when the wallet that pays its fees is a typed signer and
/// `cluster` does not take v2 transactions: the transaction would be v2,
/// and the node would refuse it once it was signed. Said when the route is
/// resolved, before anything is built.
pub fn refuse_payer_not_taken(
    wallets: &[WalletRecord],
    route: &SigningRoute,
    cluster: &Cluster,
) -> Result<(), RouteError> {
    if cluster.takes_typed_signers() {
        return Ok(());
    }
    let payer = route.fee_payer.and_then(|(id, _)| {
        let wallet = wallets.iter().find(|wallet| wallet.id == id)?;
        Some((wallet, wallet.kind.typed_signer()?.scheme))
    });
    match payer {
        Some((wallet, scheme)) => Err(RouteError::PayerNotTaken {
            payer: wallet.label.clone(),
            scheme: scheme.label(),
        }),
        None => Ok(()),
    }
}

/// Resolve how `id` signs and who pays.
///
/// The fee payer is the first one set along the chain, starting at `id`. When
/// none is set, the key at the end of the chain pays, if this vault holds it.
pub fn signing_route(wallets: &[WalletRecord], id: WalletId) -> Result<SigningRoute, RouteError> {
    let find = |id: WalletId| {
        wallets
            .iter()
            .find(|wallet| wallet.id == id)
            .ok_or(RouteError::UnknownWallet)
    };

    let first = find(id)?;
    match first.kind.squad_absence() {
        Some(SquadAbsence::Pending) => return Err(RouteError::NotCreated(first.label.clone())),
        Some(SquadAbsence::Elsewhere) => return Err(RouteError::NotHere(first.label.clone())),
        None => {}
    }
    let address = first.address().ok_or(RouteError::UnknownWallet)?;
    let mut steps = Vec::new();
    let mut chosen_payer = None;
    let mut current = first;
    loop {
        if steps.len() > wallets.len() {
            return Err(RouteError::Loop);
        }
        if chosen_payer.is_none() {
            chosen_payer = current.kind.fee_payer();
        }
        match &current.kind {
            kind if kind.wrong_key() => {
                return Err(RouteError::WrongKey(current.label.clone()));
            }
            // A typed signer signs for itself and nobody else: it is no
            // Ed25519 key, so it is not the authority of a programmatic
            // signer or a Vector wallet, nor a member of a multisig.
            WalletKind::TypedSigner { scheme, .. } if !steps.is_empty() => {
                return Err(RouteError::NotEd25519 {
                    wallet: current.label.clone(),
                    scheme: scheme.label(),
                });
            }
            // Its key is on another device: what it signs is handed there.
            WalletKind::TypedSigner {
                elsewhere: true, ..
            } => {
                let pubkey = current.address().ok_or(RouteError::UnknownWallet)?;
                steps.push(RouteStep::OutsideKey { pubkey });
                break;
            }
            WalletKind::Keypair { .. }
            | WalletKind::Seed { .. }
            | WalletKind::TypedSigner { .. } => {
                let pubkey = current.address().ok_or(RouteError::UnknownWallet)?;
                steps.push(RouteStep::Key {
                    wallet: current.id,
                    pubkey,
                });
                break;
            }
            WalletKind::Offline { pubkey, .. } => {
                steps.push(RouteStep::OutsideKey { pubkey: *pubkey });
                break;
            }
            WalletKind::Hardware { pubkey, vendor, .. } => {
                steps.push(RouteStep::DeviceKey {
                    wallet: current.id,
                    pubkey: *pubkey,
                    vendor: *vendor,
                });
                break;
            }
            WalletKind::Programmatic {
                protocol: Protocol::Ed25519Signer { authority, nonce },
                authority: held_by,
                ..
            } => {
                steps.push(RouteStep::Programmatic {
                    wallet: current.id,
                    authority: *authority,
                    address: programmatic_signer_address(authority),
                    nonce: *nonce,
                });
                match held_by {
                    Authority::Wallet { wallet } => current = find(*wallet)?,
                    Authority::Outside => {
                        steps.push(RouteStep::OutsideKey { pubkey: *authority });
                        break;
                    }
                    Authority::Held { .. } => {
                        return Err(RouteError::HeldAuthority(current.label.clone()))
                    }
                }
            }
            WalletKind::Programmatic {
                protocol: Protocol::Vector { scheme, .. },
                authority: held_by,
                ..
            } => {
                steps.push(RouteStep::Vector {
                    wallet: current.id,
                    scheme: *scheme,
                    account: current.vector_account().ok_or(RouteError::UnknownWallet)?,
                });
                match held_by {
                    Authority::Wallet { wallet } => current = find(*wallet)?,
                    Authority::Held { .. } => {
                        steps.push(RouteStep::HeldKey { wallet: current.id });
                        break;
                    }
                    // A key of another scheme is no address, so there is no
                    // key to name: the chain ends at the account.
                    Authority::Outside => break,
                }
            }
            WalletKind::Squads {
                vault,
                members,
                member_wallet,
                ..
            } => {
                if !steps.is_empty() {
                    return Err(RouteError::NestedSquads);
                }
                let member_wallet =
                    member_wallet.ok_or_else(|| RouteError::NoMember(current.label.clone()))?;
                let next = find(member_wallet)?;
                let member = next.address().ok_or(RouteError::UnknownWallet)?;
                // An empty list means the members were never read from the chain.
                if !members.is_empty() && !members.contains(&member) {
                    return Err(RouteError::NotAMember {
                        squad: current.label.clone(),
                        member: next.label.clone(),
                    });
                }
                steps.push(RouteStep::Squads {
                    wallet: current.id,
                    squad: current.kind.squad().expect("a squads wallet"),
                    vault: *vault,
                    member,
                });
                current = next;
            }
        }
    }

    let fee_payer = match chosen_payer {
        Some(payer) => {
            let wallet = find(payer)?;
            if !wallet.kind.can_pay() {
                return Err(RouteError::FeePayerNotAKey(wallet.label.clone()));
            }
            wallet.address().map(|pubkey| (wallet.id, pubkey))
        }
        None => match steps.last() {
            Some(
                RouteStep::Key { wallet, pubkey } | RouteStep::DeviceKey { wallet, pubkey, .. },
            ) => Some((*wallet, *pubkey)),
            _ => None,
        },
    };

    // Only a key that signs the transaction itself advances its nonce.
    let durable_nonce = match steps.as_slice() {
        [RouteStep::OutsideKey { .. } | RouteStep::DeviceKey { .. }] => first.kind.durable_nonce(),
        _ => None,
    };

    Ok(SigningRoute {
        address,
        steps,
        fee_payer,
        durable_nonce,
        typed: typed_signers_of(wallets),
    })
}
