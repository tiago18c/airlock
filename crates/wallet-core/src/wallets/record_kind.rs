//! What a wallet kind answers about itself, and the settings that change
//! after it is added.

use crate::ids::WalletId;
use crate::wallets::hardware::{DeviceSeen, HardwareVendor};
use crate::wallets::record::{
    KeyPhrase, OfflinePath, Protocol, SquadAbsence, VectorSettings, WalletClass, WalletKind,
    WalletRecord,
};
use crate::wallets::seeds::SeedKind;
use crate::wallets::squads::{
    Squad, SquadChanges, SquadConfig, SquadNetwork, SquadState, SquadsMember, SquadsProgram,
    PERMISSION_ALL,
};
use solana_pubkey::Pubkey;

impl WalletRecord {
    /// Which kind of an account this wallet is, when it was made from one.
    /// `None` for a standalone wallet. It follows from the wallet's kind: a
    /// key, here or on another device, is the Key.
    ///
    /// A wallet at a path of its own (`source.path`) is of its account and
    /// is none of its kinds: the Key of a number is the key at
    /// `m/44'/501'/n'/0'`, which every other kind there is made for, so
    /// another key cannot stand in for it.
    pub fn seed_kind(&self) -> Option<SeedKind> {
        if self.source.as_ref()?.path.is_some() {
            return None;
        }
        match &self.kind {
            WalletKind::Keypair { .. }
            | WalletKind::Seed { .. }
            | WalletKind::Offline { .. }
            | WalletKind::Hardware { .. } => Some(SeedKind::Key),
            WalletKind::Programmatic { protocol, .. } => match protocol {
                Protocol::Ed25519Signer { .. } => Some(SeedKind::Signer),
                Protocol::Vector { scheme, .. } => Some(SeedKind::Vector { scheme: *scheme }),
            },
            WalletKind::TypedSigner { scheme, .. } => {
                Some(SeedKind::TypedSigner { scheme: *scheme })
            }
            WalletKind::Squads { .. } => None,
        }
    }
}

impl WalletKind {
    /// The vault holds a key that signs for this wallet's own address.
    pub fn can_sign(&self) -> bool {
        matches!(
            self,
            Self::Keypair { .. }
                | Self::Seed { .. }
                | Self::TypedSigner {
                    elsewhere: false,
                    ..
                }
        ) && !self.wrong_key()
    }

    /// The vault holds an Ed25519 key that signs for this wallet's own
    /// address: what a v1 transaction, a message for a site, a multisig's
    /// member and a programmatic signer's authority need. A typed signer
    /// signs v2 transactions only.
    pub fn signs_ed25519(&self) -> bool {
        matches!(self, Self::Keypair { .. } | Self::Seed { .. }) && !self.wrong_key()
    }

    /// The key kept for this wallet is not the one of its address.
    pub fn wrong_key(&self) -> bool {
        matches!(
            self,
            Self::Seed {
                wrong_key: true,
                ..
            }
        )
    }

    /// The wallet's address is an Ed25519 key, here or elsewhere: it can be
    /// a member of a multisig or the authority of a programmatic signer.
    pub fn is_ed25519_key(&self) -> bool {
        matches!(
            self,
            Self::Keypair { .. } | Self::Seed { .. } | Self::Offline { .. } | Self::Hardware { .. }
        )
    }

    /// Whether this wallet can pay fees for another: it is a key, here, on
    /// a hardware wallet or on another device. An offline payer's signature
    /// is brought in like any other signature made elsewhere.
    pub fn can_pay(&self) -> bool {
        self.can_sign()
            || matches!(
                self,
                Self::Offline { .. } | Self::Hardware { .. } | Self::TypedSigner { .. }
            )
    }

    /// A device connected here signs for this wallet: a hardware wallet.
    pub fn signs_on_device(&self) -> bool {
        matches!(self, Self::Hardware { .. })
    }

    /// The vendor of a hardware wallet.
    pub fn hardware_vendor(&self) -> Option<HardwareVendor> {
        match self {
            Self::Hardware { vendor, .. } => Some(*vendor),
            _ => None,
        }
    }

