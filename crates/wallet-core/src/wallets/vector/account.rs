//! A Vector account's data.
//!
//! ```text
//!   0..32   nonce        what the next signature has to be made over; zero
//!                        until Initialize has written the whole identity
//!  32..64   seed         sha256(verifier || key it was created with)
//!  64..96   verifier     the program that checks its signatures
//!  96..104  created      the slot it was created in, or last moved to
//!                        another key in (u64 LE)
//! 104       bump
//! 105       system bump  of the account's system PDA
//! 106..108  key length   of the key it was given (u16 LE)
//! 108..110  state length of its state, the start of the identity its key
//!                        changes as it signs (u16 LE): 4 for XMSS, else 0
//! 110       commitment   not zero while the identity is a Migrate's
//!                        commitment to the key it takes next
//! 111       pad
//! 112..     identity     what its verifier reads (see `scheme`)
//! ```
//!
//! An account can be moved to another key, of its scheme or another, by the
//! program's `Migrate`: it keeps its address and seed, takes the new
//! verifier and, in place of its identity, the commitment
//! `SHA256(verifier || key)` to the new key, and has its nonce cleared.
//! Nothing acts for it until that key's `Initialize` lands, which anyone may
//! send, and completes it as a new account's is ([`WalletAccount::Committed`]
//! for the wallet whose key it names). A wallet the app moved so
//! keeps the scheme and key it was created with, its *origin*, which name
//! the account, beside the ones that sign for it now
//! ([`WalletAccount::read_of`], [`VectorAccount::check_for_of`]). An
//! account moved to any other key, finished or not, is one the wallet can no
//! longer act for. Only an XMSS account takes another key of its scheme
//! otherwise, by rotating, so for the other schemes another key is a move.

use super::scheme::{
    initial_key, seed, split_xmss, stored_identity, Origin, SchemeId, BUMP_OFFSET,
    COMMITMENT_OFFSET, CREATED_OFFSET, HEADER_LEN, KEY_LEN_OFFSET, STATE_LEN_OFFSET,
    VERIFIER_OFFSET,
};
use super::VectorError;
use crate::chain::RawAccount;
use crate::ids::SYSTEM_PROGRAM_ID;
use solana_pubkey::Pubkey;

/// What reading and building for a Vector wallet's account takes from the
/// wallet: the account, the scheme and key that sign for it now, and the
/// scheme and key it was created with when the program's `Migrate` moved it
/// since.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct WalletKeys {
    /// The program's account.
    pub account: Pubkey,
    pub scheme: SchemeId,
    /// As its holder has it; for XMSS, the first key it was given.
    pub key: Vec<u8>,
    pub origin: Option<(SchemeId, Vec<u8>)>,
}

impl WalletKeys {
    /// A wallet whose account `key` of `scheme` names, in our program.
    pub fn new(scheme: SchemeId, key: &[u8]) -> Result<Self, VectorError> {
        Ok(Self {
            account: super::address(&super::PROGRAM_ID, scheme, key)?,
            scheme,
            key: key.to_vec(),
            origin: None,
        })
    }

    /// A wallet whose account was created with `origin` and moved to `key`
    /// of `scheme` since, in our program.
    pub fn moved(
        scheme: SchemeId,
        key: &[u8],
        origin: (SchemeId, Vec<u8>),
    ) -> Result<Self, VectorError> {
        Ok(Self {
            account: super::address(&super::PROGRAM_ID, origin.0, &origin.1)?,
            scheme,
            key: key.to_vec(),
            origin: Some(origin),
        })
    }

    /// What names the account, when it is not `key`.
    pub fn origin(&self) -> Option<Origin<'_>> {
        self.origin
            .as_ref()
            .map(|(scheme, key)| (*scheme, key.as_slice()))
    }

    /// [`WalletAccount::read_head_of`] of what the node has at the account.
    pub fn read_head(&self, account: Option<(&RawAccount, usize)>) -> WalletAccount {
        WalletAccount::read_head_of(
            &super::PROGRAM_ID,
            account,
            self.scheme,
            &self.key,
            self.origin(),
        )
    }

    /// [`Self::read_head`] of a whole account.
    pub fn read(&self, account: Option<&RawAccount>) -> WalletAccount {
        self.read_head(account.map(|account| (account, account.data.len())))
    }
}

