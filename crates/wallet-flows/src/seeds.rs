//! What the chain has where each kind of a sub-account would be, so the
//! Wallets screen can say it beside a kind not added yet, and find the
//! wallets a phrase typed in already has.

use crate::vector::steps_left;
use solana_pubkey::Pubkey;
use wallet_core::seed_status::Candidate;
use wallet_core::vector::{
    leaves_left, moved, unfinished_at, SchemeId, VectorAccount, VectorError, HEAD_LEN,
};
use wallet_core::{RawAccount, RpcError, SeedKind, SolanaRpc, SYSTEM_PROGRAM_ID};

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
    /// not every `Initialize` landed: `left` of the `of` transactions that
    /// create one are still to come, and Initialize goes on with them. It
    /// holds `holds` lamports toward its rent already.
    PartWay { left: usize, of: usize, holds: u64 },
    /// A complete account of the program.
    Ready {
        /// What its next signature is made over.
        nonce: [u8; 32],
        /// For XMSS, the leaves of its current key still to sign with.
        /// `None` for every other scheme.
        leaves_left: Option<u32>,
    },
    /// An account that is not a complete one of the program for this kind:
    /// another owner, one moved to another key, finished or not, a
    /// verifier this build does not know. Nothing can be initialized over
    /// it.
    Unusable(VectorError),
}

impl VectorState {
    /// What `raw`, the head of the account of the kind of `scheme` and how
    /// long it is, says. The account's address is the program's of this
    /// kind's key, so an account the program owns there was made for it:
    /// only its verifier and the key written since tell whether it was
    /// moved, as [`WalletAccount::read_head`](wallet_core::vector::WalletAccount::read_head)
    /// reads it for the Wallets list.
    fn of(program: &Pubkey, scheme: SchemeId, raw: Option<(&RawAccount, usize)>) -> Self {
        let Some((raw, len)) = raw else {
            return Self::Absent;
        };
        if raw.owner == SYSTEM_PROGRAM_ID && raw.data.is_empty() {
            return Self::Absent;
        }
        match unfinished_at(program, raw) {
            Some((Some(now), true)) if now == scheme => {
                let (left, of) = steps_left(scheme, Some(len));
                return Self::PartWay {
                    left,
                    of,
                    holds: raw.lamports,
                };
            }
            // Being moved to another key by `Migrate`, or zeros someone
            // assigned to the program: nothing to go on with.
            Some(_) => return Self::Unusable(VectorError::Unfinished),
            None => {}
        }
        match VectorAccount::parse_head(program, raw, len) {
            Ok(account) if account.scheme != scheme => {
                Self::Unusable(moved(scheme, Some(account.scheme)))
            }
            Ok(account) => Self::Ready {
                nonce: account.nonce,
                leaves_left: account.next_leaf().map(leaves_left),
            },
            Err(err) => Self::Unusable(err),
        }
    }
}

