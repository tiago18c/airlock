//! Seed-phrase derivation for Solana signer accounts.
//!
//! A `*` in the path is the account index. `m/44'/501'/*'/0'` at index 3 is
//! `m/44'/501'/3'/0'`. Paths without `*` name a single account.

use crate::error::DeriveError;
use bip39::{Language, Mnemonic};
use solana_derivation_path::DerivationPath;
use solana_keypair::Keypair;
use solana_pubkey::Pubkey;
use solana_seed_derivable::SeedDerivable;
use std::fmt;
use zeroize::Zeroizing;

pub const SOLANA_PATH_TEMPLATE: &str = "m/44'/501'/*'/0'";
pub const DERIVE_BATCH: u32 = 10;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DerivedAccount {
    pub index: u32,
    pub path: String,
    pub pubkey: Pubkey,
}

/// The 64-byte BIP-39 seed of a recovery phrase and its passphrase: the
/// one value every key of an account is made from, whatever its scheme.
/// It is as secret as the words, wiped when dropped, and its `Debug` does
/// not print it.
#[derive(Clone)]
pub struct Bip39Seed(Zeroizing<[u8; 64]>);

impl fmt::Debug for Bip39Seed {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str("Bip39Seed(..)")
    }
}

impl Bip39Seed {
    /// The seed of `phrase` under `passphrase`: PBKDF2-HMAC-SHA512, 2048
    /// rounds, as BIP-39 has it. Spacing in `phrase` does not matter; the
    /// words, their checksum and the passphrase do.
    pub fn from_phrase(phrase: &str, passphrase: &str) -> Result<Self, DeriveError> {
        let phrase = Zeroizing::new(normalize_phrase(phrase)?);
        Ok(Self(mnemonic_seed(&phrase, passphrase)?))
    }

    /// A seed kept before, which is exactly 64 bytes.
    pub fn from_bytes(bytes: &[u8]) -> Result<Self, DeriveError> {
        let Ok(bytes) = <&[u8; 64]>::try_from(bytes) else {
            return Err(DeriveError::Key(format!(
                "A recovery phrase's seed is 64 bytes, not {}.",
                bytes.len()
            )));
        };
        Ok(Self(Zeroizing::new(*bytes)))
    }

    pub fn as_bytes(&self) -> &[u8; 64] {
        &self.0
    }

    /// A public name for the seed: the first 16 bytes of
    /// `HMAC-SHA512("Airlock seed mark", seed)`. The same words and
    /// passphrase give the same mark, so a phrase typed in again is known,
    /// and the mark gives nothing of the seed away.
    pub fn mark(&self) -> [u8; 16] {
        use hmac::{Hmac, KeyInit, Mac};
        let mut mac = <Hmac<sha2::Sha512>>::new_from_slice(b"Airlock seed mark")
            .expect("HMAC takes any key length");
        mac.update(self.as_bytes());
        let out = Zeroizing::new(<[u8; 64]>::from(mac.finalize().into_bytes()));
        let mut mark = [0u8; 16];
        mark.copy_from_slice(&out[..16]);
        mark
    }

    /// The 32-byte Ed25519 secret seed at `path` (SLIP-0010, as every Solana
    /// wallet derives it), and its address.
    pub fn ed25519_at(&self, path: &str) -> Result<([u8; 32], Pubkey), DeriveError> {
        let keypair = self.keypair_at(path)?;
        Ok((
            *keypair.secret_bytes(),
            solana_signer::Signer::pubkey(&keypair),
        ))
    }

    fn keypair_at(&self, path: &str) -> Result<Keypair, DeriveError> {
        let derivation = parse_path(path)?;
        Keypair::from_seed_and_derivation_path(self.as_bytes(), Some(derivation))
            .map_err(|err| DeriveError::Key(err.to_string()))
    }
}

/// The path of the Ed25519 key of sub-account `sub`: `m/44'/501'/{sub}'/0'`.
/// Number 0 is the account's own key, the one Solana wallets show first.
pub fn sub_account_path(sub: u32) -> String {
    format!("m/44'/501'/{sub}'/0'")
}