    /// What names a hardware wallet's device beyond its key: a Keystone's
    /// master fingerprint, a Trezor's device id.
    pub fn hardware_device(&self) -> Option<&str> {
        match self {
            Self::Hardware { device, .. } => device.as_deref(),
            _ => None,
        }
    }

    pub fn set_hardware_device(&mut self, value: Option<String>) {
        if let Self::Hardware { device, .. } = self {
            *device = value;
        }
    }

    /// What was last seen of a hardware wallet's device.
    pub fn device_seen(&self) -> Option<&DeviceSeen> {
        match self {
            Self::Hardware { seen, .. } => Some(seen),
            _ => None,
        }
    }

    /// Record what a hardware wallet's device reported on connecting. Does
    /// nothing for any other wallet.
    pub fn set_device_seen(&mut self, value: DeviceSeen) {
        if let Self::Hardware { seen, .. } = self {
            *seen = value;
        }
    }

    pub fn class(&self) -> WalletClass {
        match self {
            Self::TypedSigner {
                elsewhere: true, ..
            } => WalletClass::Offline,
            Self::Keypair { .. } | Self::Seed { .. } | Self::TypedSigner { .. } => WalletClass::Hot,
            Self::Hardware { .. } => WalletClass::Hardware,
            Self::Programmatic { .. } | Self::Squads { .. } => WalletClass::SmartContract,
            Self::Offline { .. } => WalletClass::Offline,
        }
    }

    /// The wallet chosen to pay fees for this wallet, when one is set: a hot
    /// wallet, or an offline one (see [`Self::can_pay`]).
    pub fn fee_payer(&self) -> Option<WalletId> {
        match self {
            Self::Offline { fee_payer, .. }
            | Self::Hardware { fee_payer, .. }
            | Self::Programmatic { fee_payer, .. }
            | Self::Squads { fee_payer, .. } => *fee_payer,
            _ => None,
        }
    }

    /// Set the fee payer. Does nothing for a wallet that pays its own fees.
    pub fn set_fee_payer(&mut self, wallet: Option<WalletId>) {
        if let Self::Offline { fee_payer, .. }
        | Self::Hardware { fee_payer, .. }
        | Self::Programmatic { fee_payer, .. }
        | Self::Squads { fee_payer, .. } = self
        {
            *fee_payer = wallet;
        }
    }

    /// Choose the wallet that acts as a member of this multisig. It no
    /// longer approves together with itself.
    pub fn set_member_wallet(&mut self, wallet: Option<WalletId>) {
        if let Self::Squads {
            member_wallet,
            approves_with,
            ..
        } = self
        {
            *member_wallet = wallet;
            approves_with.retain(|id| Some(*id) != wallet);
        }
    }

    /// Choose the wallets that approve together with the acting member, in
    /// the order they vote. One named twice counts once, and the acting
    /// member is left out.
    pub fn set_approves_with(&mut self, wallets: Vec<WalletId>) {
        if let Self::Squads {
            member_wallet,
            approves_with,
            ..
        } = self
        {
            approves_with.clear();
            for id in wallets {
                if Some(id) != *member_wallet && !approves_with.contains(&id) {
                    approves_with.push(id);
                }
            }
        }
    }

    /// Choose the durable nonce account a combined approval uses when an
    /// offline wallet votes in it. Nothing about it is checked here: the
    /// chain decides when it is used.
    pub fn set_approval_nonce(&mut self, nonce: Option<Pubkey>) {
        if let Self::Squads { approval_nonce, .. } = self {
            *approval_nonce = nonce;
        }
    }

    /// The nonce account of an Ed25519 programmatic signer.
    pub fn signer_nonce(&self) -> Option<Pubkey> {
        match self {
            Self::Programmatic {
                protocol: Protocol::Ed25519Signer { nonce, .. },
                ..
            } => *nonce,
            _ => None,
        }
    }

    /// Set the signer nonce account. Does nothing for any other wallet.
    pub fn set_signer_nonce(&mut self, account: Option<Pubkey>) {
        if let Self::Programmatic {
            protocol: Protocol::Ed25519Signer { nonce, .. },
            ..
        } = self
        {
            *nonce = account;
        }
    }

