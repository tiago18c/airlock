//! Keys: deriving them from a seed phrase, reading a pasted one, and signing.

pub(crate) mod derive;
pub(crate) mod signer;
pub(crate) mod typed;

pub use derive::{
    concrete_path, derive_batch, new_phrase, path_has_wildcard, secret_seed_from_import,
    sub_account_of, sub_account_path, Bip39Seed, DerivedAccount, DERIVE_BATCH,
    SOLANA_PATH_TEMPLATE,
};
pub use signer::{KeypairSigner, MlDsa44Signer, WalletSigner, ML_DSA_44_PRIVATE_KEY_LEN};
pub use typed::TypedSigners;
