//! Hash-based keys made from a recovery phrase, so that a lost device's
//! keys can be made again, and the one an account holds found again.
//!
//! The tree is SLIP-0010's for a key that is a byte sequence, which
//! SLIP-0174 (a draft: <https://github.com/paxosglobal/slips/blob/fcdc257d0b7b2362f4035100cdace368dc22074b/slip-0174.md>)
//! carries over to post-quantum schemes: a standard BIP-39 seed (PBKDF2, no
//! passphrase), a master node of `HMAC-SHA512(magic, seed)` with one magic
//! string per scheme, and hardened-only children. Blueshift's Winterwallet
//! (<https://github.com/blueshift-gg/winterwallet>, `core/src/keypair.rs`
//! at `672fc67`) walks the same tree along `wallet' / parent' / child'`,
//! with `child` the number of the key and `parent` 0, and so do we:
//!
//! ```text
//! master = HMAC-SHA512("Vector XMSS seed", bip39_seed)
//!   └── wallet'  0
//!        └── parent'  0
//!             └── child'  0 for the key the account is made with, then one
//!                         more for each key it moves to
//! ```
//!
//! A Vector account verifies `solana-winternitz` keys, whose secrets are
//! sampled from a stream fed by a 32-byte seed ([`xmss_from_seed`], as for a
//! seed made at random). What that seed is depends on the
//! [`PhraseDerivation`]:
//!
//! - [`PhraseDerivation::Slip0174`], for every wallet made now: the node's
//!   key goes through SLIP-0174's key pair generation step, the counter mode
//!   KDF of NIST SP 800-108 with HMAC-SHA512 and an empty label and context,
//!   and the 32 bytes that come out are the seed. A node's key is then only
//!   ever an HMAC key, of its children and of this step.
//! - [`PhraseDerivation::NodeKey`], for wallets made by Airlock 0.4.0 and
//!   earlier: the node's key is the seed itself.
//!
//! SLIP-0174 names no stateful hash-based scheme, so the magic string is
//! ours, in its `"<algorithm> seed"` form. It is also not Winterwallet's, so
//! one phrase used in both apps shares no node.
//!
//! `phrase_tests` pins all of it: SLIP-0174's own vectors run through the
//! same code under its ML-DSA-44 magic string, Winterwallet's under its own,
//! and a known answer for each derivation of ours. Changing any step changes
//! every key made from a phrase.

use super::keys::xmss_from_seed;
use super::scheme::SchemeId;
use super::VectorError;
use bip39::{Language, Mnemonic};
use hmac::{Hmac, Mac};
use serde::{Deserialize, Serialize};
use sha2::Sha512;
use zeroize::{Zeroize, Zeroizing};

/// How many keys past the one a record holds are tried when looking for
/// the key an account holds.
pub const PHRASE_SEARCH_AHEAD: u32 = 64;

/// The wallet a phrase's keys are made under. One phrase, one wallet.
const WALLET: u32 = 0;
/// Always 0, as in Winterwallet's CLI.
const PARENT: u32 = 0;

/// What the seed of a key is, given its node of the phrase's tree. A wallet
/// keeps the one it was made with: the other one makes other keys, and so
/// another account.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub enum PhraseDerivation {
    /// The node's key itself. Airlock 0.4.0 and earlier, and so what a
    /// record that names no derivation has.
    #[default]
    NodeKey,
    /// The node's key expanded by SLIP-0174's key pair generation step.
    Slip0174,
}

impl PhraseDerivation {
    /// The derivation of a wallet made now.
    pub const NEW: Self = Self::Slip0174;

    /// Whether this is the derivation of Airlock 0.4.0 and earlier, which a
    /// record leaves out.
    pub fn is_node_key(&self) -> bool {
        *self == Self::NodeKey
    }
}

/// The magic string of `scheme`'s master node, for a scheme whose key
/// moves on.
fn magic(scheme: SchemeId) -> Result<&'static [u8], VectorError> {
    match scheme {
        SchemeId::Xmss => Ok(b"Vector XMSS seed"),
        SchemeId::Winternitz
        | SchemeId::Ed25519
        | SchemeId::Secp256k1
        | SchemeId::Eip191
        | SchemeId::MlDsa44
        | SchemeId::Falcon512 => Err(VectorError::CannotSign {
            scheme: scheme.label(),
        }),
    }
}

/// A new 24-word recovery phrase from the OS's randomness.
pub fn new_key_phrase() -> String {
    crate::keys::derive::new_phrase(24)
}

/// `phrase` with its words separated by single spaces, when it is a valid
/// English mnemonic.
pub fn normalize_key_phrase(phrase: &str) -> Result<String, VectorError> {
    let words: Vec<&str> = phrase.split_whitespace().collect();
    if !matches!(words.len(), 12 | 15 | 18 | 21 | 24) {
        return Err(VectorError::BadPhrase);
    }
    let joined = words.join(" ");
    Mnemonic::parse_in_normalized(Language::English, &joined)
        .map_err(|_| VectorError::BadPhrase)?;
    Ok(joined)
}

