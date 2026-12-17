use serde::{Deserialize, Serialize};
use solana_hash::Hash;
use solana_pubkey::Pubkey;
use solana_signature::Signature;

/// 16-byte wallet id, stored as hex in JSON.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct WalletId(#[serde(with = "hex_bytes")] pub [u8; 16]);

impl WalletId {
    pub fn new() -> Self {
        let mut bytes = [0u8; 16];
        rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut bytes);
        Self(bytes)
    }
}

impl Default for WalletId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for WalletId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&hex::encode(self.0))
    }
}

/// 16-byte id of an account: a recovery phrase kept once in the vault.
/// Stored as hex in JSON, as a [`WalletId`] is.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(transparent)]
pub struct SeedId(#[serde(with = "hex_bytes")] pub [u8; 16]);

impl SeedId {
    pub fn new() -> Self {
        let mut bytes = [0u8; 16];
        rand::RngCore::fill_bytes(&mut rand::rngs::OsRng, &mut bytes);
        Self(bytes)
    }
}

impl Default for SeedId {
    fn default() -> Self {
        Self::new()
    }
}

impl std::fmt::Display for SeedId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&hex::encode(self.0))
    }
}

pub(crate) mod pubkey_string {
    use serde::{Deserialize, Deserializer, Serializer};
    use solana_pubkey::Pubkey;
    use std::str::FromStr;

    pub fn serialize<S: Serializer>(pubkey: &Pubkey, serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&pubkey.to_string())
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Pubkey, D::Error> {
        let text = String::deserialize(deserializer)?;
        Pubkey::from_str(&text).map_err(serde::de::Error::custom)
    }
}

/// A list of addresses, each as its base58 text.
pub(crate) mod pubkey_strings {
    use super::pubkey_string;
    use serde::{Deserialize, Deserializer, Serialize, Serializer};
    use solana_pubkey::Pubkey;