/// The sub-account number of `path`, for the three path presets the app
/// offers: `m/44'/501'/n'/0'` and `m/44'/501'/n'` give `n`, and
/// `m/44'/501'` gives 0. Any other path, or a number written other than as
/// plain digits or past the hardened range, gives `None`.
pub fn sub_account_of(path: &str) -> Option<u32> {
    let rest = path.trim().strip_prefix("m/44'/501'")?;
    if rest.is_empty() {
        return Some(0);
    }
    let rest = rest.strip_prefix('/')?;
    let rest = rest.strip_suffix("/0'").unwrap_or(rest);
    let digits = rest.strip_suffix('\'')?;
    let canonical = !digits.is_empty()
        && digits.bytes().all(|b| b.is_ascii_digit())
        && (digits == "0" || !digits.starts_with('0'));
    if !canonical {
        return None;
    }
    digits.parse::<u32>().ok().filter(|n| *n < 0x8000_0000)
}

pub fn path_has_wildcard(template: &str) -> bool {
    template.contains('*')
}

/// Replace the single `*` with `index`. A path without `*` is only valid at index 0.
pub fn concrete_path(template: &str, index: u32) -> Result<String, DeriveError> {
    let template = template.trim();
    if template.is_empty() {
        return Err(DeriveError::PathRequired);
    }
    if !template.contains('*') {
        if index != 0 {
            return Err(DeriveError::NoWildcard);
        }
        parse_path(template)?;
        return Ok(template.to_string());
    }
    let expanded = template.replacen('*', &index.to_string(), 1);
    if expanded.contains('*') {
        return Err(DeriveError::ManyWildcards);
    }
    parse_path(&expanded)?;
    Ok(expanded)
}

pub fn derive_batch(
    phrase: &str,
    passphrase: &str,
    template: &str,
    start: u32,
    count: u32,
) -> Result<Vec<DerivedAccount>, DeriveError> {
    if count == 0 {
        return Ok(Vec::new());
    }
    let seed = Bip39Seed::from_phrase(phrase, passphrase)?;
    let wildcard = path_has_wildcard(template);
    let count = if wildcard { count } else { 1 };
    if !wildcard && start != 0 {
        return Err(DeriveError::NoWildcard);
    }
    let mut out = Vec::with_capacity(count as usize);
    for offset in 0..count {
        let index = start + offset;
        let path = concrete_path(template, index)?;
        let (mut secret, pubkey) = seed.ed25519_at(&path)?;
        zeroize::Zeroize::zeroize(&mut secret);
        out.push(DerivedAccount {
            index,
            path,
            pubkey,
        });
    }
    Ok(out)
}

/// A new English seed phrase of 12 or 24 words, from the system's random
/// source. Any other count gives 12.
pub fn new_phrase(words: usize) -> String {
    use rand::RngCore;
    use zeroize::Zeroize;
    let mut entropy = [0u8; 32];
    let used = if words == 24 { 32 } else { 16 };
    rand::rngs::OsRng.fill_bytes(&mut entropy[..used]);
    let phrase = Mnemonic::from_entropy_in(Language::English, &entropy[..used])
        .expect("16 and 32 bytes are valid entropy lengths")
        .to_string();
    entropy.zeroize();
    phrase
}

pub fn keypair_at(phrase: &str, passphrase: &str, path: &str) -> Result<Keypair, DeriveError> {
    Bip39Seed::from_phrase(phrase, passphrase)?.keypair_at(path)
}

/// 32-byte ed25519 seed from a pasted key: JSON array, hex, or base58.
pub fn secret_seed_from_import(raw: &str) -> Result<[u8; 32], DeriveError> {
    let raw = raw.trim();
    if raw.is_empty() {
        return Err(DeriveError::KeyRequired);
    }
    let bytes = if raw.starts_with('[') {
        serde_json::from_str::<Vec<u8>>(raw).map_err(|err| DeriveError::KeyJson(err.to_string()))?
    } else if is_hex_seed(raw) {
        hex::decode(raw.strip_prefix("0x").unwrap_or(raw)).map_err(|_| DeriveError::KeyHex)?
    } else {
        bs58::decode(raw)
            .into_vec()
            .map_err(|_| DeriveError::KeyBase58)?
    };
    seed_from_bytes(&bytes)
}

