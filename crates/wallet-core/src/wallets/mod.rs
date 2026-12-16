//! The wallets of this device: what each one is, what the vault holds, how
//! each signs, and the programs behind the ones that are more than a key.

pub mod adapt;
pub(crate) mod enroll;
pub mod hardware;
pub(crate) mod import;
pub(crate) mod listing;
pub(crate) mod offered;
pub mod offline_nonce;
pub mod programmatic;
pub mod proposals;
pub(crate) mod record;
mod record_keys;
mod record_kind;
#[cfg(test)]
mod record_tests;
pub mod refill;
pub mod relay;
pub(crate) mod roster;
pub(crate) mod route;
pub(crate) mod seed_adopt;
pub(crate) mod seed_names;
pub(crate) mod seed_ops;
pub(crate) mod seed_paths;
pub(crate) mod seed_rows;
pub mod seed_status;
pub(crate) mod seed_subs;
pub(crate) mod seeds;
pub mod shared_keys;
pub mod squads;
pub mod stake;
pub mod typed_signer;
pub(crate) mod vault;
pub mod vector;
mod vector_wallets;

pub use enroll::{enroll, enroll_noting, EnrollError};
pub use hardware::{BadVersion, DeviceSeen, HardwareVendor, PathScheme, Version, PATH_SCHEMES};
pub use import::NewSigner;
pub use listing::WalletListStore;
pub use offered::{first_offered, offer, Offer, Offered};
pub use record::{
    Authority, KeyPhrase, OfflinePath, Protocol, PublicBytes, SquadAbsence, VectorSettings,
    WalletClass, WalletKind, WalletRecord,
};
pub use roster::{
    acting_wallet, name_offline_wallet, name_signers, refresh_targets, shareable_accounts,
    signer_of, RosterError, ShareableAccount, WalletSummary,
};
pub use route::{refuse_payer_not_taken, signing_route, RouteError, RouteStep, SigningRoute};
pub use seed_names::{default_label, follow_in_book, number_label, Relabelled};
pub use seed_ops::{SeedWallets, SEED_SCHEMES};
pub use seed_paths::of_no_number;
pub use seed_rows::{key_kinds, key_order};
pub use seed_subs::sub_label;
pub use seeds::{SchemeKey, SeedKind, SeedMark, SeedRecord, SeedSource, SubAccount};
pub use vault::{Vault, VaultData};