    #[derive(Serialize, Deserialize)]
    #[serde(transparent)]
    struct Key(#[serde(with = "pubkey_string")] Pubkey);

    pub fn serialize<S: Serializer>(keys: &[Pubkey], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.collect_seq(keys.iter().map(|key| Key(*key)))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Vec<Pubkey>, D::Error> {
        let keys = Vec::<Key>::deserialize(deserializer)?;
        Ok(keys.into_iter().map(|key| key.0).collect())
    }
}

/// Bytes, as base64 text.
pub(crate) mod bytes_base64 {
    use base64::engine::general_purpose::STANDARD;
    use base64::Engine;
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&STANDARD.encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<Vec<u8>, D::Error> {
        let text = String::deserialize(deserializer)?;
        STANDARD.decode(text).map_err(serde::de::Error::custom)
    }
}

pub(crate) mod option_pubkey_string {
    use serde::{Deserialize, Deserializer, Serializer};
    use solana_pubkey::Pubkey;
    use std::str::FromStr;

    pub fn serialize<S: Serializer>(
        pubkey: &Option<Pubkey>,
        serializer: S,
    ) -> Result<S::Ok, S::Error> {
        match pubkey {
            Some(pubkey) => serializer.serialize_some(&pubkey.to_string()),
            None => serializer.serialize_none(),
        }
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(
        deserializer: D,
    ) -> Result<Option<Pubkey>, D::Error> {
        let value = Option::<String>::deserialize(deserializer)?;
        value
            .map(|text| Pubkey::from_str(&text).map_err(serde::de::Error::custom))
            .transpose()
    }
}

/// 16 bytes, as hex text.
pub(crate) mod hex_bytes {
    use serde::{Deserialize, Deserializer, Serializer};

    pub fn serialize<S: Serializer>(bytes: &[u8; 16], serializer: S) -> Result<S::Ok, S::Error> {
        serializer.serialize_str(&hex::encode(bytes))
    }

    pub fn deserialize<'de, D: Deserializer<'de>>(deserializer: D) -> Result<[u8; 16], D::Error> {
        let s = String::deserialize(deserializer)?;
        let v = hex::decode(&s).map_err(serde::de::Error::custom)?;
        let arr: [u8; 16] = v
            .try_into()
            .map_err(|_| serde::de::Error::custom("expected 16 bytes"))?;
        Ok(arr)
    }
}

pub const SYSTEM_PROGRAM_ID: Pubkey =
    solana_pubkey::Pubkey::from_str_const("11111111111111111111111111111111");

pub const STAKE_PROGRAM_ID: Pubkey =
    solana_pubkey::Pubkey::from_str_const("Stake11111111111111111111111111111111111111");

pub const TOKEN_PROGRAM_ID: Pubkey =
    solana_pubkey::Pubkey::from_str_const("TokenkegQfeZyiNwAJbNbGKPFXCWuBvf9Ss623VQ5DA");

pub const TOKEN_2022_PROGRAM_ID: Pubkey =
    solana_pubkey::Pubkey::from_str_const("TokenzQdBNbLqP5VEhdkAS6EPFLC1PHnBqCXEpPxuEb");

pub const ASSOCIATED_TOKEN_PROGRAM_ID: Pubkey =
    solana_pubkey::Pubkey::from_str_const("ATokenGPvbdGVxr1b2hvZbsiqW5xWH25efTNsLJA8knL");

/// The SPL Memo program (v2).
pub const MEMO_PROGRAM_ID: Pubkey =
    solana_pubkey::Pubkey::from_str_const("MemoSq4gqABAXKb96qnH8TysNcWxMyWCqXgDLGmfcHr");

/// Wrapped SOL under Token.
pub const NATIVE_MINT: Pubkey =
    solana_pubkey::Pubkey::from_str_const("So11111111111111111111111111111111111111112");

/// Wrapped SOL under Token-2022.
pub const NATIVE_MINT_2022: Pubkey =
    solana_pubkey::Pubkey::from_str_const("9pan9bMn5HatX4EJdBwg9VgCa7Uz5HL8N1m5D3NdXejP");

pub const COMPUTE_BUDGET_PROGRAM_ID: Pubkey =
    solana_pubkey::Pubkey::from_str_const("ComputeBudget111111111111111111111111111111");

/// The program that owns every address lookup table.
pub const ADDRESS_LOOKUP_TABLE_PROGRAM_ID: Pubkey =
    solana_pubkey::Pubkey::from_str_const("AddressLookupTab1e1111111111111111111111111");

pub const SQUADS_V4_PROGRAM_ID: Pubkey =
    Pubkey::from_str_const("SQDS4ep65T869zMMBKyuUq6aD6EgTu8psMjkvj52pCf");
pub const SQUADS_SMART_ACCOUNT_PROGRAM_ID: Pubkey =
    Pubkey::from_str_const("SMRTzfY6DfH5ik3TKiyLFfXexV8uSG3d2UksSCYdunG");

/// The Squads clear signing program, a companion to Squads v4 on devnet: its
/// `verifyProposal` carries what a proposal's vault transaction holds and
/// aborts unless the chain stores exactly that.
pub const SQUADS_CLEAR_SIGNING_PROGRAM_ID: Pubkey =
    Pubkey::from_str_const("7xs3LhQjKoCGfXm2qst7LUhismrG1bGxz5Jw6AHij7eu");

/// The SPL Governance program Realms runs, on mainnet and devnet.
pub const REALMS_GOVERNANCE_PROGRAM_ID: Pubkey =
    Pubkey::from_str_const("GovER5Lthms3bLBqWub97yVrMmEogzX7xNjdXpPPCVZw");

pub fn short_pubkey(pubkey: &Pubkey) -> String {
    let s = pubkey.to_string();
    if s.len() <= 10 {
        s
    } else {
        format!("{}…{}", &s[..5], &s[s.len() - 5..])
    }
}

/// What names a transaction on chain.
///
/// A legacy, v0 or v1 transaction is named by its fee payer's signature. A
/// v2 transaction (SIMD-0759) cannot be: a signer's entry may be of a scheme
/// whose signing is randomized, so one transaction has many valid
/// signatures. It is named by its transaction id, the hash of its message,
/// as the SDK defines it ([`solana_transaction::txid`], from the transaction
/// id discussion, solana-improvement-documents #763, which is not decided).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord)]
pub enum TxId {
    /// The fee payer's signature, written in base58.
    Signature(Signature),
    /// The message hash of a v2 transaction, BLAKE3 of
    /// `"solana-tx-message-v1" || message`, written as 64 lowercase
    /// hexadecimal digits.
    MessageHash(Hash),
}

impl TxId {
    /// The id of the v2 transaction whose message, version byte included, is
    /// `message`.
    pub fn of_v2_message(message: &[u8]) -> Self {
        Self::MessageHash(solana_message::VersionedMessage::txid_raw_message(message))
    }

    /// The signature, for a transaction named by one. `None` for a v2
    /// transaction.
    pub fn signature(&self) -> Option<Signature> {
        match self {
            Self::Signature(signature) => Some(*signature),
            Self::MessageHash(_) => None,
        }
    }

    /// What the id is called where it is shown: a v2 transaction's is not
    /// a signature, and must not be read as one.
    pub fn label(&self) -> &'static str {
        match self {
            Self::Signature(_) => "Signature",
            Self::MessageHash(_) => "Message hash",
        }
    }

    /// What the button that copies it is called.
    pub fn copy_label(&self) -> &'static str {
        match self {
            Self::Signature(_) => "Copy signature",
            Self::MessageHash(_) => "Copy message hash",
        }
    }

    /// The message hash that names a v2 transaction. `None` for any other.
    pub fn message_hash(&self) -> Option<Hash> {
        match self {
            Self::Signature(_) => None,
            Self::MessageHash(hash) => Some(*hash),
        }
    }
}

/// The bytes of the id: a signature's 64, or a message hash's 32.
impl AsRef<[u8]> for TxId {
    fn as_ref(&self) -> &[u8] {
        match self {
            Self::Signature(signature) => signature.as_ref(),
            Self::MessageHash(hash) => hash.as_ref(),
        }
    }
}

impl From<Signature> for TxId {
    fn from(signature: Signature) -> Self {
        Self::Signature(signature)
    }
}

impl From<Hash> for TxId {
    fn from(hash: Hash) -> Self {
        Self::MessageHash(hash)
    }
}

impl std::fmt::Display for TxId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Signature(signature) => signature.fmt(f),
            Self::MessageHash(hash) => f.write_str(&solana_transaction::txid::to_hex(hash)),
        }
    }
}

