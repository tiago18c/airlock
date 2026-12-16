//! What the chain has where each kind of a sub-account would be, so the
//! Wallets screen can say it beside a kind not added yet, and find the
//! wallets a phrase typed in already has.

use crate::vector::transactions_left;
use solana_pubkey::Pubkey;
use wallet_core::seed_status::Candidate;
use wallet_core::vector::{leaves_left, moved, SchemeId, VectorError, WalletAccount, HEAD_LEN};
use wallet_core::{RawAccount, RpcError, SeedKind, SolanaRpc};

/// What the chain has for one kind.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct KindStatus {
    pub kind: SeedKind,
    /// The wallet's address.
    pub address: Pubkey,
    /// What the wallet's address holds. 0 when the chain has nothing there.
    pub lamports: u64,
    /// What a Vector kind's account is. `None` for the Key and the Signer,
    /// which have no account to initialize.
    pub vector: Option<VectorState>,
}

/// What is at a Vector kind's account.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum VectorState {
    /// Nothing the program owns: it can be initialized. SOL sent to the
    /// account's address first stays there, and goes toward its rent.
    Absent,
    /// The program began to create the account for this kind's key and
    /// not every `Initialize` landed: `left` transactions, as planned now,
    /// finish it ([`transactions_left`]), and Initialize goes on with them.
    /// It holds `holds` lamports toward its rent already.
    PartWay { left: usize, holds: u64 },
    /// A complete account of the program.
    Ready {
        /// What its next signature is made over.
        nonce: [u8; 32],
        /// For XMSS, the leaves of its current key still to sign with.
        /// `None` for every other scheme.
        leaves_left: Option<u32>,
    },
    /// An account that is not a complete one of the program for this kind:
    /// another owner, one moved to another key by `Migrate`, finished or
    /// not, a verifier this build does not know. Nothing can be initialized
    /// over it.
    Unusable(VectorError),
}

impl VectorState {
    /// What `raw`, the head of the account of the kind of `scheme` made from
    /// `key` and how long it is, says: [`WalletAccount::read_head`], the
    /// one reading the Wallets list, Initialize and signing make of it.
    fn of(
        program: &Pubkey,
        scheme: SchemeId,
        key: &[u8],
        raw: Option<(&RawAccount, usize)>,
    ) -> Self {
        match WalletAccount::read_head(program, raw, scheme, key) {
            WalletAccount::Absent => Self::Absent,
            WalletAccount::Unfinished { len } => Self::PartWay {
                left: transactions_left(scheme, Some(len)),
                holds: raw.map_or(0, |(raw, _)| raw.lamports),
            },
            // A `Migrate` named this key: its `Initialize`s finish the
            // account as they would create it.
            WalletAccount::Committed => Self::PartWay {
                left: transactions_left(scheme, None),
                holds: raw.map_or(0, |(raw, _)| raw.lamports),
            },
            // Part way through a rotation, which only the rotation sent
            // again finishes.
            WalletAccount::Rotating { .. } => Self::Unusable(VectorError::Unfinished),
            WalletAccount::Ready(account) => Self::Ready {
                nonce: account.nonce,
                leaves_left: account.next_leaf().map(leaves_left),
            },
            WalletAccount::Moved { now } => Self::Unusable(moved(scheme, now)),
            WalletAccount::Unusable(error) => Self::Unusable(error),
        }
    }
}

