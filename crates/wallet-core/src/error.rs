use solana_pubkey::Pubkey;
use thiserror::Error;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum BuildError {
    #[error("offline builds need a durable nonce (recent blockhash is online-only)")]
    BlockhashOffline,
    #[error("compiled transaction is {len} bytes; a v1 transaction holds at most {max}", max = crate::limits::MAX_TRANSACTION_SIZE)]
    TooLarge { len: usize },
    /// As [`Self::TooLarge`], for a v2 transaction, which holds more.
    #[error("compiled transaction is {len} bytes; a v2 transaction holds at most {max}", max = solana_message::v2::MAX_TRANSACTION_SIZE)]
    TooLargeV2 { len: usize },
    #[error("{0}")]
    Message(String),
}

impl BuildError {
    /// The transaction was too large for its format: its size, and the most
    /// its format holds.
    pub fn too_large(&self) -> Option<(usize, usize)> {
        match self {
            Self::TooLarge { len } => Some((*len, crate::limits::MAX_TRANSACTION_SIZE)),
            Self::TooLargeV2 { len } => Some((*len, solana_message::v2::MAX_TRANSACTION_SIZE)),
            _ => None,
        }
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum DecodeError {
    #[error("payload is not a Solana transaction v1 (expected 0x81 prefix)")]
    NotV1,
    /// A v2 transaction (SIMD-0759) where only a v1 one is taken: a path
    /// that rebuilds or wraps what it reads as a v1 transaction.
    #[error("this is a v2 transaction (typed signatures), which cannot be carried or signed this way yet")]
    V2NotCarried,
    #[error("transaction is truncated or corrupt")]
    Truncated,
    #[error("instruction references an account that is not in this message")]
    BadAccountIndex,
    #[error("address lookup table {0} is missing")]
    MissingLookupTable(Pubkey),
    #[error("an address lookup table index is past the end of the table")]
    LookupIndexOutOfRange,
    #[error("{0}")]
    Message(String),
}

pub use wallet_vault::VaultError;

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum RpcError {
    #[error("RPC is disabled in offline mode")]
    Offline,
    #[error("RPC timed out")]
    Timeout,
    /// No connection to the node could be made, so nothing reached it.
    #[error("The node could not be reached: {0}")]
    Unreachable(String),
    /// The request may have reached the node, and no answer came back that
    /// could be read.
    #[error("The node gave no answer: {0}")]
    NoAnswer(String),
    /// The node has not reached the slot the read asked for yet.
    #[error("The node has not caught up with the chain yet")]
    Behind,
    /// The node, or a proxy in front of it, says it is being asked too often.
    #[error("The node says it is getting too many requests")]
    RateLimited,
    #[error("{0}")]
    Message(String),
}

impl RpcError {
    /// The node did not answer at all, so asking it again right away would
    /// not answer either. A node that answered with an error is not down.
    pub fn is_down(&self) -> bool {
        matches!(
            self,
            Self::Offline | Self::Timeout | Self::Unreachable(_) | Self::NoAnswer(_)
        )
    }

    /// Asking about the next thing right away would only be refused as well.
    pub fn stops_a_read(&self) -> bool {
        self.is_down() || matches!(self, Self::RateLimited)
    }

    /// A transaction sent with this result may still land: the node did not
    /// say no, and it may have taken it before the answer was lost.
    pub fn may_have_gone_out(&self) -> bool {
        matches!(self, Self::Timeout | Self::NoAnswer(_))
    }
}

#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum SignError {
    #[error("this wallet cannot sign")]
    CannotSign,
    #[error("signer does not match required pubkey")]
    WrongPubkey,
    #[error("none of the required signers are unlocked locally")]
    NoLocalSigner,
    #[error("The nonce of the Vector account {0} is not known here. Scan the transaction's context note, or read the account while online.")]
    NoNonce(Pubkey),
    #[error(transparent)]
    Vector(#[from] VectorError),
    #[error("{0}")]
    Message(String),
}

/// A seed phrase, derivation path or pasted private key that cannot be used.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum DeriveError {
    #[error("Derivation path is required.")]
    PathRequired,
    #[error("This path has no * to vary.")]
    NoWildcard,
    #[error("Use a single * for the account index.")]
    ManyWildcards,
    #[error("Derivation path: {0}")]
    Path(String),
    #[error("Seed phrase must be 12, 15, 18, 21, or 24 words.")]
    PhraseLength,
    #[error("Seed phrase is not a valid English mnemonic.")]
    PhraseInvalid,
    #[error("Private key is required.")]
    KeyRequired,
    #[error("JSON keypair: {0}")]
    KeyJson(String),
    #[error("Not a base58 private key.")]
    KeyBase58,
    #[error("Invalid hex.")]
    KeyHex,
    #[error("Expected a 32-byte seed or a 64-byte keypair.")]
    KeyLength,
    #[error("{0}")]
    Key(String),
}

/// An address-book file that cannot be written or read.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum BookFileError {
    #[error("could not write the address book: {0}")]
    Encode(String),
    #[error("that is not an address book file: {0}")]
    NotABook(String),
    #[error("that file has no addresses to import")]
    Empty,
}

