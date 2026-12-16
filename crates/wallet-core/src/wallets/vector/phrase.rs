//! Keys made from a recovery phrase, so that a lost device's keys can be
//! made again, and for a scheme whose key moves on, the one an account holds
//! found again.
//!
//! The tree is SLIP-0010's for a key that is a byte sequence, which
//! SLIP-0174 (a draft: <https://github.com/paxosglobal/slips/blob/fcdc257d0b7b2362f4035100cdace368dc22074b/slip-0174.md>)
//! carries over to post-quantum schemes: a standard BIP-39 seed (PBKDF2,
//! [`Bip39Seed`]), a master node of `HMAC-SHA512(magic, seed)` with one magic
//! string per scheme, and hardened-only children. Blueshift's Winterwallet
//! (<https://github.com/blueshift-gg/winterwallet>, `core/src/keypair.rs`
//! at `672fc67`) walks the same tree along `wallet' / parent' / child'`,
//! with `child` the number of the key and `parent` 0, and so do we:
//!
//! ```text
//! master = HMAC-SHA512(magic, bip39_seed)
//!   └── wallet'  the sub-account: 0 for an account's own keys
//!        └── parent'  0
//!             └── child'  0 for the key the account is made with, then one
//!                         more for each key it moves to (XMSS only)
//! ```
//!
//! What a node becomes is the scheme's, as SLIP-0174 has it where it names
//! the scheme:
//!
//! | Scheme | Magic string | The key |
//! | --- | --- | --- |
//! | Ed25519 | `"ed25519 seed"` | The node's key is the private key, as in SLIP-0010. Its path is not the one above but Solana's, `m/44'/501'/sub'/0'`. |
//! | ML-DSA-44 | `"ML-DSA-44 seed"` | The key seed is ξ of `ML-DSA.KeyGen_internal` (FIPS 204). |
//! | Falcon-512 | `"Falcon-512 seed"` | The key seed feeds `falcon-rust`'s seeded key generation. |
//! | XMSS | `"Vector XMSS seed"` | The key seed feeds the stream below. |
//!
//! The key seed is the node's key put through SLIP-0174's key pair
//! generation step: the counter mode KDF of NIST SP 800-108 with HMAC-SHA512
//! and an empty label and context. A node's key is then only ever an HMAC
//! key, of its children and of this step.
//!
//! Ed25519 and ML-DSA-44 are SLIP-0174's to the last byte. An Ed25519 key
//! is the one any Solana wallet makes of the same words at its first
//! account, and another wallet that follows the draft makes the same
//! ML-DSA-44 key at `m/0'/0'/0'`. Falcon-512 is
//! not: the draft feeds key generation from a SHAKE256 stream, as Falcon's
//! reference code does, while `falcon-rust` seeds a generator of its own, so
//! the key is this library's. The draft itself lists no Falcon public keys,
//! since they depend on the implementation.
//!
//! A Vector account verifies `solana-xmss` keys, whose secrets
//! are sampled from a stream fed by a 32-byte seed ([`xmss_from_seed`], as
//! for a seed made at random), and the key seed is that seed. SLIP-0174
//! names no stateful hash-based scheme, so XMSS's magic string is ours, in
//! the draft's `"<algorithm> seed"` form. It is also not Winterwallet's, so
//! one phrase used in both apps shares no node.
//!
//! [`tree_key`] makes any key of the tree from a seed, a sub-account and
//! a key number. The phrase functions ([`phrase_key`] and the others) take
//! the words, no passphrase and sub-account 0, as they did before
//! sub-accounts: their number is the key's for the post-quantum schemes and
//! the account of `m/44'/501'/n'/0'` for Ed25519.
//!
//! Airlock 0.4.0 and earlier made only XMSS keys from a phrase, and used the
//! node's key as the seed, so the same words made other keys there. Those
//! keys are not made here.
//!
//! `phrase_tests` pins all of it: SLIP-0174's own vectors for ML-DSA-44 and
//! Ed25519 down to the public key, Winterwallet's under its magic string,
//! and a known answer for each of XMSS and Falcon-512. Changing any step changes
//! every key made from a phrase.

use super::keys::xmss_from_seed;
use super::scheme::SchemeId;
use super::VectorError;
use crate::keys::derive::Bip39Seed;
use crate::keys::signer::{KeypairSigner, WalletSigner};
use bip39::{Language, Mnemonic};
use falcon_rust::falcon512;
use fips204::ml_dsa_44;
use fips204::traits::{KeyGen, SerDes};
use hmac::{Hmac, KeyInit, Mac};
use sha2::Sha512;
use zeroize::{Zeroize, Zeroizing};

/// How many keys past the one a record holds are tried when looking for
/// the key an account holds. The search stops at the key it finds, so a
/// key `n` past costs `n` keys made, whatever the bound: the bound is what
/// a key the phrase never made costs before it is refused. An XMSS key
/// takes about 40 ms to make in a release build on a desktop (2.4 s in a
/// debug build), so 256 is some ten seconds there, and every key an account
/// can reach by rotating 256 times: 64,000 signatures and more.
pub const PHRASE_SEARCH_AHEAD: u32 = 256;