    /// The durable nonce account of an offline or hardware wallet.
    pub fn durable_nonce(&self) -> Option<Pubkey> {
        match self {
            Self::Offline { durable_nonce, .. } | Self::Hardware { durable_nonce, .. } => {
                *durable_nonce
            }
            _ => None,
        }
    }

    /// The network its durable nonce was made on, when the record says, as
    /// [`Cluster::network_key`](crate::Cluster::network_key) names it now.
    pub fn nonce_network(&self) -> Option<String> {
        match self {
            Self::Offline { nonce_network, .. } | Self::Hardware { nonce_network, .. } => {
                nonce_network
                    .as_deref()
                    .map(crate::Cluster::stored_network_key)
            }
            _ => None,
        }
    }

    /// The durable nonce account to use on `network`: the one made there,
    /// or one from before networks were recorded. One made on another
    /// network is not.
    pub fn durable_nonce_on(&self, network: &str) -> Option<Pubkey> {
        match self.nonce_network() {
            Some(made_on) if made_on != network => None,
            _ => self.durable_nonce(),
        }
    }

    /// Set the durable nonce account. Does nothing for any other wallet.
    pub fn set_durable_nonce(&mut self, account: Option<Pubkey>) {
        if let Self::Offline { durable_nonce, .. } | Self::Hardware { durable_nonce, .. } = self {
            *durable_nonce = account;
        }
    }

    /// Set the durable nonce account and the network it is on.
    pub fn set_durable_nonce_on(&mut self, account: Option<Pubkey>, network: Option<String>) {
        if let Self::Offline {
            durable_nonce,
            nonce_network,
            ..
        }
        | Self::Hardware {
            durable_nonce,
            nonce_network,
            ..
        } = self
        {
            *nonce_network = network.filter(|_| account.is_some());
            *durable_nonce = account;
        }
    }

    /// Which path an offline or hardware wallet takes when it is chosen.
    pub fn default_path(&self) -> Option<OfflinePath> {
        match self {
            Self::Offline { default_path, .. } | Self::Hardware { default_path, .. } => {
                *default_path
            }
            _ => None,
        }
    }

    /// Choose the default path. Does nothing for any other wallet.
    pub fn set_default_path(&mut self, path: Option<OfflinePath>) {
        if let Self::Offline { default_path, .. } | Self::Hardware { default_path, .. } = self {
            *default_path = path;
        }
    }

    /// Make `path` the default when none is chosen yet: the first path set
    /// up is the one taken.
    pub fn default_path_unless_chosen(&mut self, path: OfflinePath) {
        if self.default_path().is_none() {
            self.set_default_path(Some(path));
        }
    }

