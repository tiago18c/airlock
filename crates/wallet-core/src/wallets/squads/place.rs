//! Which network a smart account is on, and which transaction created it.
//!
//! A smart account's address comes from a number the program counts up on
//! each network. The same address is another account on another network, and
//! someone else's when they take the number first. So a wallet's record says
//! where its account is, and its address is shown nowhere else. A v4
//! multisig's address comes from a key only its creation had, and needs none
//! of this.

use super::*;
use crate::cluster::{Cluster, KnownCluster};
use crate::tx::{decode_transaction, LookupTables};

/// The network a smart account's record was read on.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub struct SquadNetwork {
    /// [`Cluster::network_key`]. Empty when the account was looked for and
    /// not recognised, and nothing said yet where it is.
    #[serde(default)]
    key: String,
    /// The public network a custom RPC serves. A local copy of one says the
    /// same, so this alone does not tell that the account is there.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    known: Option<KnownCluster>,
}

impl SquadNetwork {
    pub fn of(cluster: &Cluster) -> Self {
        Self {
            key: cluster.network_key(),
            known: cluster.known(),
        }
    }

    /// The network's key, or `None` when it is not known.
    pub fn key(&self) -> Option<&str> {
        Some(self.key.as_str()).filter(|key| !key.is_empty())
    }

    pub(crate) fn is(&self, here: &Self) -> bool {
        self.key() == Some(here.key.as_str())
    }

    /// Whether the account may be on `here` although the record does not say
    /// so: another RPC of the same public network, or a network not known.
    pub(crate) fn may_be(&self, here: &Self) -> bool {
        self.key().is_none() || (self.known.is_some() && self.known == here.known)
    }
}

