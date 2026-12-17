//! How a node names a v2 transaction. **Provisional: every guess about it
//! is in this file.**
//!
//! A legacy, v0 or v1 transaction is named by its fee payer's signature, in
//! base58, and nothing here touches one. A v2 transaction (SIMD-0759) cannot
//! be named by a signature. The Solana SDK's prototype for the Transaction ID
//! discussion (solana-improvement-documents #763, `solana_transaction::txid`)
//! names it by its message hash, and no node runs v2 yet, so how a node's
//! RPC will write that name is not known.
//!
//! The app follows a v2 transaction by [`TxId::MessageHash`], the SDK's
//! transaction id: BLAKE3 of `"solana-tx-message-v1"` then its message, which
//! it computes itself. This module turns that id into the text a node is
//! asked with, and a node's text back into an id:
//!
//! - [`TxNameForm`] lists the forms a node may use, and [`CANDIDATES`] the
//!   order they are tried in.
//! - [`TxNaming`] is what one node has shown so far: what it answered a send
//!   with, and the form it is known to take. [`TxNaming::lookups`] gives the
//!   names to ask it with, the likeliest first.
//! - [`read_name`] reads a name a node wrote, in a list of an address's
//!   transactions for instance.
//!
//! Once a cluster runs v2 and its RPC is known: keep the one form it uses
//! in [`CANDIDATES`] (or reorder them), and fix [`TxNameForm::write`] and
//! [`read_name`] if its text differs from every guess here. Nothing outside
//! this file writes or reads a v2 transaction's name for a node.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

use solana_hash::Hash;
use solana_signature::Signature;
use solana_transaction::txid;
use wallet_core::TxId;

/// How many sent transactions one node's names are kept for.
const KEPT: usize = 256;

/// One way a node may write the name of a v2 transaction.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum TxNameForm {
    /// Whatever the node answered `sendTransaction` with, when that is none
    /// of the forms below.
    NodeReply,
    /// The id as 64 lowercase hexadecimal digits, told from a signature by
    /// its length: how the SDK writes it (`txid::to_hex`).
    TxidHex,
    /// The SDK's index key (`txid::index_key`), the id then 32 bytes of
    /// `0xff`, in base58: what an index keyed by signatures holds it by,
    /// written as a signature is.
    IndexKey,
    /// The recent blockhash then the id, in base58.
    BlockhashTxid,
    /// The id, its 32 bytes in base58.
    TxidBase58,
}

/// The forms a node is asked with, in this order, until it is known which
/// it takes.
pub const CANDIDATES: [TxNameForm; 4] = [
    TxNameForm::TxidHex,
    TxNameForm::IndexKey,
    TxNameForm::BlockhashTxid,
    TxNameForm::TxidBase58,
];

impl TxNameForm {
    /// What this form is, for a log or a test's output.
    pub fn label(self) -> &'static str {
        match self {
            Self::NodeReply => "the node's own reply",
            Self::TxidHex => "hex(txid)",
            Self::IndexKey => "base58(txid || 32 x 0xff)",
            Self::BlockhashTxid => "base58(recent_blockhash || txid)",
            Self::TxidBase58 => "base58(txid)",
        }
    }

    /// The name of the transaction `of` in this form. `None` when the form
    /// needs more of the transaction than is known: the blockhash form needs
    /// its message, which only a transaction sent from here in this session
    /// has.
    pub fn write(self, of: &Named) -> Option<String> {
        let hash = of.hash.as_bytes();
        match self {
            Self::NodeReply => of.reply.clone(),
            Self::TxidHex => Some(txid::to_hex(&of.hash)),
            Self::IndexKey => Some(txid::index_key(&of.hash).to_string()),
            Self::BlockhashTxid => of.blockhash.map(|blockhash| {
                let mut bytes = [0u8; 64];
                bytes[..32].copy_from_slice(&blockhash);
                bytes[32..].copy_from_slice(hash);
                bs58::encode(bytes).into_string()
            }),
            Self::TxidBase58 => Some(bs58::encode(hash).into_string()),
        }
    }
}

/// What is known of one v2 transaction, to write its names from.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Named {
    /// Its id, the SDK's message hash: what the app follows it by.
    pub hash: Hash,
    /// Its recent blockhash, or its nonce's value.
    pub blockhash: Option<[u8; 32]>,
    /// What the node answered when it was sent.
    pub reply: Option<String>,
}

impl Named {
    /// A transaction of which only the id is known.
    pub fn of_hash(hash: Hash) -> Self {
        Self {
            hash,
            blockhash: None,
            reply: None,
        }
    }