    /// The scheme, key and authority of a Vector wallet.
    pub fn vector_settings(&self) -> Option<VectorSettings<'_>> {
        match self {
            Self::Programmatic {
                protocol:
                    Protocol::Vector {
                        scheme,
                        key,
                        origin,
                        ..
                    },
                authority,
                ..
            } => Some(VectorSettings {
                scheme: *scheme,
                key: &key.0,
                authority,
                origin: origin
                    .as_ref()
                    .map(|origin| (origin.scheme, origin.key.0.as_slice())),
            }),
            _ => None,
        }
    }

    /// [`Self::vector_settings`] with the account, owned: what the chain
    /// reads and the builders of a Vector wallet take. `None` for any other
    /// wallet, or one whose key or origin names no account.
    pub fn vector_keys(&self) -> Option<crate::wallets::vector::WalletKeys> {
        let settings = self.vector_settings()?;
        Some(crate::wallets::vector::WalletKeys {
            account: self.vector_account()?,
            scheme: settings.scheme,
            key: settings.key.to_vec(),
            origin: settings.origin.map(|(scheme, key)| (scheme, key.to_vec())),
        })
    }

    /// A Vector wallet's account: the program's account that keeps its key
    /// and nonce, and that an `Advance` lists. The wallet's funds are not
    /// there but at its address, the account's system PDA
    /// ([`WalletRecord::address`](crate::wallets::record::WalletRecord::address)).
    pub fn vector_account(&self) -> Option<Pubkey> {
        match self {
            Self::Programmatic {
                protocol: Protocol::Vector { program, .. },
                ..
            } => {
                let (scheme, key) = self.vector_settings()?.named_by();
                crate::wallets::vector::address(program, scheme, key).ok()
            }
            _ => None,
        }
    }

    /// The recovery phrase a Vector wallet's keys are made from, when they
    /// are. In a summary its words are empty: only the number of the key
    /// and whether it was restored are shown.
    pub fn vector_phrase(&self) -> Option<&KeyPhrase> {
        match self {
            Self::Programmatic {
                protocol:
                    Protocol::Vector {
                        phrase: Some(phrase),
                        ..
                    },
                ..
            } => Some(phrase),
            _ => None,
        }
    }

    /// The authority key of an Ed25519 programmatic signer.
    pub fn signer_authority(&self) -> Option<Pubkey> {
        match self {
            Self::Programmatic {
                protocol: Protocol::Ed25519Signer { authority, .. },
                ..
            } => Some(*authority),
            _ => None,
        }
    }

    /// The members a multisig's record keeps, each with what it may do when
    /// that was read. Empty for any other wallet, or a multisig never read.
    pub fn squad_members(&self) -> Vec<(Pubkey, Option<u8>)> {
        match self {
            Self::Squads {
                members,
                permissions,
                ..
            } => {
                let known = permissions.len() == members.len();
                members
                    .iter()
                    .enumerate()
                    .map(|(at, key)| (*key, known.then(|| permissions[at])))
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// Keep what was read of a multisig's account: its members, what each
    /// may do, its threshold, time lock, config authority and rent
    /// collector. Answers what changed that anyone would notice. Does
    /// nothing for any other wallet.
    ///
    /// This is the one place a reading turns into the record, whether the
    /// multisig was just added, imported, or read again. Who acts for it on
    /// this device is not chosen here: a wallet that is no longer a member
    /// stays chosen, to be shown as such.
    pub fn set_squad_config(&mut self, read: &SquadConfig) -> SquadChanges {
        let Self::Squads {
            members,
            permissions,
            threshold,
            time_lock,
            config_authority,
            rent_collector,
            ..
        } = self
        else {
            return SquadChanges::default();
        };
        let keys: Vec<Pubkey> = read.members.iter().map(|member| member.key).collect();
        let mut changes = SquadChanges::default();
        if members.is_empty() {
            changes.first_read = true;
        } else {
            changes.added = keys
                .iter()
                .filter(|key| !members.contains(key))
                .copied()
                .collect();
            changes.removed = members
                .iter()
                .filter(|key| !keys.contains(key))
                .copied()
                .collect();
            if *threshold != read.threshold {
                changes.threshold = Some((*threshold, read.threshold));
            }
            // A record from before the rest was kept has nothing to compare
            // it with: it is filled in, and not reported as a change.
            if permissions.len() == members.len() {
                changes.permissions = read
                    .members
                    .iter()
                    .filter(|member| {
                        members
                            .iter()
                            .position(|key| *key == member.key)
                            .is_some_and(|at| permissions[at] != member.permissions)
                    })
                    .map(|member| member.key)
                    .collect();
                if *time_lock != read.time_lock {
                    changes.time_lock = Some((*time_lock, read.time_lock));
                }
                if *config_authority != read.config_authority {
                    changes.config_authority = Some((*config_authority, read.config_authority));
                }
                if *rent_collector != read.rent_collector {
                    changes.rent_collector = Some((*rent_collector, read.rent_collector));
                }
            }
        }
        *members = keys;
        *permissions = read
            .members
            .iter()
            .map(|member| member.permissions)
            .collect();
        *threshold = read.threshold;
        *time_lock = read.time_lock;
        *config_authority = read.config_authority;
        *rent_collector = read.rent_collector;
        changes
    }

    /// The multisig as its record keeps it, for deciding what a change to
    /// it would leave: `None` when its members were never read. A member
    /// whose permissions a record from before they were kept does not know
    /// counts as one that may do everything. The transaction numbers are
    /// not kept, so they read 0.
    pub fn squad_state(&self) -> Option<SquadState> {
        let Self::Squads {
            threshold,
            time_lock,
            config_authority,
            rent_collector,
            members,
            ..
        } = self
        else {
            return None;
        };
        if members.is_empty() {
            return None;
        }
        Some(SquadState {
            threshold: *threshold,
            time_lock: *time_lock,
            transaction_index: 0,
            stale_transaction_index: 0,
            members: self
                .squad_members()
                .into_iter()
                .map(|(key, permissions)| SquadsMember {
                    key,
                    permissions: permissions.unwrap_or(PERMISSION_ALL),
                })
                .collect(),
            config_authority: *config_authority,
            rent_collector: *rent_collector,
        })
    }

    /// Why a smart account has no address here. `None` for one that is
    /// here, and for any other wallet.
    pub fn squad_absence(&self) -> Option<SquadAbsence> {
        match self {
            Self::Squads {
                pending: Some(_), ..
            } => Some(SquadAbsence::Pending),
            Self::Squads {
                elsewhere: true, ..
            } => Some(SquadAbsence::Elsewhere),
            _ => None,
        }
    }

    /// The address of a smart account that has none here: a stranger's, for
    /// all this device knows.
    pub fn absent_vault(&self) -> Option<Pubkey> {
        match self {
            Self::Squads { vault, .. } => self.squad_absence().is_some().then_some(*vault),
            _ => None,
        }
    }

    /// The network a smart account is on, when its record says.
    pub fn squad_network(&self) -> Option<&SquadNetwork> {
        match self {
            Self::Squads { network, .. } => network.as_ref(),
            _ => None,
        }
    }

    /// Mark a smart account as not on the network the app is on.
    pub(crate) fn set_squad_elsewhere(&mut self) {
        if let Self::Squads { elsewhere, .. } = self {
            *elsewhere = true;
        }
    }

    /// Record the network a smart account is on. Does nothing for any other
    /// wallet, a v4 multisig included.
    pub fn set_squad_network(&mut self, on: SquadNetwork) {
        if let Self::Squads {
            program: SquadsProgram::SmartAccount,
            network,
            ..
        } = self
        {
            *network = Some(on);
        }
    }

    /// The key that signs the creation of a smart account that was not seen
    /// on chain yet.
    pub fn squad_creator(&self) -> Option<Pubkey> {
        match self {
            Self::Squads { pending, .. } => *pending,
            _ => None,
        }
    }

    /// Wait for the creation of a smart account `creator` signs, or with
    /// `None`, wait no longer. Does nothing for any other wallet.
    pub fn set_squad_creator(&mut self, creator: Option<Pubkey>) {
        if let Self::Squads {
            program: SquadsProgram::SmartAccount,
            pending,
            ..
        } = self
        {
            *pending = creator;
        }
    }

    /// Whether to ask the node of `here` about a multisig: a smart account
    /// known to be on another network is not asked for, since what is at its
    /// address there is someone else's.
    pub fn squad_may_be_on(&self, here: &SquadNetwork) -> bool {
        self.squad().is_some()
            && self
                .squad_network()
                .is_none_or(|network| network.is(here) || network.may_be(here))
    }

    /// Whether `read`, found at the multisig's address on `here`, is this
    /// multisig, so that its record may follow it. On the network the record
    /// names it is, whoever the members are now. Where the record names none,
    /// or another RPC of the same public network, it is when nothing about it
    /// changed. When the person `asked` for the reading, and is told what
    /// changed, one member of before is enough, or none when the record's
    /// were never read.
    pub fn is_squad_read(&self, here: &SquadNetwork, read: &SquadConfig, asked: bool) -> bool {
        let Self::Squads {
            program, members, ..
        } = self
        else {
            return false;
        };
        if *program == SquadsProgram::V4 || self.squad_network().is_some_and(|on| on.is(here)) {
            return true;
        }
        if !self.squad_may_be_on(here) {
            return false;
        }
        let shares = members.is_empty()
            || read
                .members
                .iter()
                .any(|member| members.contains(&member.key));
        let mut taken = self.clone();
        taken.set_squad_config(read);
        taken == *self || (asked && shares)
    }

    pub fn squad(&self) -> Option<Squad> {
        match self {
            Self::Squads {
                program, multisig, ..
            } => Some(Squad {
                program: *program,
                address: *multisig,
            }),
            _ => None,
        }
    }
}