/// What the chain has at each of `candidates`, under the Vector program at
/// `program`: one [`KindStatus`] per candidate, in their order.
///
/// Every address and every Vector account is read in one request, each
/// account's first [`HEAD_LEN`] bytes only: a MAYO-2 account is 122 KB, and
/// its head says all this needs. SOL and existence only: no token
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
                let SeedKind::Vector { scheme } = candidate.kind else {
                    unreachable!("only a Vector kind has an account")
                };
                let raw = next();
                VectorState::of(program, scheme, raw.as_ref().map(|(raw, len)| (raw, *len)))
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
    use wallet_core::vector::{seed, SchemeId, HEADER_LEN, PROGRAM_ID, XMSS_LEAVES};
    use wallet_core::RawAccount;

    fn system(lamports: u64) -> RawAccount {
        RawAccount {
            lamports,
            data: Vec::new(),
            owner: Pubkey::default(),
            executable: false,
            rent_epoch: 0,
        }
    }

    /// A complete account of `scheme`, as the program writes one, with
    /// `fill` as its identity's bytes and nonce `[5; 32]`.
    fn vector_account(scheme: SchemeId, fill: u8) -> RawAccount {
        let identity = vec![fill; scheme.identity_len()];
        let mut data = vec![0u8; scheme.account_len()];
        data[..32].copy_from_slice(&[5; 32]);
        data[32..64].copy_from_slice(&seed(scheme, &identity));
        data[64..96].copy_from_slice(scheme.verifier().as_ref());
        data[96..104].copy_from_slice(&42u64.to_le_bytes());
        data[HEADER_LEN..].copy_from_slice(&identity);
        if scheme == SchemeId::Xmss {
            // Leaf 10 is the next to sign.
            let len = data.len();
            data[len - 4..].copy_from_slice(&10u32.to_le_bytes());
        }
        RawAccount {
            lamports: 1_000,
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
            },
            Candidate {
                kind: SeedKind::Signer,
                address: pk(2),
                account: None,
            },
        ]
    }

    fn every_scheme() -> Vec<Candidate> {
        let mut out = key_and_signer();
        for (n, scheme) in SchemeId::ALL.into_iter().enumerate() {
            let n = n as u8;
            out.push(Candidate {
                kind: SeedKind::Vector { scheme },
                address: pk(10 + n),
                account: Some(pk(20 + n)),
            });
        }
        out
    }

    #[test]
    fn nothing_on_chain() {
        let rpc = FakeRpc::default();
        let candidates = every_scheme();
        let status = pollster::block_on(read_status(&rpc, &PROGRAM_ID, &candidates)).unwrap();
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
        let candidates = every_scheme();
        let mut rpc = FakeRpc::default();
        for (n, scheme) in SchemeId::ALL.into_iter().enumerate() {
            let n = n as u8;
            rpc = rpc
                .with_account(pk(10 + n), system(100 + u64::from(n)))
                .with_account(pk(20 + n), vector_account(scheme, 3));
        }
        let status = pollster::block_on(read_status(&rpc, &PROGRAM_ID, &candidates)).unwrap();
        assert_eq!(rpc.asked(), 1);
        assert_eq!(status[0].lamports, 0);
        assert_eq!(status[1].lamports, 0);
        for (n, (status, scheme)) in status[2..].iter().zip(SchemeId::ALL).enumerate() {
            assert_eq!(status.kind, SeedKind::Vector { scheme });
            assert_eq!(status.lamports, 100 + n as u64, "{scheme:?}");
            let leaves_left = match scheme {
                SchemeId::Xmss => Some(XMSS_LEAVES - 10),
                SchemeId::Ed25519 | SchemeId::Falcon512 | SchemeId::MlDsa44 | SchemeId::Mayo2 => {
                    None
                }
            };
            assert_eq!(
                status.vector,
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
        let mut foreign = vector_account(SchemeId::Ed25519, 3);
        foreign.owner = pk(99);
        let rpc = FakeRpc::default().with_account(pk(20), foreign);
        let status = pollster::block_on(read_status(&rpc, &PROGRAM_ID, &every_scheme())).unwrap();
        assert!(matches!(
            status[2].vector,
            Some(VectorState::Unusable(VectorError::ForeignOwner { owner, .. })) if owner == pk(99)
        ));
        assert_eq!(status[3].vector, Some(VectorState::Absent));
    }

    /// Where `scheme`'s candidate is in [`every_scheme`], and its account.
    fn place(scheme: SchemeId) -> (usize, Pubkey) {
        let n = SchemeId::ALL.iter().position(|it| *it == scheme).unwrap();
        (2 + n, pk(20 + n as u8))
    }

    /// The account of `scheme`'s key `key`, `len` bytes of it created and
    /// its nonce not written: part way through its own creation.
    fn part_way(scheme: SchemeId, key: &[u8], len: usize) -> RawAccount {
        let mut data = vec![0u8; len];
        data[32..64].copy_from_slice(&seed(scheme, key));
        data[64..96].copy_from_slice(scheme.verifier().as_ref());
        data[106..108].copy_from_slice(&(key.len() as u16).to_le_bytes());
        data[HEADER_LEN..HEADER_LEN + key.len()].copy_from_slice(key);
        RawAccount {
            lamports: 40_000_000,
            data,
            owner: PROGRAM_ID,
            executable: false,
            rent_epoch: 0,
        }
    }

    /// Two of the six transactions that create a MAYO-2 account landed:
    /// another device's, say. The kind says how far it is and what it
    /// holds, so Initialize goes on with it, and only its head was read.
    #[test]
    fn a_mayo2_account_part_way_through_its_creation_says_how_far() {
        let scheme = SchemeId::Mayo2;
        let key = vec![9u8; scheme.initial_key_len()];
        let after_two = HEADER_LEN + key.len() + 7 * 1024 + 3 * 10 * 1024;
        let (at, account) = place(scheme);
        let rpc = FakeRpc::default().with_account(account, part_way(scheme, &key, after_two));
        let status = pollster::block_on(read_status(&rpc, &PROGRAM_ID, &every_scheme())).unwrap();
        assert_eq!(status[at].kind, SeedKind::Vector { scheme });
        assert_eq!(
            status[at].vector,
            Some(VectorState::PartWay {
                left: 4,
                of: 6,
                holds: 40_000_000,
            })
        );
        assert_eq!((rpc.asked(), rpc.whole_reads()), (1, 0));

        // Whole but for its nonce: the last transaction is left.
        let rpc =
            FakeRpc::default().with_account(account, part_way(scheme, &key, scheme.account_len()));
        let status = pollster::block_on(read_status(&rpc, &PROGRAM_ID, &every_scheme())).unwrap();
        assert!(matches!(
            status[at].vector,
            Some(VectorState::PartWay { left: 1, of: 6, .. })
        ));
    }

    /// An account one `Initialize` makes, whose nonce is not written yet,
    /// reads as part way too, with its one transaction left.
    #[test]
    fn an_account_of_one_transaction_not_finished_is_part_way() {
        let scheme = SchemeId::Falcon512;
        let key = vec![3u8; scheme.initial_key_len()];
        let (at, account) = place(scheme);
        let raw = part_way(scheme, &key, scheme.account_len());
        let rpc = FakeRpc::default().with_account(account, raw);
        let status = pollster::block_on(read_status(&rpc, &PROGRAM_ID, &every_scheme())).unwrap();
        assert!(matches!(
            status[at].vector,
            Some(VectorState::PartWay { left: 1, of: 1, .. })
        ));
    }

    /// An account `Migrate` is moving to another key, of its scheme or
    /// another, is not finished either, and still reads as one nothing can
    /// be initialized over, as it did before part way was read.
    #[test]
    fn an_account_being_moved_is_unusable_not_part_way() {
        let scheme = SchemeId::Falcon512;
        let first = vec![3u8; scheme.initial_key_len()];
        let (at, account) = place(scheme);

        // The same verifier, another key written where the first was.
        let mut raw = part_way(scheme, &vec![4u8; first.len()], scheme.account_len());
        raw.data[32..64].copy_from_slice(&seed(scheme, &first));
        let rpc = FakeRpc::default().with_account(account, raw);
        let status = pollster::block_on(read_status(&rpc, &PROGRAM_ID, &every_scheme())).unwrap();
        assert_eq!(
            status[at].vector,
            Some(VectorState::Unusable(VectorError::Unfinished))
        );

        // Another scheme's verifier and key, on its way in.
        let now = SchemeId::Mayo2;
        let mut raw = part_way(now, &vec![4u8; now.initial_key_len()], 4_000);
        raw.data[32..64].copy_from_slice(&seed(scheme, &first));
        let rpc = FakeRpc::default().with_account(account, raw);
        let status = pollster::block_on(read_status(&rpc, &PROGRAM_ID, &every_scheme())).unwrap();
        assert_eq!(
            status[at].vector,
            Some(VectorState::Unusable(VectorError::Unfinished))
        );
    }

    /// A complete account under another scheme's verifier was moved there:
    /// it is not this kind's to sign with.
    #[test]
    fn a_complete_account_moved_to_another_scheme_is_unusable() {
        let (at, account) = place(SchemeId::Falcon512);
        let rpc = FakeRpc::default().with_account(account, vector_account(SchemeId::Mayo2, 3));
        let status = pollster::block_on(read_status(&rpc, &PROGRAM_ID, &every_scheme())).unwrap();
        assert!(
            matches!(
                status[at].vector,
                Some(VectorState::Unusable(VectorError::Migrated {
                    now: "MAYO-2",
                    ..
                }))
            ),
            "{:?}",
            status[at].vector
        );
    }

    /// SOL sent to an account's address before it was created stays there
    /// and goes toward its rent: the kind can still be initialized.
    #[test]
    fn sol_at_an_account_not_created_is_absent() {
        let (at, account) = place(SchemeId::Mayo2);
        let rpc = FakeRpc::default().with_account(account, system(5_000));
        let status = pollster::block_on(read_status(&rpc, &PROGRAM_ID, &every_scheme())).unwrap();
        assert_eq!(status[at].vector, Some(VectorState::Absent));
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