/// What the chain has at each of `candidates`, under the Vector program at
/// `program`: one [`KindStatus`] per candidate, in their order.
///
/// Every address and every Vector account is read in one request, each
/// account's first [`HEAD_LEN`] bytes only: a MAYO-2 account is 122 KB, and
/// its head says all this needs. Each account is read as the Wallets list,
/// Initialize and signing read it ([`WalletAccount::read_head`], with the
/// key the candidate was made from), so they agree on what is there. SOL and existence only: no token
/// balances. A Signer's nonce account depends on who paid for it, so it is
/// not read.
pub async fn read_status(
    rpc: &dyn SolanaRpc,
    program: &Pubkey,
    candidates: &[Candidate],
) -> Result<Vec<KindStatus>, RpcError> {
    let mut addresses = Vec::with_capacity(candidates.len() * 2);
    for candidate in candidates {
        addresses.push(candidate.address);
        addresses.extend(candidate.account);
    }
    if addresses.is_empty() {
        return Ok(Vec::new());
    }
    let read = rpc.get_account_heads(&addresses, HEAD_LEN).await?;
    let mut read = read.into_iter();
    let mut next = || read.next().flatten();
    Ok(candidates
        .iter()
        .map(|candidate| {
            let lamports = next().map_or(0, |(raw, _)| raw.lamports);
            let vector = candidate.account.map(|_| {
                let raw = next();
                match candidate.kind {
                    SeedKind::Vector { scheme } => VectorState::of(
                        program,
                        scheme,
                        &candidate.key,
                        raw.as_ref().map(|(raw, len)| (raw, *len)),
                    ),
                    // A candidate no build makes: nothing to read it as.
                    SeedKind::Key | SeedKind::Signer | SeedKind::TypedSigner { .. } => {
                        VectorState::Unusable(VectorError::OtherAccount)
                    }
                }
            });
            KindStatus {
                kind: candidate.kind,
                address: candidate.address,
                lamports,
                vector,
            }
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::testing::{pk, FakeRpc};
    use std::sync::OnceLock;
    use wallet_core::vector::{
        initial_key, new_held_key, seed, stored_identity, HEADER_LEN, PROGRAM_ID, XMSS_LEAVES,
    };

    fn system(lamports: u64) -> RawAccount {
        RawAccount {
            lamports,
            data: Vec::new(),
            owner: Pubkey::default(),
            executable: false,
            rent_epoch: 0,
        }
    }

    /// A key of each scheme, in [`SchemeId::ALL`]'s order, and another.
    fn keys() -> &'static [(Vec<u8>, Vec<u8>)] {
        static KEYS: OnceLock<Vec<(Vec<u8>, Vec<u8>)>> = OnceLock::new();
        KEYS.get_or_init(|| {
            SchemeId::ALL
                .into_iter()
                .map(|scheme| (new_held_key(scheme).0, new_held_key(scheme).0))
                .collect()
        })
    }

    fn key_of(scheme: SchemeId) -> &'static [u8] {
        &keys()[place(scheme).0 - 2].0
    }

    fn other_key_of(scheme: SchemeId) -> &'static [u8] {
        &keys()[place(scheme).0 - 2].1
    }

    /// The account of `scheme`'s `key` as the program writes it once
    /// complete, with nonce `[5; 32]`, made for `first`: `key` itself, or
    /// the key `Migrate` moved it from.
    fn complete(scheme: SchemeId, first: &[u8], key: &[u8]) -> RawAccount {
        let mut data = vec![0u8; HEADER_LEN];
        data[..32].copy_from_slice(&[5; 32]);
        data[32..64].copy_from_slice(&seed(scheme, &initial_key(scheme, first).unwrap()));
        data[64..96].copy_from_slice(scheme.verifier().as_ref());
        crate::testing::vector_lens(&mut data, scheme);
        data[96..104].copy_from_slice(&42u64.to_le_bytes());
        data.extend_from_slice(&stored_identity(scheme, key).unwrap());
        if scheme == SchemeId::Xmss {
            // Leaf 10 is the next to sign.
            data[HEADER_LEN..HEADER_LEN + 4].copy_from_slice(&10u32.to_le_bytes());
        }
        assert_eq!(data.len(), scheme.account_len());
        RawAccount {
            lamports: 1_000,
            data,
            owner: PROGRAM_ID,
            executable: false,
            rent_epoch: 0,
        }
    }

    /// The account of `scheme`'s `key`, `len` bytes of it created and its
    /// nonce not written: part way through its own creation.
    fn part_way(scheme: SchemeId, key: &[u8], len: usize) -> RawAccount {
        let initial = initial_key(scheme, key).unwrap();
        let mut data = vec![0u8; len];
        data[32..64].copy_from_slice(&seed(scheme, &initial));
        data[64..96].copy_from_slice(scheme.verifier().as_ref());
        crate::testing::vector_lens(&mut data, scheme);
        data[HEADER_LEN..HEADER_LEN + initial.len()].copy_from_slice(&initial);
        RawAccount {
            lamports: 40_000_000,
            data,
            owner: PROGRAM_ID,
            executable: false,
            rent_epoch: 0,
        }
    }

    fn key_and_signer() -> Vec<Candidate> {
        vec![
            Candidate {
                kind: SeedKind::Key,
                address: pk(1),
                account: None,
                key: Vec::new(),
            },
            Candidate {
                kind: SeedKind::Signer,
                address: pk(2),
                account: None,
                key: Vec::new(),
            },
        ]
    }

    fn every_scheme() -> Vec<Candidate> {
        let mut out = key_and_signer();
        for scheme in SchemeId::ALL {
            let (_, account) = place(scheme);
            out.push(Candidate {
                kind: SeedKind::Vector { scheme },
                address: pk(account.to_bytes()[0] - 10),
                account: Some(account),
                key: key_of(scheme).to_vec(),
            });
        }
        out
    }

    /// Where `scheme`'s candidate is in [`every_scheme`], and its account.
    fn place(scheme: SchemeId) -> (usize, Pubkey) {
        let n = SchemeId::ALL.iter().position(|it| *it == scheme).unwrap();
        (2 + n, pk(20 + n as u8))
    }

    fn read(rpc: &FakeRpc) -> Vec<KindStatus> {
        pollster::block_on(read_status(rpc, &PROGRAM_ID, &every_scheme())).unwrap()
    }

    #[test]
    fn nothing_on_chain() {
        let rpc = FakeRpc::default();
        let candidates = every_scheme();
        let status = read(&rpc);
        assert_eq!(status.len(), candidates.len());
        for (status, candidate) in status.iter().zip(&candidates) {
            assert_eq!(status.kind, candidate.kind);
            assert_eq!(status.address, candidate.address);
            assert_eq!(status.lamports, 0);
            let expected = candidate.account.map(|_| VectorState::Absent);
            assert_eq!(status.vector, expected);
        }
        assert_eq!(rpc.asked(), 1);
    }

    #[test]
    fn a_funded_key_and_signer() {
        let rpc = FakeRpc::default()
            .with_account(pk(1), system(1_500_000_000))
            .with_account(pk(2), system(7));
        let status = pollster::block_on(read_status(&rpc, &PROGRAM_ID, &key_and_signer())).unwrap();
        assert_eq!(
            status,
            vec![
                KindStatus {
                    kind: SeedKind::Key,
                    address: pk(1),
                    lamports: 1_500_000_000,
                    vector: None,
                },
                KindStatus {
                    kind: SeedKind::Signer,
                    address: pk(2),
                    lamports: 7,
                    vector: None,
                },
            ]
        );
        assert_eq!(rpc.asked(), 1);
    }

    #[test]
    fn an_initialized_account_of_each_scheme_with_sol() {
        let mut rpc = FakeRpc::default();
        for scheme in SchemeId::ALL {
            let (at, account) = place(scheme);
            rpc = rpc
                .with_account(pk(account.to_bytes()[0] - 10), system(100 + at as u64))
                .with_account(account, complete(scheme, key_of(scheme), key_of(scheme)));
        }
        let status = read(&rpc);
        assert_eq!((rpc.asked(), rpc.whole_reads()), (1, 0));
        assert_eq!(status[0].lamports, 0);
        assert_eq!(status[1].lamports, 0);
        for scheme in SchemeId::ALL {
            let (at, _) = place(scheme);
            assert_eq!(status[at].kind, SeedKind::Vector { scheme });
            assert_eq!(status[at].lamports, 100 + at as u64, "{scheme:?}");
            let leaves_left = match scheme {
                SchemeId::Xmss => Some(XMSS_LEAVES - 10),
                SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => {
                    None
                }
            };
            assert_eq!(
                status[at].vector,
                Some(VectorState::Ready {
                    nonce: [5; 32],
                    leaves_left,
                }),
                "{scheme:?}"
            );
        }
    }

    #[test]
    fn an_account_of_another_owner_is_not_absent() {
        let scheme = SchemeId::Ed25519;
        let (at, account) = place(scheme);
        let mut foreign = complete(scheme, key_of(scheme), key_of(scheme));
        foreign.owner = pk(99);
        let rpc = FakeRpc::default().with_account(account, foreign);
        let status = read(&rpc);
        assert!(matches!(
            status[at].vector,
            Some(VectorState::Unusable(VectorError::ForeignOwner { owner, .. })) if owner == pk(99)
        ));
        assert_eq!(status[at + 1].vector, Some(VectorState::Absent));
    }

    /// Two of the six transactions that create a MAYO-2 account landed:
    /// another device's, say. The kind says how many are left and what it
    /// holds, so Initialize goes on with it, and only its head was read.
    #[test]
    fn a_mayo2_account_part_way_through_its_creation_says_how_many_are_left() {
        let scheme = SchemeId::Mayo2;
        let key = key_of(scheme);
        let after_two = HEADER_LEN + key.len() + 7 * 1024 + 3 * 10 * 1024;
        let (at, account) = place(scheme);
        let rpc = FakeRpc::default().with_account(account, part_way(scheme, key, after_two));
        let status = read(&rpc);
        assert_eq!(status[at].kind, SeedKind::Vector { scheme });
        assert_eq!(
            status[at].vector,
            Some(VectorState::PartWay {
                left: 4,
                holds: 40_000_000,
            })
        );
        assert_eq!((rpc.asked(), rpc.whole_reads()), (1, 0));

        // Whole but for its nonce: the last transaction is left.
        let rpc =
            FakeRpc::default().with_account(account, part_way(scheme, key, scheme.account_len()));
        assert!(matches!(
            read(&rpc)[at].vector,
            Some(VectorState::PartWay { left: 1, .. })
        ));
    }

    /// An account one `Initialize` makes, whose nonce is not written yet,
    /// reads as part way too, with its one transaction left.
    #[test]
    fn an_account_of_one_transaction_not_finished_is_part_way() {
        let scheme = SchemeId::Falcon512;
        let (at, account) = place(scheme);
        let raw = part_way(scheme, key_of(scheme), scheme.account_len());
        let rpc = FakeRpc::default().with_account(account, raw);
        assert!(matches!(
            read(&rpc)[at].vector,
            Some(VectorState::PartWay { left: 1, .. })
        ));
    }

    /// What the + says of an account matches what the Wallets list, Initialize
    /// and signing make of it ([`WalletAccount::read_head`]): an account
    /// `Migrate` moved, or is moving, to another key of its scheme or to
    /// another scheme, is not this kind's, and nothing is initialized over
    /// it. XMSS keeps its documented exception: a finished move to another
    /// XMSS key reads as the wallet's own, as a rotation does.
    #[test]
    fn an_account_moved_by_migrate_reads_as_the_wallets_list_reads_it() {
        let wallets_list = |scheme: SchemeId, raw: &RawAccount| {
            WalletAccount::read(&PROGRAM_ID, Some(raw), scheme, key_of(scheme))
        };
        for scheme in SchemeId::ALL {
            let (at, account) = place(scheme);
            // Finished, at another key of its scheme.
            let moved_key = complete(scheme, key_of(scheme), other_key_of(scheme));
            let rpc = FakeRpc::default().with_account(account, moved_key.clone());
            let status = read(&rpc)[at].vector.clone();
            match scheme {
                SchemeId::Xmss => {
                    assert!(
                        matches!(status, Some(VectorState::Ready { .. })),
                        "{status:?}"
                    );
                    assert!(matches!(
                        wallets_list(scheme, &moved_key),
                        WalletAccount::Ready(_)
                    ));
                }
                _ => {
                    assert_eq!(
                        status,
                        Some(VectorState::Unusable(moved(scheme, Some(scheme)))),
                        "{scheme:?}"
                    );
                    assert_eq!(
                        wallets_list(scheme, &moved_key),
                        WalletAccount::Moved { now: Some(scheme) }
                    );
                }
            }
            // Part way, at another key of its scheme: told apart for every
            // scheme, XMSS too.
            let mut moving = part_way(scheme, other_key_of(scheme), scheme.account_len());
            moving.data[32..64]
                .copy_from_slice(&seed(scheme, &initial_key(scheme, key_of(scheme)).unwrap()));
            let rpc = FakeRpc::default().with_account(account, moving.clone());
            assert_eq!(
                read(&rpc)[at].vector,
                Some(VectorState::Unusable(moved(scheme, Some(scheme)))),
                "{scheme:?}"
            );
            assert_eq!(
                wallets_list(scheme, &moving),
                WalletAccount::Moved { now: Some(scheme) }
            );
        }
        // To another scheme, finished or not.
        let scheme = SchemeId::Falcon512;
        let (at, account) = place(scheme);
        let first = initial_key(scheme, key_of(scheme)).unwrap();
        let now = SchemeId::Mayo2;
        let mut finished = complete(now, key_of(now), key_of(now));
        finished.data[32..64].copy_from_slice(&seed(scheme, &first));
        let mut moving = part_way(now, key_of(now), 4_000);
        moving.data[32..64].copy_from_slice(&seed(scheme, &first));
        for raw in [finished, moving] {
            let rpc = FakeRpc::default().with_account(account, raw.clone());
            assert_eq!(
                read(&rpc)[at].vector,
                Some(VectorState::Unusable(moved(scheme, Some(now))))
            );
            assert_eq!(
                wallets_list(scheme, &raw),
                WalletAccount::Moved { now: Some(now) }
            );
        }
    }

    /// SOL sent to an account's address before it was created stays there
    /// and goes toward its rent: the kind can still be initialized.
    #[test]
    fn sol_at_an_account_not_created_is_absent() {
        let (at, account) = place(SchemeId::Mayo2);
        let rpc = FakeRpc::default().with_account(account, system(5_000));
        assert_eq!(read(&rpc)[at].vector, Some(VectorState::Absent));
    }

    #[test]
    fn no_candidates_asks_nothing() {
        let rpc = FakeRpc::default();
        assert!(pollster::block_on(read_status(&rpc, &PROGRAM_ID, &[]))
            .unwrap()
            .is_empty());
        assert_eq!(rpc.asked(), 0);
    }
}