/// The wallet the phrase functions make a phrase's keys under: sub-account 0.
const WALLET: u32 = 0;
/// Always 0, as in Winterwallet's CLI.
const PARENT: u32 = 0;

/// BIP-44's purpose and Solana's coin type: an Ed25519 key is at
/// `m/44'/501'/account'/0'`, where Solana wallets look for it.
const SOLANA_PURPOSE: u32 = 44;
const SOLANA_COIN: u32 = 501;

/// The magic string of `scheme`'s master node: SLIP-0174's where it names
/// the scheme, and ours for XMSS and MAYO-2, which the draft does not name.
/// MAYO-2's is in the draft's form (`"<algorithm> seed"`).
fn magic(scheme: SchemeId) -> &'static [u8] {
    match scheme {
        SchemeId::Ed25519 => b"ed25519 seed",
        SchemeId::MlDsa44 => b"ML-DSA-44 seed",
        SchemeId::Falcon512 => b"Falcon-512 seed",
        SchemeId::Xmss => b"Vector XMSS seed",
        SchemeId::Mayo2 => b"MAYO-2 seed",
    }
}

/// Bytes of the seed a key of `scheme` is generated from: 32, but for
/// MAYO-2, whose compact secret key is its 24-byte seed.
const fn seed_len(scheme: SchemeId) -> usize {
    match scheme {
        SchemeId::Mayo2 => mayo2::SECRET_KEY_BYTES,
        SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Xmss => 32,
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

/// Where key number `index` of the phrase functions sits in the key tree,
/// as `(sub, index)` for [`tree_key`]. They predate sub-accounts and keep
/// what they made then: for Ed25519 their number is the account of
/// `m/44'/501'/n'/0'`, which is the sub-account, and for the other schemes
/// it is the number of the key under wallet 0.
fn phrase_position(scheme: SchemeId, index: u32) -> (u32, u32) {
    match scheme {
        SchemeId::Ed25519 => (index, 0),
        SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => {
            (WALLET, index)
        }
    }
}

/// The BIP-39 seed of `phrase` with no passphrase, as the phrase functions
/// have always made it.
fn phrase_bip39_seed(phrase: &str) -> Result<Bip39Seed, VectorError> {
    Bip39Seed::from_phrase(phrase, "").map_err(|_| VectorError::BadPhrase)
}

/// The bytes key number `index` of `scheme` is generated from, made from
/// `phrase`: the Ed25519 private key, and SLIP-0174's key seed for the
/// others, 32 bytes, or 24 for MAYO-2. See [`phrase_position`] for what
/// `index` is.
pub fn phrase_seed(
    phrase: &str,
    scheme: SchemeId,
    index: u32,
) -> Result<Zeroizing<Vec<u8>>, VectorError> {
    let seed = phrase_bip39_seed(phrase)?;
    let (sub, index) = phrase_position(scheme, index);
    tree_seed(&seed, scheme, sub, index)
}

/// The hardened path of key `index` of sub-account `sub` under `scheme`'s
/// master node. Ed25519 follows Solana's usual path, so its key is the one
/// a seed phrase wallet has at the account of the same number, and
/// `index` is the last step, which wallets leave at 0.
fn tree_path(scheme: SchemeId, sub: u32, index: u32) -> Vec<u32> {
    match scheme {
        SchemeId::Ed25519 => vec![SOLANA_PURPOSE, SOLANA_COIN, sub, index],
        SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => {
            vec![sub, PARENT, index]
        }
    }
}

/// The bytes key `index` of sub-account `sub` of `scheme` is generated
/// from, made from `seed`: [`seed_len`] of them.
fn tree_seed(
    seed: &Bip39Seed,
    scheme: SchemeId,
    sub: u32,
    index: u32,
) -> Result<Zeroizing<Vec<u8>>, VectorError> {
    let magic = magic(scheme);
    let (key, mut chain) = node_of_seed(magic, seed.as_bytes(), &tree_path(scheme, sub, index));
    let key = Zeroizing::new(key);
    chain.zeroize();
    Ok(match scheme {
        // An elliptic curve's private key is the node's key, as in SLIP-0010.
        SchemeId::Ed25519 => Zeroizing::new(key.to_vec()),
        SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Xmss | SchemeId::Mayo2 => {
            key_seed(&key, seed_len(scheme))
        }
    })
}

/// The node at the hardened `path` under the master node of `magic`, as
/// key and chain code, for the BIP-39 seed of `phrase`.
#[cfg(test)]
fn node(magic: &[u8], phrase: &str, path: &[u32]) -> Result<([u8; 32], [u8; 32]), VectorError> {
    let seed = phrase_bip39_seed(phrase)?;
    Ok(node_of_seed(magic, seed.as_bytes(), path))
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

/// SLIP-0174's key generation seed of a node's `key`, `len` bytes long:
/// the counter mode KDF of NIST SP 800-108 with HMAC-SHA512 and an empty
/// label and context, of `L = 8 * len` bits. Up to 64 bytes fit in its first
/// block, so the counter is 1: `HMAC-SHA512(key, ser32(1) || 0x00 ||
/// ser32(L))`, cut to `len` bytes. The length is in the block, so 24 bytes
/// are not the first 24 of 32.
fn key_seed(key: &[u8; 32], len: usize) -> Zeroizing<Vec<u8>> {
    debug_assert!(len <= 64);
    let bits = (8 * len) as u32;
    let mut block = hmac(key, &[&1u32.to_be_bytes(), &[0u8], &bits.to_be_bytes()]);
    let seed = Zeroizing::new(block[..len].to_vec());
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

/// Key `index` of sub-account `sub` of `scheme`, made from `seed`: its
/// public key, then the secret a record keeps for it, as
/// [`super::new_held_key`] gives one made at random, wiped when dropped.
///
/// `sub` is the `wallet'` step of the post-quantum trees (`m/sub'/0'/index'`)
/// and the account of `m/44'/501'/sub'/0'` for Ed25519. Only an XMSS key
/// moves on, to the next `index`; the app uses key 0 of the other schemes.
/// For Ed25519 `index` is the last step of the path.
pub fn tree_key(
    seed: &Bip39Seed,
    scheme: SchemeId,
    sub: u32,
    index: u32,
) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), VectorError> {
    let seed = tree_seed(seed, scheme, sub, index)?;
    let wrong = || VectorError::CannotSign {
        scheme: scheme.label(),
    };
    let (public, secret) = match scheme {
        SchemeId::Ed25519 => {
            let key = KeypairSigner::from_seed(&seed).map_err(|_| wrong())?;
            (key.pubkey().to_bytes().to_vec(), seed)
        }
        SchemeId::MlDsa44 => {
            let seed: &[u8; 32] = seed.as_slice().try_into().map_err(|_| wrong())?;
            let (public, secret) = ml_dsa_44::KG::keygen_from_seed(seed);
            (
                public.into_bytes().to_vec(),
                Zeroizing::new(secret.into_bytes().to_vec()),
            )
        }
        SchemeId::Falcon512 => {
            let seed: [u8; 32] = seed.as_slice().try_into().map_err(|_| wrong())?;
            let (secret, public) = falcon512::keygen(seed);
            (public.to_bytes(), Zeroizing::new(secret.to_bytes()))
        }
        SchemeId::Xmss => {
            let seed32: &[u8; 32] = seed.as_slice().try_into().map_err(|_| wrong())?;
            (
                xmss_from_seed(seed32)?.verifying_key().to_bytes().to_vec(),
                seed,
            )
        }
        // The seed is MAYO-2's compact secret key: the record keeps it.
        SchemeId::Mayo2 => {
            let seed24: &[u8; mayo2::SECRET_KEY_BYTES] =
                seed.as_slice().try_into().map_err(|_| wrong())?;
            let (_, public) = mayo2::keypair_from_seed(seed24);
            (public.as_bytes().to_vec(), seed)
        }
    };
    Ok((public, secret))
}

/// The number of the key of sub-account `sub` that `seed` makes that is
/// `key`, trying `0` to `upto`, as Winterwallet's `recover` does. Every key
/// is rebuilt to compare, so this takes a moment.
pub fn find_tree_key(
    seed: &Bip39Seed,
    scheme: SchemeId,
    sub: u32,
    key: &[u8],
    upto: u32,
) -> Result<u32, VectorError> {
    for index in 0..=upto {
        if tree_key(seed, scheme, sub, index)?.0 == key {
            return Ok(index);
        }
    }
    Err(VectorError::NotFromPhrase { searched: upto })
}

/// Key number `index` of `scheme` made from `phrase` with no passphrase:
/// its public key, then the secret a record keeps for it, as [`tree_key`]
/// gives it. See [`phrase_position`] for what `index` is. A scheme whose
/// key never moves has only key number 0.
pub fn phrase_key(
    phrase: &str,
    scheme: SchemeId,
    index: u32,
) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), VectorError> {
    let seed = phrase_bip39_seed(phrase)?;
    let (sub, index) = phrase_position(scheme, index);
    tree_key(&seed, scheme, sub, index)
}

/// The number of the key `phrase` makes that is `key`, trying `0` to
/// `upto`, as Winterwallet's `recover` does. Every key is rebuilt to
/// compare, so this takes a moment.
pub fn find_phrase_key(
    phrase: &str,
    scheme: SchemeId,
    key: &[u8],
    upto: u32,
) -> Result<u32, VectorError> {
    let seed = phrase_bip39_seed(phrase)?;
    for number in 0..=upto {
        let (sub, index) = phrase_position(scheme, number);
        if tree_key(&seed, scheme, sub, index)?.0 == key {
            return Ok(number);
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