/// What is at the address of the Vector wallet of a scheme and key, as it
/// bears on that wallet: whether `Initialize` creates or finishes its
/// account, and whether the wallet can act for it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum WalletAccount {
    /// No account the program owns: nothing, or SOL someone sent to the
    /// address before the account was created, which the System program
    /// holds with no data. `Initialize` creates the account either way: it
    /// funds only what the rent still lacks.
    Absent,
    /// The program began to create the account for this key and scheme, and
    /// not every `Initialize` landed. It is `len` bytes long now, and the
    /// `Initialize`s still to come for that length finish it
    /// ([`SchemeId::initialize_transactions`]).
    Unfinished { len: usize },
    /// The program's `Migrate` named the wallet's key for the account, and
    /// that key's first `Initialize` has not landed: the account holds the
    /// commitment to it. Nothing acts for it until the `Initialize`s for no
    /// account length finish it ([`initialize_at`](super::initialize_at)),
    /// which anyone may send.
    Committed,
    /// An XMSS account part way through its rotation: its key signed a
    /// `Migrate` to another XMSS key, whose commitment the account holds,
    /// and that key's `Initialize` has not landed. Whoever has the next key
    /// finishes it ([`initialize_at`](super::initialize_at) for no account
    /// length): the device that prepared it, or the one it gave the
    /// rotation to send. Nothing signs for the account until then.
    Rotating { to: [u8; 32] },
    /// The program's `Migrate` moved the account to a key the wallet does
    /// not hold, of the scheme `now` (`None`: a verifier this build does not
    /// know), whether or not the move has finished.
    Moved { now: Option<SchemeId> },
    /// The wallet's account, complete, holding the wallet's key (for XMSS,
    /// created with it).
    Ready(VectorAccount),
    /// Something else, which no `Initialize` makes into the wallet's
    /// account, and why.
    Unusable(VectorError),
}

impl WalletAccount {
    /// Read `account`, what the node has at the address of the Vector
    /// wallet of `scheme` made from `key` (for XMSS, its first key), under
    /// the Vector program at `program`.
    pub fn read(
        program: &Pubkey,
        account: Option<&RawAccount>,
        scheme: SchemeId,
        key: &[u8],
    ) -> Self {
        Self::read_of(program, account, scheme, key, None)
    }

    /// [`Self::read`] for a wallet whose account `origin` names, the scheme
    /// and key it was created with, when the program's `Migrate` gave it
    /// `key` of `scheme` since. `None` is an account `key` names itself.
    pub fn read_of(
        program: &Pubkey,
        account: Option<&RawAccount>,
        scheme: SchemeId,
        key: &[u8],
        origin: Option<Origin>,
    ) -> Self {
        Self::read_head_of(
            program,
            account.map(|account| (account, account.data.len())),
            scheme,
            key,
            origin,
        )
    }

    /// [`Self::read`] of a read of the account's first bytes, at least
    /// [`HEAD_LEN`](super::HEAD_LEN) of them or all there are, and of `len`, how long the
    /// account is: `(account, len)`. A complete account read so keeps only
    /// what [`VectorAccount::identity`] says.
    pub fn read_head(
        program: &Pubkey,
        account: Option<(&RawAccount, usize)>,
        scheme: SchemeId,
        key: &[u8],
    ) -> Self {
        Self::read_head_of(program, account, scheme, key, None)
    }

