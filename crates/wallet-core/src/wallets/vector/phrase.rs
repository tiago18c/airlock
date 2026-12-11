//! Keys made from a recovery phrase, so that a lost device's keys can be
//! made again, and for a scheme whose key moves on, the one an account holds
//! found again.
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
//! master = HMAC-SHA512(magic, bip39_seed)
//!   └── wallet'  0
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
//! | Ed25519 | `"ed25519 seed"` | The node's key is the private key, as in SLIP-0010. Its path is not the one above but Solana's, `m/44'/501'/0'/0'`. |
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
//! A Vector account verifies `solana-winternitz` XMSS keys, whose secrets
//! are sampled from a stream fed by a 32-byte seed ([`xmss_from_seed`], as
//! for a seed made at random), and the key seed is that seed. SLIP-0174
//! names no stateful hash-based scheme, so XMSS's magic string is ours, in
//! the draft's `"<algorithm> seed"` form. It is also not Winterwallet's, so
//! one phrase used in both apps shares no node.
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
use crate::keys::signer::{KeypairSigner, WalletSigner};
use bip39::{Language, Mnemonic};
use falcon_rust::falcon512;
use fips204::ml_dsa_44;
use fips204::traits::{KeyGen, SerDes};
use hmac::{Hmac, Mac};
use sha2::Sha512;
use zeroize::{Zeroize, Zeroizing};

/// How many keys past the one a record holds are tried when looking for
/// the key an account holds.
pub const PHRASE_SEARCH_AHEAD: u32 = 64;

/// The wallet a phrase's keys are made under. One phrase, one wallet.
const WALLET: u32 = 0;
/// Always 0, as in Winterwallet's CLI.
const PARENT: u32 = 0;

/// BIP-44's purpose and Solana's coin type: an Ed25519 key is at
/// `m/44'/501'/account'/0'`, where Solana wallets look for it.
const SOLANA_PURPOSE: u32 = 44;
const SOLANA_COIN: u32 = 501;

/// Whether a key of `scheme` kept here is made from a recovery phrase.
pub fn made_from_phrase(scheme: SchemeId) -> bool {
    magic(scheme).is_ok()
}

/// The magic string of `scheme`'s master node: SLIP-0174's where it names
/// the scheme, and ours for XMSS.
fn magic(scheme: SchemeId) -> Result<&'static [u8], VectorError> {
    match scheme {
        SchemeId::Ed25519 => Ok(b"ed25519 seed"),
        SchemeId::MlDsa44 => Ok(b"ML-DSA-44 seed"),
        SchemeId::Falcon512 => Ok(b"Falcon-512 seed"),
        SchemeId::Xmss => Ok(b"Vector XMSS seed"),
        SchemeId::Winternitz | SchemeId::Secp256k1 | SchemeId::Eip191 => {
            Err(VectorError::CannotSign {
                scheme: scheme.label(),
            })
        }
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

/// The 32 bytes key number `index` of `scheme` is generated from, made from
/// `phrase`: the Ed25519 private key, and SLIP-0174's key seed for the
/// others.
pub fn phrase_seed(
    phrase: &str,
    scheme: SchemeId,
    index: u32,
) -> Result<Zeroizing<[u8; 32]>, VectorError> {
    let path = match scheme {
        // Solana's usual path, so the key is the one a seed phrase wallet has
        // at the account of the same number.
        SchemeId::Ed25519 => vec![SOLANA_PURPOSE, SOLANA_COIN, index, 0],
        SchemeId::MlDsa44
        | SchemeId::Falcon512
        | SchemeId::Xmss
        | SchemeId::Winternitz
        | SchemeId::Secp256k1
        | SchemeId::Eip191 => vec![WALLET, PARENT, index],
    };
    let (mut key, mut chain) = node(magic(scheme)?, phrase, &path)?;
    chain.zeroize();
    let seed = match scheme {
        // An elliptic curve's private key is the node's key, as in SLIP-0010.
        SchemeId::Ed25519 => key,
        SchemeId::MlDsa44 | SchemeId::Falcon512 | SchemeId::Xmss => key_seed(&key),
        SchemeId::Winternitz | SchemeId::Secp256k1 | SchemeId::Eip191 => {
            unreachable!("no magic string, so refused above")
        }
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
/// the secret a record keeps for it, as [`super::new_held_key`] gives one
/// made at random, wiped when dropped. A scheme whose key never moves has
/// only key number 0.
pub fn phrase_key(
    phrase: &str,
    scheme: SchemeId,
    index: u32,
) -> Result<(Vec<u8>, Zeroizing<Vec<u8>>), VectorError> {
    let seed = phrase_seed(phrase, scheme, index)?;
    let (public, secret) = match scheme {
        SchemeId::Ed25519 => {
            let key = KeypairSigner::from_seed(&*seed).map_err(|_| VectorError::CannotSign {
                scheme: scheme.label(),
            })?;
            (key.pubkey().to_bytes().to_vec(), seed.to_vec())
        }
        SchemeId::MlDsa44 => {
            let (public, secret) = ml_dsa_44::KG::keygen_from_seed(&seed);
            (public.into_bytes().to_vec(), secret.into_bytes().to_vec())
        }
        SchemeId::Falcon512 => {
            let (secret, public) = falcon512::keygen(*seed);
            (public.to_bytes(), secret.to_bytes())
        }
        SchemeId::Xmss => (
            xmss_from_seed(&seed)?.verifying_key().to_bytes().to_vec(),
            seed.to_vec(),
        ),
        SchemeId::Winternitz | SchemeId::Secp256k1 | SchemeId::Eip191 => {
            unreachable!("no magic string, so refused above")
        }
    };
    Ok((public, Zeroizing::new(secret)))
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
    for index in 0..=upto {
        if phrase_key(phrase, scheme, index)?.0 == key {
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