/// What goes wrong with a Vector key, account, signature or transaction.
#[derive(Debug, Error, Clone, PartialEq, Eq)]
pub enum VectorError {
    #[error("A {scheme} key is {expected} bytes, and this one is {found}.")]
    KeyLength {
        scheme: &'static str,
        expected: usize,
        found: usize,
    },
    #[error("A {scheme} signature is {expected} bytes, and this one is {found}.")]
    SignatureLength {
        scheme: &'static str,
        expected: usize,
        found: usize,
    },
    #[error("That is not a {scheme} key. Paste an Ed25519 key in base58, and any other as hex.")]
    BadKeyText { scheme: &'static str },
    #[error("This {scheme} key cannot sign for an account: it is not a point that can sign, or it is one anyone could sign for.")]
    KeyRefused { scheme: &'static str },
    #[error("No address can be derived for this key.")]
    NoAddress,
    #[error("That is not a recovery phrase: it takes 12, 15, 18, 21 or 24 English words with a valid checksum.")]
    BadPhrase,
    #[error(
        "No key this recovery phrase makes, up to number {searched}, is the key the account holds."
    )]
    NotFromPhrase { searched: u32 },
    #[error("This account belongs to {owner}, not to the Vector program {program}.")]
    ForeignOwner { owner: Pubkey, program: Pubkey },
    #[error("This account is too short to be a Vector account.")]
    Truncated,
    #[error("This account is still being created: not every Initialize of it has landed, so it is not a Vector account yet.")]
    Unfinished,
    #[error("This Vector account is checked by the verifier program {0}, which this build does not know.")]
    UnknownVerifier(Pubkey),
    #[error("This {scheme} account is {found} bytes, and one is {expected}.")]
    Incomplete {
        scheme: &'static str,
        expected: usize,
        found: usize,
    },
    #[error("This {scheme} account says its key is {found} bytes, which is not the length of a {scheme} key.")]
    BadKeyLen { scheme: &'static str, found: usize },
    #[error("This {scheme} account says its state is {found} bytes, which is not the length of a {scheme} account's state.")]
    BadStateLen { scheme: &'static str, found: usize },
    /// The program's `Migrate` moved the account to a key this wallet does
    /// not hold: of another scheme, or (`was` and `now` the same) another
    /// key of its own, which an Ed25519, Falcon-512, ML-DSA-44 or MAYO-2 account
    /// never takes otherwise. Finished or not, the wallet can no longer act
    /// for it.
    #[error("{}", moved_words(.was, .article, .now))]
    Migrated {
        was: &'static str,
        /// "a" or "an", as `was` is read aloud.
        article: &'static str,
        now: &'static str,
    },
    #[error("This Vector account was made for another key than this wallet's.")]
    OtherAccount,
    #[error("A {scheme} account keeps its key, so its Verify carries no update.")]
    KeepsItsKey { scheme: &'static str },
    #[error("A {scheme} account names its next leaf in every Verify.")]
    NeedsNextKey { scheme: &'static str },
    #[error("This XMSS signature is made with a leaf the account has already used, so it cannot land. Build the transaction again on the online device: it names the account's next leaf.")]
    LeafUsed,
    #[error("This XMSS signature is made with the last leaf of its key, and the transaction does not move the account to a new key. The last leaf only signs that move: use Rotate key on the device that holds it.")]
    TreeExhausted,
    #[error("{0} does not sign this transaction with a leaf of the XMSS key it keeps. Only such a signer can be built for another leaf: a transaction that moves an account to a new key leaves the leaf to the device that holds the key.")]
    NoLeafNamed(Pubkey),
    #[error("The chain says {account} has used every leaf of its key below {lowest}, so leaf {leaf} cannot sign for it. Build for leaf {lowest} or above.")]
    LeafBelowChain {
        account: Pubkey,
        leaf: u32,
        lowest: u32,
    },
    #[error("Leaf {leaf} is among the last leaves of the key of {account}, which are kept for moving it to its next key, so nothing else is built for it. Use Rotate key on the device that holds the key, and send that first.")]
    LeafKeptForRotation { account: Pubkey, leaf: u32 },
    #[error("A {scheme} Verify carries {expected} bytes of state to write, not {found}.")]
    UpdateLength {
        scheme: &'static str,
        expected: usize,
        found: usize,
    },
    #[error("The next leaf this {scheme} Verify names is not the one after its signature's, which its verifier takes.")]
    BadNextKey { scheme: &'static str },
    #[error("What this {scheme} account holds is not a key its verifier can read.")]
    BadIdentity { scheme: &'static str },
    #[error("An Advance needs at least one account to sign.")]
    NoSigners,
    #[error("An Advance lists at most 254 accounts, and this one would list {0}.")]
    TooManySigners(usize),
    #[error("{0} is listed twice in one Advance. An account signs once per transaction.")]
    SignerTwice(Pubkey),
    #[error("A Passthrough carries at most 255 instructions, and this one would carry {0}.")]
    TooManyInstructions(usize),
    #[error("Instruction {} of this Passthrough has {found} accounts, and the program calls one with at most 64.", index + 1)]
    InnerAccounts { index: usize, found: usize },
    #[error("Instruction {} of this Passthrough has {found} bytes of data, and at most 65,535 fit.", index + 1)]
    InnerData { index: usize, found: usize },
    #[error("This Passthrough would list {0} accounts, and one instruction lists at most 255. Split what it runs into more than one transaction.")]
    PassthroughAccounts(usize),
    #[error("A Passthrough runs as at most 16 accounts, and this one would run as {0}.")]
    TooManyPassthroughSigners(usize),
    #[error("This transaction has no Advance of the Vector program.")]
    NoAdvance,
    #[error("This transaction has two Advances of the Vector program. Each would have to sign the other's signatures, so neither can be signed.")]
    TwoAdvances,
    #[error("The Advance in this transaction lists other accounts or schemes than the ones it is being signed for.")]
    AdvanceMismatch,
    #[error("The Advance in this transaction is malformed: it lists no accounts, more than one instruction holds, or data other than its expiry.")]
    MalformedAdvance,
    #[error("The Advance in this transaction does not come right after one Verify for each account it lists, in order.")]
    MissingVerify,
    #[error("A Verify before the Advance in this transaction is malformed: {0}.")]
    MalformedVerify(&'static str),
    #[error("The Verifys in this transaction name another message than the one the transaction and its accounts' nonces make: it changed after it was built, or a nonce moved, so no signature made for it could land. Nothing was signed. Build the transaction again on the online device, and bring its context note here with it: every signer needs every signer's current nonce.")]
    MessageMismatch,
    #[error("That wallet is not a Vector wallet in this vault.")]
    NotVector,
    #[error("The key kept for {wallet} cannot be read.")]
    BadHeldKey { wallet: String },
    #[error("The key of {0} is not on this device. Sign on the device that holds it.")]
    SignedElsewhere(String),
    #[error("This build cannot sign with a {scheme} key yet.")]
    CannotSign { scheme: &'static str },
    #[error("The key that signs for {wallet} here is not the key its account was created with.")]
    NotTheKey { wallet: String },
    #[error("The {scheme} key could not sign.")]
    SigningFailed { scheme: &'static str },
    #[error("This {scheme} signature does not verify: it was made over other instructions, at another nonce, or by another key.")]
    DoesNotVerify { scheme: &'static str },
    #[error("{0} is marked writable in this transaction, and the runtime will not let it be written. Its flag would differ from what was signed, so the signature could not land. Remove the write.")]
    DemotedWritable(Pubkey),
    #[error("This transaction checks the signature of {0} with another verifier program than the scheme of its wallet here, or than the one its account was read with. Nothing was taken from its context note, and nothing was signed. Build the transaction again from the wallet.")]
    NoteScheme(Pubkey),
    #[error("This transaction hands {0} to a key this device did not make for it. Whoever holds that key would control the account, so it is not signed.")]
    RotatesElsewhere(Pubkey),
    #[error("The key that signs for {0} here is not the one the account holds now. If a transaction that replaces its key has landed, install the next key on the Wallets screen.")]
    NotCurrentKey(Pubkey),
    #[error("What the hash-based key of {0} signs has to be recorded before it signs.")]
    NotReserved(Pubkey),
    #[error("This is not a Passthrough instruction.")]
    NotPassthrough,
    #[error("This Passthrough instruction is malformed: {0}.")]
    MalformedPassthrough(&'static str),
}

/// What [`VectorError::Migrated`] says.
fn moved_words(was: &str, article: &str, now: &str) -> String {
    if was == now {
        format!("This {was} account was moved to another {now} key, which this wallet does not hold. This wallet can no longer act for it.")
    } else {
        format!("This account was made as {article} {was} account and now uses another scheme, {now}: it was moved to another key, which this wallet does not hold. This wallet can no longer act for it.")
    }
}
