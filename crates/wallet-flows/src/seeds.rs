//! What the chain has where each kind of a sub-account would be, so the
//! Wallets screen can say it beside a kind not added yet, and find the
//! wallets a phrase typed in already has.

use solana_pubkey::Pubkey;
use wallet_core::seed_status::Candidate;
use wallet_core::vector::{leaves_left, VectorAccount, VectorError};
use wallet_core::{RpcError, SeedKind, SolanaRpc};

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
    /// Nothing: it can be initialized.
    Absent,
    /// A complete account of the program.
    Ready {
        /// What its next signature is made over.
        nonce: [u8; 32],
        /// For XMSS, the leaves of its current key still to sign with.
        /// `None` for every other scheme.
        leaves_left: Option<u32>,
    },
    /// An account that is not a complete one of the program: another owner,
    /// an `Initialize` not finished, a verifier this build does not know.
    /// Nothing can be initialized over it.
    Unusable(VectorError),
}

impl VectorState {
    fn of(program: &Pubkey, raw: Option<&wallet_core::RawAccount>) -> Self {
        let Some(raw) = raw else {
            return Self::Absent;
        };
        match VectorAccount::parse(program, raw) {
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
/// Every address and every Vector account is read in one `get_accounts`.
/// SOL and existence only: no token balances. A Signer's nonce account
/// depends on who paid for it, so it is not read.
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
    let read = rpc.get_accounts(&addresses).await?;
    let mut read = read.into_iter();
    let mut next = || read.next().flatten();
    Ok(candidates
        .iter()
        .map(|candidate| {
            let lamports = next().map_or(0, |raw| raw.lamports);
            let vector = candidate
                .account
                .map(|_| VectorState::of(program, next().as_ref()));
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

    #[test]
    fn an_unfinished_account_is_not_ready() {
        // Its first `Initialize` landed and its nonce is not written yet.
        let mut unfinished = vector_account(SchemeId::MlDsa44, 3);
        unfinished.data[..32].fill(0);
        let rpc = FakeRpc::default()
            .with_account(pk(22), unfinished)
            .with_account(pk(12), system(9));
        let status = pollster::block_on(read_status(&rpc, &PROGRAM_ID, &every_scheme())).unwrap();
        assert_eq!(
            status[4].kind,
            SeedKind::Vector {
                scheme: SchemeId::MlDsa44
            }
        );
        assert_eq!(status[4].lamports, 9);
        assert_eq!(
            status[4].vector,
            Some(VectorState::Unusable(VectorError::Unfinished))
        );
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