    /// [`Self::read_head`] for a wallet whose account `origin` names
    /// ([`Self::read_of`]).
    pub fn read_head_of(
        program: &Pubkey,
        account: Option<(&RawAccount, usize)>,
        scheme: SchemeId,
        key: &[u8],
        origin: Option<Origin>,
    ) -> Self {
        let Some((account, len)) = account else {
            return Self::Absent;
        };
        if account.owner == SYSTEM_PROGRAM_ID && account.data.is_empty() {
            return Self::Absent;
        }
        let initial = match initial_key(scheme, key) {
            Ok(initial) => initial,
            Err(error) => return Self::Unusable(error),
        };
        let (named_scheme, named_key) = origin.unwrap_or((scheme, key));
        let named = match initial_key(named_scheme, named_key) {
            Ok(named) => named,
            Err(error) => return Self::Unusable(error),
        };
        let header = match header(program, account) {
            Ok(header) => header,
            Err(error) => return Self::Unusable(error),
        };
        // The address is the program's PDA of this seed, so the program
        // wrote it there, and kept it through any move.
        if header[32..64] != seed(named_scheme, &named) {
            return Self::Unusable(VectorError::OtherAccount);
        }
        let verifier = Pubkey::new_from_array(
            header[VERIFIER_OFFSET..VERIFIER_OFFSET + 32]
                .try_into()
                .expect("32 bytes"),
        );
        if verifier != scheme.verifier() {
            return Self::Moved {
                now: SchemeId::from_verifier(&verifier),
            };
        }
        // A `Migrate` left the commitment to the key it named: this wallet's,
        // which its `Initialize` gives the account, or another one's.
        if header[COMMITMENT_OFFSET] != 0 {
            let held = &account.data[HEADER_LEN..];
            return if held == seed(scheme, &initial) {
                Self::Committed
            } else if let (true, Ok(to)) = (scheme.is_stateful(), <[u8; 32]>::try_from(held)) {
                Self::Rotating { to }
            } else {
                Self::Moved { now: Some(scheme) }
            };
        }
        // Another key of the same verifier. An XMSS account takes one when
        // it rotates, so only a key that never changes, or an account not
        // finished yet, tells a move apart: the `Initialize` after a
        // `Migrate` writes the new key where the first one was. For a wallet
        // moved here, its key is the one written so. An XMSS identity
        // starts with its leaf, which moves, so its key is read after it.
        let holds_first = match scheme {
            SchemeId::Xmss => {
                split_xmss(&account.data[HEADER_LEN..]).is_some_and(|(held, _)| held == key)
            }
            _ => account.data[HEADER_LEN..].starts_with(&initial),
        };
        let unfinished = header[..32] == [0; 32];
        if !holds_first && (unfinished || !scheme.is_stateful()) {
            return Self::Moved { now: Some(scheme) };
        }
        if unfinished {
            return Self::Unfinished { len };
        }
        match VectorAccount::parse_head(program, account, len).and_then(|held| {
            held.check_for_of(scheme, key, origin)?;
            Ok(held)
        }) {
            Ok(held) => Self::Ready(held),
            Err(VectorError::Migrated { now, .. }) => Self::Moved {
                now: SchemeId::ALL.into_iter().find(|it| it.label() == now),
            },
            Err(error) => Self::Unusable(error),
        }
    }
}

/// What an account the Vector program at `program` owns, and has not
/// finished, is being given: the scheme of its verifier (`None`: one this
/// build does not know), and whether the key written so far is the one its
/// address was made for, under that verifier, so that this is its own
/// creation and not a move. `None` when the program does not own `account`
/// or its nonce is set: a finished account is [`VectorAccount::parse`]'s.
/// Its nonce is cleared while the program creates it or moves it to another
/// key with `Migrate`, and nothing can sign for it until it is finished.
pub fn unfinished_at(program: &Pubkey, account: &RawAccount) -> Option<(Option<SchemeId>, bool)> {
    let header = header(program, account).ok()?;
    if header[..32] != [0; 32] {
        return None;
    }
    let verifier = Pubkey::new_from_array(
        header[VERIFIER_OFFSET..VERIFIER_OFFSET + 32]
            .try_into()
            .expect("32 bytes"),
    );
    let scheme = SchemeId::from_verifier(&verifier);
    let own = scheme.is_some_and(|scheme| {
        account.data[HEADER_LEN..]
            .get(..scheme.initial_key_len())
            .is_some_and(|key| seed(scheme, key) == header[32..64])
    });
    Some((scheme, own))
}

/// The scheme of the verifier the account the Vector program at `program`
/// owns names now, finished or not, and what it keeps after its header.
/// `None` for an account the program does not own, one too short to have a
/// header, or a verifier this build does not know.
pub fn verifier_and_identity<'a>(
    program: &Pubkey,
    account: &'a RawAccount,
) -> Option<(SchemeId, &'a [u8])> {
    let header = header(program, account).ok()?;
    let verifier = Pubkey::new_from_array(
        header[VERIFIER_OFFSET..VERIFIER_OFFSET + 32]
            .try_into()
            .expect("32 bytes"),
    );
    Some((
        SchemeId::from_verifier(&verifier)?,
        &account.data[HEADER_LEN..],
    ))
}