impl Squad {
    /// Whether the transaction `wire` creates this smart account, signed by
    /// `creator`. Only one landed transaction can: the program refuses a
    /// number that is taken. What the account holds proves nothing, since
    /// anyone can create one with the same members.
    pub fn is_created_by(&self, wire: &[u8], creator: &Pubkey) -> bool {
        if self.program != SquadsProgram::SmartAccount {
            return false;
        }
        let Ok(tx) = decode_transaction(wire, &LookupTables::new()) else {
            return false;
        };
        let setup = SquadsSetup {
            members: Vec::new(),
            threshold: 0,
            time_lock: 0,
            config_authority: None,
            rent_collector: None,
        };
        // The accounts a creation lists; the treasury is the network's.
        let (_, ours) = Self::create_smart_account(0, creator, &Pubkey::default(), &setup);
        tx.native_instructions().iter().any(|instruction| {
            let accounts = &instruction.accounts;
            instruction.program_id == self.program.program_id()
                && instruction.data.get(..8) == ours.data.get(..8)
                && accounts.len() == ours.accounts.len()
                && accounts.last().map(|meta| meta.pubkey) == Some(self.address)
                && accounts
                    .iter()
                    .zip(&ours.accounts)
                    .any(|(meta, like)| like.is_signer && meta.is_signer && meta.pubkey == *creator)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::wallets::{SquadAbsence, VaultData, WalletKind, WalletRecord};
    use crate::{RosterError, RouteError};

    fn pk(byte: u8) -> Pubkey {
        Pubkey::new_from_array([byte; 32])
    }

    fn setup(members: &[u8]) -> SquadsSetup {
        SquadsSetup {
            members: members
                .iter()
                .map(|byte| SquadsMember {
                    key: pk(*byte),
                    permissions: PERMISSION_ALL,
                })
                .collect(),
            threshold: 1,
            time_lock: 0,
            config_authority: None,
            rent_collector: None,
        }
    }

    fn record(on: Option<&Cluster>) -> WalletRecord {
        let mut wallet = WalletRecord::squads("Smart", Squad::smart_account(7), vec![], 0);
        wallet
            .kind
            .set_squad_config(&SquadConfig::from(&setup(&[1, 2])));
        if let Some(on) = on {
            wallet.kind.set_squad_network(SquadNetwork::of(on));
        }
        wallet
    }

    #[test]
    fn a_creation_is_the_creators_own_for_that_number_alone() {
        let wire = |number, payer: Pubkey| {
            let (_, create) = Squad::create_smart_account(number, &payer, &pk(9), &setup(&[1, 2]));
            crate::compile_v1(payer, vec![create], None, Some(Default::default()))
                .unwrap()
                .wire
        };
        let squad = Squad::smart_account(7);
        assert!(squad.is_created_by(&wire(7, pk(1)), &pk(1)));
        // Another's, which makes the same account with the same members.
        assert!(!squad.is_created_by(&wire(7, pk(3)), &pk(1)));
        assert!(!squad.is_created_by(&wire(8, pk(1)), &pk(1)));
        // One that only names the account, paid by the creator.
        let naming = solana_instruction::Instruction::new_with_bytes(
            squad.program.program_id(),
            &[0; 8],
            vec![solana_instruction::AccountMeta::new(squad.address, false)],
        );
        let naming = crate::compile_v1(pk(1), vec![naming], None, Some(Default::default()))
            .unwrap()
            .wire;
        assert!(!squad.is_created_by(&naming, &pk(1)));
        assert!(!squad.is_created_by(&[1, 2, 3], &pk(1)));
    }

    #[test]
    fn a_smart_account_has_an_address_on_its_own_network_alone() {
        let vault = Squad::smart_account(7).vault(0);
        let mut unread = record(None);
        let old = serde_json::to_string(&unread).unwrap();
        assert!(
            !old.contains("network") && !old.contains("pending"),
            "{old}"
        );
        let data = VaultData {
            wallets: vec![
                record(Some(&Cluster::Devnet)),
                unread.clone(),
                WalletRecord::squads("Team", Squad::v4(&pk(40)), vec![pk(1)], 1),
            ],
            ..VaultData::default()
        };
        assert!(matches!(
            data.on(&Cluster::Devnet),
            std::borrow::Cow::Borrowed(_)
        ));
        let away = data.on(&Cluster::MainnetBeta).into_owned();
        let shown: Vec<bool> = away.wallets.iter().map(|w| w.address().is_some()).collect();
        assert_eq!(shown, [false, true, true]);
        let id = away.wallets[0].id;
        assert_eq!(
            crate::signing_route(&away.wallets, id),
            Err(RouteError::NotHere("Smart".into()))
        );
        assert_eq!(away.wallets[0].kind.absent_vault(), Some(vault));
        // Where the app is, is never part of what is saved.
        assert_eq!(
            serde_json::to_value(&away).unwrap(),
            serde_json::to_value(&data).unwrap()
        );
        // Not found where it was looked for: nowhere, until it is.
        unread.kind.set_squad_network(SquadNetwork::default());
        let read: WalletRecord =
            serde_json::from_str(&serde_json::to_string(&unread).unwrap()).unwrap();
        assert_eq!(read, unread);
        let data = VaultData {
            wallets: vec![read],
            ..VaultData::default()
        };
        assert_eq!(data.on(&Cluster::Devnet).wallets[0].address(), None);
    }

    #[test]
    fn what_a_node_has_at_the_address_is_taken_only_as_far_as_it_is_known_to_be_it() {
        let devnet = SquadNetwork::of(&Cluster::Devnet);
        let mainnet = SquadNetwork::of(&Cluster::MainnetBeta);
        let same = SquadConfig::from(&setup(&[1, 2]));
        let shares = SquadConfig::from(&setup(&[1, 3]));
        let stranger = SquadConfig::from(&setup(&[3]));
        let is = |kind: &WalletKind, here: &SquadNetwork, read: &SquadConfig| {
            (
                kind.is_squad_read(here, read, false),
                kind.is_squad_read(here, read, true),
            )
        };
        let own = record(Some(&Cluster::Devnet)).kind;
        assert_eq!(is(&own, &devnet, &stranger), (true, true));
        assert_eq!(is(&own, &mainnet, &same), (false, false));
        let unsaid = record(None).kind;
        assert_eq!(is(&unsaid, &mainnet, &same), (true, true));
        assert_eq!(is(&unsaid, &mainnet, &shares), (false, true));
        assert_eq!(is(&unsaid, &mainnet, &stranger), (false, false));
        // Another RPC that serves devnet may be a local copy of it.
        let served = SquadNetwork::of(&Cluster::Custom {
            name: "Local".into(),
            rpc_url: "http://localhost:8899".into(),
            known: Some(KnownCluster::Devnet),
        });
        assert_eq!(is(&own, &served, &same), (true, true));
        assert_eq!(is(&own, &served, &shares), (false, true));
        // A v4 multisig is itself on every network.
        let team = WalletRecord::squads("Team", Squad::v4(&pk(40)), vec![pk(1)], 1).kind;
        assert_eq!(is(&team, &mainnet, &stranger), (true, true));
    }

    #[test]
    fn a_smart_account_created_here_waits_for_its_creation() {
        let devnet = SquadNetwork::of(&Cluster::Devnet);
        let mut data = VaultData::default();
        let id = data.add_pending_squad(record(Some(&Cluster::Devnet)), pk(1));
        // Created again before the first try landed: the same wallet.
        let again = data.add_pending_squad(record(Some(&Cluster::Devnet)), pk(1));
        assert_eq!((again, data.wallets.len()), (id, 1));
        assert!(!crate::Offered::is_offered(&data.wallets[0]));
        let saved = serde_json::to_string(&data).unwrap();
        let mut data: VaultData = serde_json::from_str(&saved).unwrap();
        let waiting = &data.wallets[0];
        assert_eq!(waiting.kind.squad_creator(), Some(pk(1)));
        assert_eq!(waiting.kind.squad_absence(), Some(SquadAbsence::Pending));
        assert_eq!(waiting.address(), None);
        assert_eq!(
            crate::signing_route(&data.wallets, id),
            Err(RouteError::NotCreated("Smart".into()))
        );
        let config = SquadConfig::from(&setup(&[1, 2]));
        let vault = Squad::smart_account(7).vault(0);
        // Added by its number meanwhile: not a second wallet at one address.
        let mut twice = data.clone();
        twice
            .add_contract_wallet(record(Some(&Cluster::Devnet)))
            .unwrap();
        assert_eq!(
            twice.land_squad(id, devnet.clone(), &config),
            Err(RosterError::DuplicateWallet(vault))
        );
        assert_eq!(
            data.land_squad(id, devnet.clone(), &config),
            Ok(Some(vault))
        );
        assert_eq!(data.wallets[0].address(), Some(vault));
        assert_eq!(data.land_squad(id, devnet, &config), Ok(None));
    }
}