    /// The v2 transaction `wire`, of which every form can be written.
    /// `None` when `wire` is not one.
    pub fn of_wire(wire: &[u8]) -> Option<Self> {
        let read = wallet_core::typed_tx::read_v2(wire).ok()?;
        Some(Self {
            hash: read.transaction.txid(),
            blockhash: Some(read.transaction.message.recent_blockhash().to_bytes()),
            reply: None,
        })
    }

    /// Every candidate name that can be written, in the order of
    /// [`CANDIDATES`].
    pub fn candidates(&self) -> Vec<(TxNameForm, String)> {
        CANDIDATES
            .iter()
            .filter_map(|form| Some((*form, form.write(self)?)))
            .collect()
    }
}

/// Reads a name a node wrote: the id it stands for, and the form it is in
/// when that is one a hash can be read back from. A signature is the id of
/// a legacy, v0 or v1 transaction, as ever. `None` for text that is none of
/// them.
///
/// 64 bytes in base58 that are not an index key read as a signature: a
/// node that names a v2 transaction by some other 64 bytes is asked about
/// it by those bytes, which is what it listed.
pub fn read_name(text: &str) -> Option<(TxId, Option<TxNameForm>)> {
    let text = text.trim();
    if let Ok(signature) = text.parse::<Signature>() {
        if let Some(hash) = txid::from_index_key(&signature) {
            return Some((TxId::MessageHash(hash), Some(TxNameForm::IndexKey)));
        }
        return Some((TxId::Signature(signature), None));
    }
    if let Some(hash) = txid::from_hex(text) {
        return Some((TxId::MessageHash(hash), Some(TxNameForm::TxidHex)));
    }
    let mut hash = [0u8; 32];
    match bs58::decode(text).onto(&mut hash) {
        Ok(32) => Some((
            TxId::MessageHash(Hash::new_from_array(hash)),
            Some(TxNameForm::TxidBase58),
        )),
        _ => None,
    }
}

/// What one node has shown of how it names v2 transactions, for as long as
/// the app runs. Every client of the same URL shares it.
#[derive(Debug, Default)]
pub struct TxNaming {
    inner: Mutex<Inner>,
}

#[derive(Debug, Default)]
struct Inner {
    /// The form the node is known to take: it answered a send in it, listed
    /// a transaction in it, or found a transaction asked for in it.
    accepted: Option<TxNameForm>,
    /// The transactions sent from here, by id, oldest first.
    sent: Vec<Named>,
}

impl TxNaming {
    /// The naming of the node at `url`: the same for every client of it.
    pub fn of_node(url: &str) -> Arc<Self> {
        static NODES: OnceLock<Mutex<HashMap<String, Arc<TxNaming>>>> = OnceLock::new();
        NODES
            .get_or_init(Mutex::default)
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .entry(url.to_owned())
            .or_default()
            .clone()
    }

    fn inner(&self) -> std::sync::MutexGuard<'_, Inner> {
        self.inner.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The form the node is known to take, once it has shown one.
    pub fn accepted(&self) -> Option<TxNameForm> {
        self.inner().accepted
    }

    /// What the node answered when the transaction `id` was sent, as it
    /// wrote it.
    pub fn node_reply(&self, id: &Hash) -> Option<String> {
        let inner = self.inner();
        inner
            .sent
            .iter()
            .find(|named| named.hash == *id)
            .and_then(|named| named.reply.clone())
    }

    /// The v2 transaction `wire` was sent, and the node answered `reply`.
    /// Gives the id it is followed by: the hash of its message, whatever
    /// the node answered. A reply in one of the candidate forms shows the
    /// form the node takes. Any other is kept, and asked with first.
    pub fn sent(&self, wire: &[u8], reply: &str) -> Option<Hash> {
        let mut named = Named::of_wire(wire)?;
        let reply = reply.trim();
        let form = named
            .candidates()
            .into_iter()
            .find(|(_, name)| name.eq_ignore_ascii_case(reply))
            .map(|(form, _)| form);
        let mut inner = self.inner();
        match form {
            Some(form) => inner.accepted = Some(form),
            None if reply.is_empty() => {}
            None => named.reply = Some(reply.to_owned()),
        }
        let hash = named.hash;
        inner.sent.retain(|known| known.hash != hash);
        if inner.sent.len() >= KEPT {
            inner.sent.remove(0);
        }
        inner.sent.push(named);
        Some(hash)
    }