/// [`VectorError::Migrated`], for an account of `was` moved to `now`.
pub fn moved(was: SchemeId, now: Option<SchemeId>) -> VectorError {
    VectorError::Migrated {
        was: was.label(),
        article: was.article(),
        now: now.map_or("one this build does not know", SchemeId::label),
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct VectorAccount {
    /// The scheme of its verifier.
    pub scheme: SchemeId,
    /// What the account's next signature has to be made over. It changes
    /// with every advance that lands.
    pub nonce: [u8; 32],
    /// The SHA-256 of its verifier and the identity it was created with.
    pub seed: [u8; 32],
    /// The slot the account was created in. The program refuses to close it
    /// in that slot.
    pub created: u64,
    /// Its bump, and its system PDA's.
    pub bump: u8,
    pub system_bump: u8,
    /// What it stores after the header, or its first bytes when only the
    /// account's head was read.
    identity: Vec<u8>,
    /// `identity` is all of it.
    whole: bool,
}

impl VectorAccount {
    /// Read an account that belongs to the Vector program at `program` and
    /// is complete. One whose nonce is zero is not a Vector account yet
    /// ([`VectorError::Unfinished`]): its `Initialize`s have not all landed,
    /// or it is zeros someone assigned to the program
    /// ([`Self::finishes_with`] tells the first apart). One whose verifier
    /// this build does not know is [`VectorError::UnknownVerifier`].
    pub fn parse(program: &Pubkey, account: &RawAccount) -> Result<Self, VectorError> {
        Self::parse_head(program, account, account.data.len())
    }

    /// [`Self::parse`] of the first bytes of an account `len` bytes long: at
    /// least [`HEAD_LEN`](super::HEAD_LEN) of them, or all there are. Everything but
    /// [`Self::identity`] reads from them.
    pub fn parse_head(
        program: &Pubkey,
        account: &RawAccount,
        len: usize,
    ) -> Result<Self, VectorError> {
        let header = header(program, account)?;
        let field = |start: usize| -> [u8; 32] {
            let mut out = [0u8; 32];
            out.copy_from_slice(&header[start..start + 32]);
            out
        };
        let nonce = field(0);
        let verifier = Pubkey::new_from_array(field(VERIFIER_OFFSET));
        if nonce == [0; 32] || verifier == Pubkey::default() {
            return Err(VectorError::Unfinished);
        }
        let scheme =
            SchemeId::from_verifier(&verifier).ok_or(VectorError::UnknownVerifier(verifier))?;
        // A complete account holds no commitment: its key's `Initialize`
        // replaced it, and wrote the nonce.
        if header[COMMITMENT_OFFSET] != 0 {
            return Err(VectorError::Unfinished);
        }
        let state_len =
            u16::from_le_bytes([header[STATE_LEN_OFFSET], header[STATE_LEN_OFFSET + 1]]);
        if state_len != scheme.state_len() {
            return Err(VectorError::BadStateLen {
                scheme: scheme.label(),
                found: state_len.into(),
            });
        }
        let whole = account.data.len() == len;
        if len != scheme.account_len()
            || account.data.len() > len
            || (!whole && account.data.len() < HEADER_LEN + scheme.head_identity_len())
        {
            return Err(VectorError::Incomplete {
                scheme: scheme.label(),
                expected: scheme.account_len(),
                found: len,
            });
        }
        let key_len = u16::from_le_bytes([header[KEY_LEN_OFFSET], header[KEY_LEN_OFFSET + 1]]);
        if usize::from(key_len) != scheme.initial_key_len() {
            return Err(VectorError::BadKeyLen {
                scheme: scheme.label(),
                found: key_len.into(),
            });
        }
        let mut created = [0u8; 8];
        created.copy_from_slice(&header[CREATED_OFFSET..CREATED_OFFSET + 8]);
        Ok(Self {
            scheme,
            nonce,
            seed: field(32),
            created: u64::from_le_bytes(created),
            bump: header[BUMP_OFFSET],
            system_bump: header[BUMP_OFFSET + 1],
            identity: account.data[HEADER_LEN..].to_vec(),
            whole,
        })
    }

    /// `account` is one the Vector program at `program` began to create for
    /// `key` under `scheme` and has not finished: its first `Initialize`
    /// landed and a later one did not. The same `Initialize`s finish it
    /// ([`initialize`](super::initialize)): the program checks the key
    /// against the seed again and appends the rest. An account the
    /// program's `Migrate` is moving to another key does not count, though
    /// its nonce is cleared and its seed is this key's: it holds another
    /// verifier or another key, and finishing it would finish that move
    /// ([`WalletAccount::Moved`]).
    pub fn finishes_with(
        program: &Pubkey,
        account: &RawAccount,
        scheme: SchemeId,
        key: &[u8],
    ) -> bool {
        matches!(
            WalletAccount::read(program, Some(account), scheme, key),
            WalletAccount::Unfinished { .. }
        )
    }

    /// This is the account that was created with `key`, as its holder has
    /// it (for XMSS, the first key), under the scheme it has now.
    pub fn created_with(&self, key: &[u8]) -> bool {
        self.created_by(self.scheme, key)
    }

    /// This is the account that was created with `key` under `scheme`,
    /// whatever scheme it has now.
    pub fn created_by(&self, scheme: SchemeId, key: &[u8]) -> bool {
        initial_key(scheme, key).is_ok_and(|initial| self.seed == seed(scheme, &initial))
    }

    /// This is the account of a wallet of `scheme` made from `key`, still of
    /// that scheme and, for a scheme whose key never changes, still holding
    /// that key: what has to hold before the app builds or signs for it.
    /// One the program's `Migrate` moved to another scheme, or to another
    /// key of a scheme whose key never changes, is [`VectorError::Migrated`]:
    /// its key is not the wallet's. Any other is another key's account
    /// ([`VectorError::OtherAccount`]). An XMSS account that holds another
    /// key rotated to it, which is the holder's to check ([`Self::holds`]).
    pub fn check_for(&self, scheme: SchemeId, key: &[u8]) -> Result<(), VectorError> {
        self.check_for_of(scheme, key, None)
    }

    /// [`Self::check_for`] for a wallet whose account `origin` names, the
    /// scheme and key it was created with, when the program's `Migrate`
    /// gave it `key` of `scheme` since ([`WalletAccount::read_of`]).
    pub fn check_for_of(
        &self,
        scheme: SchemeId,
        key: &[u8],
        origin: Option<Origin>,
    ) -> Result<(), VectorError> {
        let (named_scheme, named_key) = origin.unwrap_or((scheme, key));
        if !self.created_by(named_scheme, named_key) {
            return Err(VectorError::OtherAccount);
        }
        if self.scheme != scheme {
            return Err(moved(scheme, Some(self.scheme)));
        }
        if !scheme.is_stateful() && !self.holds(key) {
            return Err(moved(scheme, Some(scheme)));
        }
        Ok(())
    }

    /// What the account stores after its header, as its verifier reads it:
    /// what [`verify`](super::verify) takes. `None` when only the account's
    /// head was read ([`Self::parse_head`]) and the identity is longer.
    pub fn identity(&self) -> Option<&[u8]> {
        self.whole.then_some(self.identity.as_slice())
    }

    /// The key that verifies the account's next signature, as its holder
    /// has it, where the account keeps it. Falcon-512 keeps only a prepared
    /// key, so that one has to come from whoever holds the key:
    /// [`Self::holds`] checks it.
    pub fn current_key(&self) -> Option<&[u8]> {
        match self.scheme {
            SchemeId::Ed25519 => Some(&self.identity),
            SchemeId::MlDsa44 | SchemeId::Mayo2 => self.identity.get(..self.scheme.key_len()),
            SchemeId::Xmss => split_xmss(&self.identity).map(|(key, _)| key),
            SchemeId::Falcon512 => None,
        }
    }

    /// The program's `Migrate` moved the account to a key its address was
    /// not made for: the key it holds, under its verifier now, does not give
    /// the seed it keeps. Told only for a scheme whose key never changes:
    /// an XMSS account rotates to keys its seed does not name, so for it
    /// this is always false.
    pub fn moved_from_its_address(&self) -> bool {
        !self.scheme.is_stateful()
            && self
                .identity
                .get(..self.scheme.initial_key_len())
                .is_none_or(|key| seed(self.scheme, key) != self.seed)
    }

    /// The account's next signature is `key`'s, as its holder has it.
    pub fn holds(&self, key: &[u8]) -> bool {
        match self.scheme {
            SchemeId::Ed25519 | SchemeId::MlDsa44 | SchemeId::Xmss | SchemeId::Mayo2 => {
                self.current_key() == Some(key)
            }
            SchemeId::Falcon512 => {
                stored_identity(self.scheme, key).is_ok_and(|identity| identity == self.identity)
            }
        }
    }

    /// The lowest leaf the chain still accepts a signature from, for a
    /// scheme whose key signs once per leaf.
    pub fn next_leaf(&self) -> Option<u32> {
        match self.scheme {
            SchemeId::Xmss => split_xmss(&self.identity).map(|(_, leaf)| leaf),
            SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => None,
        }
    }
}

/// The header of `account`, when the Vector program at `program` owns it
/// and it is long enough to have one.
fn header<'a>(program: &Pubkey, account: &'a RawAccount) -> Result<&'a [u8], VectorError> {
    if account.owner != *program {
        return Err(VectorError::ForeignOwner {
            owner: account.owner,
            program: *program,
        });
    }
    account.data.get(..HEADER_LEN).ok_or(VectorError::Truncated)
}