/// Text that is neither a signature in base58 nor 64 hexadecimal digits.
#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
#[error("a transaction id is a signature in base58, or 64 hexadecimal digits")]
pub struct BadTxId;

impl std::str::FromStr for TxId {
    type Err = BadTxId;

    /// Reads either form. The two cannot be confused: a signature is 64
    /// bytes, which base58 writes in 86 to 88 characters, and a message hash
    /// is 64 digits.
    fn from_str(text: &str) -> Result<Self, BadTxId> {
        let text = text.trim();
        if let Ok(signature) = text.parse::<Signature>() {
            return Ok(Self::Signature(signature));
        }
        solana_transaction::txid::from_hex(text)
            .map(Self::MessageHash)
            .ok_or(BadTxId)
    }
}

/// As a file keeps it. A signature is written as `Signature` writes itself,
/// so a file written before v2 reads as it did and is written the same, and
/// a message hash as its 64 hexadecimal digits. Either reads back, as does a
/// signature written in base58.
impl Serialize for TxId {
    fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
        match self {
            Self::Signature(signature) => signature.serialize(serializer),
            Self::MessageHash(hash) => {
                serializer.serialize_str(&solana_transaction::txid::to_hex(hash))
            }
        }
    }
}

impl<'de> Deserialize<'de> for TxId {
    fn deserialize<D: serde::Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
        struct Either;

        impl<'de> serde::de::Visitor<'de> for Either {
            type Value = TxId;

            fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                f.write_str("a signature, or the 64 hexadecimal digits of a message hash")
            }

            fn visit_str<E: serde::de::Error>(self, text: &str) -> Result<TxId, E> {
                text.parse().map_err(E::custom)
            }

            fn visit_bytes<E: serde::de::Error>(self, bytes: &[u8]) -> Result<TxId, E> {
                Signature::try_from(bytes)
                    .map(TxId::Signature)
                    .map_err(|_| E::invalid_length(bytes.len(), &self))
            }