    /// The names to ask the node about `id` with, the likeliest first: what
    /// it answered the send with, then the form it is known to take, or
    /// until one is known every candidate that can be written, in the order
    /// of [`CANDIDATES`].
    pub fn lookups(&self, id: &Hash) -> Vec<(TxNameForm, String)> {
        let inner = self.inner();
        let named = inner
            .sent
            .iter()
            .find(|named| named.hash == *id)
            .cloned()
            .unwrap_or_else(|| Named::of_hash(*id));
        let mut out: Vec<(TxNameForm, String)> = Vec::new();
        if let Some(reply) = TxNameForm::NodeReply.write(&named) {
            out.push((TxNameForm::NodeReply, reply));
        }
        match inner
            .accepted
            .and_then(|form| Some((form, form.write(&named)?)))
        {
            Some(known) => out.push(known),
            None => out.extend(named.candidates()),
        }
        out
    }

    /// The node found a transaction asked for by a name in `form`, or wrote
    /// one in it: that is the form it takes.
    pub fn found(&self, form: TxNameForm) {
        if form != TxNameForm::NodeReply {
            self.inner().accepted = Some(form);
        }
    }

    /// Reads a name the node wrote, as [`read_name`] does, and takes its
    /// form as the one the node uses. A name the node answered a send with
    /// is the transaction that was sent.
    pub fn read(&self, text: &str) -> Option<TxId> {
        let text = text.trim();
        {
            let inner = self.inner();
            let sent = inner
                .sent
                .iter()
                .find(|named| named.reply.as_deref() == Some(text));
            if let Some(named) = sent {
                return Some(TxId::MessageHash(named.hash));
            }
        }
        let (id, form) = read_name(text)?;
        // A form already shown stands: a send's answer tells forms apart
        // where a name read alone cannot.
        if let Some(form) = form {
            self.inner().accepted.get_or_insert(form);
        }
        Some(id)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A v2 transfer nobody signed: one Ed25519 signer, on `blockhash`.
    pub(crate) fn v2_wire(blockhash: [u8; 32]) -> Vec<u8> {
        crate::tests::v2_wire(blockhash)
    }

    #[test]
    fn every_form_is_written_from_a_wire_in_the_documented_order() {
        let blockhash = [9u8; 32];
        let wire = v2_wire(blockhash);
        let read = wallet_core::typed_tx::read_v2(&wire).unwrap();
        // The SDK's id: BLAKE3 of the domain then the message, as plain
        // prefixed bytes (not BLAKE3's derive_key mode).
        let id: [u8; 32] = blake3::Hasher::new()
            .update(b"solana-tx-message-v1")
            .update(&read.message)
            .finalize()
            .into();
        let named = Named::of_wire(&wire).unwrap();
        assert_eq!(named.hash.to_bytes(), id);
        assert_ne!(
            id,
            blake3::derive_key("solana-tx-message-v1", &read.message)
        );

        let names = named.candidates();
        let forms: Vec<TxNameForm> = names.iter().map(|(form, _)| *form).collect();
        assert_eq!(forms, CANDIDATES);
        assert_eq!(forms[0], TxNameForm::TxidHex);

        assert_eq!(names[0].1, hex::encode(id));
        assert_eq!(names[0].1.len(), 64);
        let padded = bs58::decode(&names[1].1).into_vec().unwrap();
        assert_eq!(padded.len(), 64);
        assert_eq!(padded[..32], id);
        assert_eq!(padded[32..], [0xff; 32]);
        let with_blockhash = bs58::decode(&names[2].1).into_vec().unwrap();
        assert_eq!(with_blockhash[..32], blockhash);
        assert_eq!(with_blockhash[32..], id);
        assert_eq!(bs58::decode(&names[3].1).into_vec().unwrap(), id);
    }

    /// From the id alone, as after a restart: the forms that need the
    /// message are left out.
    #[test]
    fn an_id_alone_writes_the_forms_a_hash_gives() {
        let hash = Hash::new_from_array([3; 32]);
        let forms: Vec<TxNameForm> = Named::of_hash(hash)
            .candidates()
            .into_iter()
            .map(|(form, _)| form)
            .collect();
        assert_eq!(
            forms,
            [
                TxNameForm::TxidHex,
                TxNameForm::IndexKey,
                TxNameForm::TxidBase58
            ]
        );
    }

    #[test]
    fn a_name_reads_back_as_the_id_it_was_written_from() {
        let hash = Hash::new_from_array([3; 32]);
        let named = Named::of_hash(hash);
        for form in [
            TxNameForm::TxidHex,
            TxNameForm::IndexKey,
            TxNameForm::TxidBase58,
        ] {
            let name = form.write(&named).unwrap();
            assert_eq!(
                read_name(&name),
                Some((TxId::MessageHash(hash), Some(form))),
                "{name}"
            );
        }
        assert_eq!(
            read_name(&txid::to_hex(&hash).to_uppercase()),
            Some((TxId::MessageHash(hash), Some(TxNameForm::TxidHex)))
        );
        // A signature is a signature, and other text is nothing.
        let signature = Signature::from([7u8; 64]);
        assert_eq!(
            read_name(&signature.to_string()),
            Some((TxId::Signature(signature), None))
        );
        for text in ["", "not a name", "0x1234", &"1".repeat(20)] {
            assert_eq!(read_name(text), None, "{text}");
        }
    }

    #[test]
    fn until_the_node_shows_a_form_every_candidate_is_asked_with() {
        let naming = TxNaming::default();
        let wire = v2_wire([9; 32]);
        let named = Named::of_wire(&wire).unwrap();
        assert_eq!(naming.accepted(), None);
        // Not sent from here: the forms its hash gives.
        assert_eq!(naming.lookups(&named.hash).len(), 3);

        // Sent, and the node answered with something of its own: that goes
        // first, then every candidate.
        let id = naming.sent(&wire, "node-made-name").unwrap();
        assert_eq!(id, named.hash);
        assert_eq!(naming.node_reply(&id).as_deref(), Some("node-made-name"));
        let lookups = naming.lookups(&id);
        assert_eq!(
            lookups[0],
            (TxNameForm::NodeReply, "node-made-name".to_owned())
        );
        assert_eq!(lookups[1..], named.candidates());
        assert_eq!(naming.accepted(), None);
        // Its own name read back, from a listing, is the transaction sent.
        assert_eq!(naming.read("node-made-name"), Some(TxId::MessageHash(id)));

        // The node found it by one form: only that one is asked with after.
        naming.found(TxNameForm::IndexKey);
        assert_eq!(naming.accepted(), Some(TxNameForm::IndexKey));
        let lookups = naming.lookups(&id);
        assert_eq!(lookups.len(), 2);
        assert_eq!(lookups[1].0, TxNameForm::IndexKey);
        let other = Hash::new_from_array([4; 32]);
        assert_eq!(
            naming.lookups(&other),
            vec![(
                TxNameForm::IndexKey,
                TxNameForm::IndexKey.write(&Named::of_hash(other)).unwrap()
            )]
        );
    }

    #[test]
    fn a_reply_in_a_candidate_form_shows_the_form_the_node_takes() {
        for form in CANDIDATES {
            let naming = TxNaming::default();
            let wire = v2_wire([9; 32]);
            let named = Named::of_wire(&wire).unwrap();
            let reply = form.write(&named).unwrap();
            let id = naming.sent(&wire, &reply).unwrap();
            assert_eq!(naming.accepted(), Some(form), "{form:?}");
            assert_eq!(naming.node_reply(&id), None);
            assert_eq!(naming.lookups(&id), vec![(form, reply)], "{form:?}");
        }
    }

    /// A form that needs the message cannot be written for a transaction
    /// that was not sent from here: every form its hash gives is asked with.
    #[test]
    fn a_form_that_cannot_be_written_falls_back_to_the_ones_that_can() {
        let naming = TxNaming::default();
        naming.found(TxNameForm::BlockhashTxid);
        let other = Hash::new_from_array([4; 32]);
        assert_eq!(naming.lookups(&other).len(), 3);
    }

    #[test]
    fn a_listing_shows_the_form_and_a_signature_shows_nothing() {
        let naming = TxNaming::default();
        let signature = Signature::from([7u8; 64]);
        assert_eq!(
            naming.read(&signature.to_string()),
            Some(TxId::Signature(signature))
        );
        assert_eq!(naming.accepted(), None);
        let hash = Hash::new_from_array([3; 32]);
        assert_eq!(
            naming.read(&txid::to_hex(&hash)),
            Some(TxId::MessageHash(hash))
        );
        assert_eq!(naming.accepted(), Some(TxNameForm::TxidHex));
        assert_eq!(naming.read("junk"), None);
    }

    #[test]
    fn clients_of_one_node_share_what_it_showed() {
        let one = TxNaming::of_node("http://node.example/a");
        let same = TxNaming::of_node("http://node.example/a");
        let other = TxNaming::of_node("http://node.example/b");
        one.found(TxNameForm::TxidHex);
        assert_eq!(same.accepted(), Some(TxNameForm::TxidHex));
        assert_eq!(other.accepted(), None);
    }
}