fn normalize_phrase(phrase: &str) -> Result<String, DeriveError> {
    let words: Vec<&str> = phrase.split_whitespace().collect();
    if !matches!(words.len(), 12 | 15 | 18 | 21 | 24) {
        return Err(DeriveError::PhraseLength);
    }
    let joined = words.join(" ");
    Mnemonic::parse_in_normalized(Language::English, &joined)
        .map_err(|_| DeriveError::PhraseInvalid)?;
    Ok(joined)
}

/// The BIP-39 seed, wiped when dropped.
fn mnemonic_seed(phrase: &str, passphrase: &str) -> Result<Zeroizing<[u8; 64]>, DeriveError> {
    let mnemonic = Mnemonic::parse_in_normalized(Language::English, phrase)
        .map_err(|_| DeriveError::PhraseInvalid)?;
    Ok(Zeroizing::new(mnemonic.to_seed(passphrase)))
}

fn parse_path(path: &str) -> Result<DerivationPath, DeriveError> {
    DerivationPath::from_absolute_path_str(path).map_err(|err| DeriveError::Path(err.to_string()))
}

fn is_hex_seed(raw: &str) -> bool {
    let hex = raw.strip_prefix("0x").unwrap_or(raw);
    matches!(hex.len(), 64 | 128) && hex.chars().all(|c| c.is_ascii_hexdigit())
}