            fn visit_seq<A: serde::de::SeqAccess<'de>>(self, mut seq: A) -> Result<TxId, A::Error> {
                let mut bytes = [0u8; 64];
                for (at, byte) in bytes.iter_mut().enumerate() {
                    *byte = seq
                        .next_element()?
                        .ok_or_else(|| serde::de::Error::invalid_length(at, &self))?;
                }
                if seq.next_element::<u8>()?.is_some() {
                    return Err(serde::de::Error::invalid_length(65, &self));
                }
                Ok(TxId::Signature(Signature::from(bytes)))
            }
        }

        deserializer.deserialize_any(Either)
    }
}

#[cfg(test)]
mod tx_id_tests {
    use super::*;

    #[test]
    fn a_signature_is_written_in_base58_and_a_message_hash_in_hex() {
        let signature = Signature::from([7u8; 64]);
        let by_signature = TxId::from(signature);
        assert_eq!(by_signature.to_string(), signature.to_string());
        assert_eq!(by_signature.signature(), Some(signature));
        assert_eq!(by_signature.message_hash(), None);
        assert_eq!(by_signature.label(), "Signature");
        assert_eq!(by_signature.copy_label(), "Copy signature");
        assert_eq!(by_signature.to_string().parse(), Ok(by_signature));

        let by_hash = TxId::of_v2_message(&[0x82, 1, 2, 3]);
        let text = by_hash.to_string();
        assert_eq!(text.len(), 64);
        assert!(text.bytes().all(|b| b.is_ascii_hexdigit()));
        assert_eq!(by_hash.signature(), None);
        assert_eq!(by_hash.label(), "Message hash");
        assert_eq!(by_hash.copy_label(), "Copy message hash");
        assert_eq!(by_hash.as_ref().len(), 32);
        assert_eq!(
            by_hash.message_hash(),
            Some(solana_message::VersionedMessage::txid_raw_message(&[
                0x82, 1, 2, 3
            ]))
        );
        assert_eq!(text.parse(), Ok(by_hash));
        assert_eq!(format!(" {} \n", text.to_uppercase()).parse(), Ok(by_hash));
        assert_ne!(by_hash, by_signature);
    }

    /// A file written before v2 holds a signature as `Signature` wrote it.
    /// It reads as that signature, and is written back the same.
    #[test]
    fn a_signature_is_kept_as_it_always_was_and_a_message_hash_as_hex() {
        let signature = Signature::from([7u8; 64]);
        let old = serde_json::to_string(&signature).unwrap();
        let read: TxId = serde_json::from_str(&old).unwrap();
        assert_eq!(read, TxId::Signature(signature));
        assert_eq!(serde_json::to_string(&read).unwrap(), old);
        // In base58 too, as the history keeps it.
        let text = format!("\"{signature}\"");
        assert_eq!(serde_json::from_str::<TxId>(&text).unwrap(), read);

        let by_hash = TxId::of_v2_message(&[0x82, 1, 2, 3]);
        let kept = serde_json::to_string(&by_hash).unwrap();
        assert_eq!(kept, format!("\"{by_hash}\""));
        assert_eq!(serde_json::from_str::<TxId>(&kept).unwrap(), by_hash);

        for bad in [
            "[1,2,3]",
            "\"abc\"",
            "7",
            &format!("[{}0]", "0,".repeat(64)),
        ] {
            assert!(serde_json::from_str::<TxId>(bad).is_err(), "{bad}");
        }
    }

    /// The id is the SDK's transaction id: BLAKE3 of
    /// `"solana-tx-message-v1" || message`, in lowercase hexadecimal. The
    /// value is the SDK's own test vector.
    #[test]
    fn a_message_hash_is_the_sdk_s_transaction_id() {
        assert_eq!(
            TxId::of_v2_message(&[]).to_string(),
            "794a539e81ca6392362871431c3db146c088f025db658ed4d7047d6f7e4cf7b8"
        );
    }

    #[test]
    fn other_text_is_not_an_id() {
        for text in ["", "abc", &"g".repeat(64), &"1".repeat(63), &"0".repeat(65)] {
            assert_eq!(text.parse::<TxId>(), Err(BadTxId), "{text}");
        }
    }
}