/// The 32-byte seed of key number `index` of `scheme`, made from `phrase`.
pub fn phrase_seed(
    phrase: &str,
    scheme: SchemeId,
    derivation: PhraseDerivation,
    index: u32,
) -> Result<Zeroizing<[u8; 32]>, VectorError> {
    let (mut key, mut chain) = node(magic(scheme)?, phrase, &[WALLET, PARENT, index])?;
    chain.zeroize();
    let seed = match derivation {
        PhraseDerivation::NodeKey => key,
        PhraseDerivation::Slip0174 => key_seed(&key),
    };
    key.zeroize();
    Ok(Zeroizing::new(seed))
}

/// The node at the hardened `path` under the master node of `magic`, as
/// key and chain code, for the BIP-39 seed of `phrase`.
fn node(magic: &[u8], phrase: &str, path: &[u32]) -> Result<([u8; 32], [u8; 32]), VectorError> {
    let phrase = Zeroizing::new(normalize_key_phrase(phrase)?);
    let mnemonic = Mnemonic::parse_in_normalized(Language::English, &phrase)
        .map_err(|_| VectorError::BadPhrase)?;
    let mut seed = mnemonic.to_seed("");
    let found = node_of_seed(magic, &seed, path);
    seed.zeroize();
    Ok(found)
}

/// The node at the hardened `path` under the master node of `magic` and
/// `seed`: SLIP-0010's derivation for a key that is a byte sequence, which
/// is SLIP-0174's and Winterwallet's.
fn node_of_seed(magic: &[u8], seed: &[u8], path: &[u32]) -> ([u8; 32], [u8; 32]) {
    let (mut key, mut chain) = split(hmac(magic, &[seed]));
    for step in path {
        let (next_key, next_chain) = hardened_child(&key, &chain, *step);
        key.zeroize();
        chain.zeroize();
        (key, chain) = (next_key, next_chain);
    }
    (key, chain)
}

/// SLIP-0174's key generation seed of a node's `key`, 32 bytes long: the
/// counter mode KDF of NIST SP 800-108 with HMAC-SHA512 and an empty label
/// and context. 32 bytes fit in its first block, so the counter is 1:
/// `HMAC-SHA512(key, ser32(1) || 0x00 || ser32(256))`, cut to 32 bytes.
fn key_seed(key: &[u8; 32]) -> [u8; 32] {
    const BITS: u32 = 256;
    let mut block = hmac(key, &[&1u32.to_be_bytes(), &[0u8], &BITS.to_be_bytes()]);
    let mut seed = [0u8; 32];
    seed.copy_from_slice(&block[..32]);
    block.zeroize();
    seed
}

/// `HMAC-SHA512(chain, 0x00 || key || ser32(index | 2^31))`, split into the
/// child's key and chain code.
fn hardened_child(key: &[u8; 32], chain: &[u8; 32], index: u32) -> ([u8; 32], [u8; 32]) {
    split(hmac(
        chain,
        &[&[0u8], key, &(index | 0x8000_0000).to_be_bytes()],
    ))
}

/// Key number `index` of `scheme` made from `phrase`: its public key, then
/// the seed a record keeps for it, wiped when dropped.
pub fn phrase_key(
    phrase: &str,
    scheme: SchemeId,
    derivation: PhraseDerivation,
    index: u32,
) -> Result<(Vec<u8>, Zeroizing<[u8; 32]>), VectorError> {
    let seed = phrase_seed(phrase, scheme, derivation, index)?;
    let public = xmss_from_seed(&seed)?.verifying_key().to_bytes().to_vec();
    Ok((public, seed))
}

/// The number of the key `phrase` makes that is `key`, trying `0` to
/// `upto`, as Winterwallet's `recover` does. Every key is rebuilt to
/// compare, so this takes a moment.
pub fn find_phrase_key(
    phrase: &str,
    scheme: SchemeId,
    derivation: PhraseDerivation,
    key: &[u8],
    upto: u32,
) -> Result<u32, VectorError> {
    for index in 0..=upto {
        if phrase_key(phrase, scheme, derivation, index)?.0 == key {
            return Ok(index);
        }
    }
    Err(VectorError::NotFromPhrase { searched: upto })
}

fn hmac(key: &[u8], parts: &[&[u8]]) -> [u8; 64] {
    let mut mac = <Hmac<Sha512>>::new_from_slice(key).expect("HMAC takes any key length");
    for part in parts {
        mac.update(part);
    }
    mac.finalize().into_bytes().into()
}

fn split(mut both: [u8; 64]) -> ([u8; 32], [u8; 32]) {
    let mut key = [0u8; 32];
    let mut chain = [0u8; 32];
    key.copy_from_slice(&both[..32]);
    chain.copy_from_slice(&both[32..]);
    both.zeroize();
    (key, chain)
}

#[cfg(test)]
#[path = "phrase_tests.rs"]
mod tests;