fn seed_from_bytes(bytes: &[u8]) -> Result<[u8; 32], DeriveError> {
    match bytes.len() {
        64 => {
            let keypair =
                Keypair::try_from(bytes).map_err(|err| DeriveError::Key(err.to_string()))?;
            Ok(*keypair.secret_bytes())
        }
        32 => {
            let mut seed = [0u8; 32];
            seed.copy_from_slice(bytes);
            Ok(seed)
        }
        _ => Err(DeriveError::KeyLength),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ABANDON_24: &str = "abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon abandon art";

    #[test]
    fn solana_path_matches_the_published_abandon_vector() {
        let accounts = derive_batch(ABANDON_24, "", "m/44'/501'/*'/0'", 0, 2).unwrap();
        assert_eq!(accounts[0].path, "m/44'/501'/0'/0'");
        assert_eq!(
            accounts[0].pubkey.to_string(),
            "3Cy3YNTFywCmxoxt8n7UH6hg6dLo5uACowX3CFceaSnx"
        );
        assert_ne!(accounts[0].pubkey, accounts[1].pubkey);
        assert_eq!(accounts[1].path, "m/44'/501'/1'/0'");
    }

    #[test]
    fn a_new_phrase_is_valid_and_not_repeated() {
        for words in [12, 24] {
            let phrase = new_phrase(words);
            assert_eq!(phrase.split_whitespace().count(), words);
            assert_eq!(
                derive_batch(&phrase, "", SOLANA_PATH_TEMPLATE, 0, 1)
                    .unwrap()
                    .len(),
                1
            );
            assert_ne!(phrase, new_phrase(words));
        }
        assert_eq!(new_phrase(7).split_whitespace().count(), 12);
    }

    #[test]
    fn path_without_a_star_is_a_single_account() {
        let once = derive_batch(ABANDON_24, "", "m/44'/501'/0'/0'", 0, 10).unwrap();
        assert_eq!(once.len(), 1);
        assert!(derive_batch(ABANDON_24, "", "m/44'/501'/0'/0'", 1, 1).is_err());
    }

    #[test]
    fn signer_path_roundtrips_the_same_pubkey() {
        let account = &derive_batch(ABANDON_24, "secret", SOLANA_PATH_TEMPLATE, 4, 1).unwrap()[0];
        let keypair = keypair_at(ABANDON_24, "secret", &account.path).unwrap();
        assert_eq!(solana_signer::Signer::pubkey(&keypair), account.pubkey);
    }

    #[test]
    fn a_seed_is_the_phrases_and_makes_its_keys_at_the_sub_account_paths() {
        for passphrase in ["", "secret"] {
            let seed = Bip39Seed::from_phrase(ABANDON_24, passphrase).unwrap();
            // Spacing does not matter.
            let spaced = ABANDON_24.replace(' ', "  ");
            assert_eq!(
                seed.as_bytes(),
                Bip39Seed::from_phrase(&spaced, passphrase)
                    .unwrap()
                    .as_bytes()
            );
            for sub in [0, 1, 4] {
                let path = sub_account_path(sub);
                let keypair = keypair_at(ABANDON_24, passphrase, &path).unwrap();
                let (secret, address) = seed.ed25519_at(&path).unwrap();
                assert_eq!(&secret, keypair.secret_bytes());
                assert_eq!(address, solana_signer::Signer::pubkey(&keypair));
            }
            let accounts =
                derive_batch(ABANDON_24, passphrase, SOLANA_PATH_TEMPLATE, 0, 3).unwrap();
            for account in accounts {
                assert_eq!(account.path, sub_account_path(account.index));
                assert_eq!(seed.ed25519_at(&account.path).unwrap().1, account.pubkey);
            }
        }
        let seed = Bip39Seed::from_phrase(ABANDON_24, "").unwrap();
        assert_eq!(
            seed.ed25519_at("m/44'/501'/0'/0'").unwrap().1.to_string(),
            "3Cy3YNTFywCmxoxt8n7UH6hg6dLo5uACowX3CFceaSnx"
        );
        assert!(matches!(
            seed.ed25519_at("not a path"),
            Err(DeriveError::Path(_))
        ));
        assert_eq!(
            Bip39Seed::from_phrase("abandon abandon", "").map(|_| ()),
            Err(DeriveError::PhraseLength)
        );
    }

    #[test]
    fn a_seed_is_64_bytes_and_its_mark_is_pinned() {
        let bytes: Vec<u8> = (0..64).collect();
        let seed = Bip39Seed::from_bytes(&bytes).unwrap();
        assert_eq!(seed.as_bytes().as_slice(), bytes.as_slice());
        assert_eq!(hex::encode(seed.mark()), PINNED_MARK);
        for len in [0, 32, 63, 65] {
            assert!(Bip39Seed::from_bytes(&vec![7; len]).is_err(), "{len}");
        }
        // The mark of a phrase's seed, and the seed read back from its bytes.
        let phrase = Bip39Seed::from_phrase(ABANDON_24, "").unwrap();
        assert_eq!(hex::encode(phrase.mark()), PINNED_ABANDON_MARK);
        let again = Bip39Seed::from_bytes(phrase.as_bytes()).unwrap();
        assert_eq!(again.mark(), phrase.mark());
        // Its Debug says nothing of the bytes.
        assert_eq!(format!("{seed:?}"), "Bip39Seed(..)");
    }

    // HMAC-SHA512("Airlock seed mark", 00 01 .. 3f), and of the BIP-39 seed
    // of the 24-word abandon phrase, checked against Python's hmac.
    const PINNED_MARK: &str = "d58fb8a4cbfb61911b486832dc37223a";
    const PINNED_ABANDON_MARK: &str = "9677ad2689e664a2d52fa11e49ff1a14";

    #[test]
    fn the_sub_account_of_a_preset_path_is_its_account() {
        assert_eq!(sub_account_path(0), "m/44'/501'/0'/0'");
        assert_eq!(sub_account_path(12), "m/44'/501'/12'/0'");
        for (path, sub) in [
            ("m/44'/501'/0'/0'", Some(0)),
            ("m/44'/501'/3'/0'", Some(3)),
            ("m/44'/501'/3'", Some(3)),
            ("m/44'/501'", Some(0)),
            ("m/44'/501'/2147483647'/0'", Some(0x7fff_ffff)),
            ("m/44'/501'/3'/1'", None),
            ("m/44'/501'/3'/0'/0'", None),
            ("m/44'/501'/3/0'", None),
            ("m/44'/501'/03'/0'", None),
            ("m/44'/501'/+3'/0'", None),
            ("m/44'/501'/2147483648'/0'", None),
            ("m/44'/60'/0'/0'", None),
            ("m/44'/5010'", None),
            ("m/0'/0'/0'", None),
            ("", None),
        ] {
            assert_eq!(sub_account_of(path), sub, "{path}");
        }
        for sub in [0, 1, 99] {
            assert_eq!(sub_account_of(&sub_account_path(sub)), Some(sub));
        }
    }
}
