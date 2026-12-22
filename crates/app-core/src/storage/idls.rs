//! The IDL catalog's files: its index, and one file per program and network.
//! `idls/index.json` and `idls/<network>/<program id>.json` in the data
//! folder; `idls-index.json` and `idl.<network>.<program id>` in a browser.
//! Files from before IDLs were kept per network have no network in the name.

use std::sync::Arc;

use solana_pubkey::Pubkey;
use wallet_core::{IdlBodies, IdlNetwork, IdlStore, VaultError};

use super::{BoxedStore, Storage};

pub type AppIdls = IdlStore<BoxedStore, StoredIdlBodies>;

const INDEX: &str = if cfg!(target_arch = "wasm32") {
    "idls-index.json"
} else {
    "idls/index.json"
};

fn body_file(network: Option<IdlNetwork>, program_id: &Pubkey) -> String {
    let web = cfg!(target_arch = "wasm32");
    match network {
        Some(network) if web => format!("idl.{network}.{program_id}"),
        None if web => format!("idl.{program_id}"),
        Some(network) => format!("idls/{network}/{program_id}.json"),
        None => format!("idls/{program_id}.json"),
    }
}

pub struct StoredIdlBodies(Arc<dyn Storage>);

impl IdlBodies for StoredIdlBodies {
    fn load(
        &self,
        network: IdlNetwork,
        program_id: &Pubkey,
    ) -> Result<Option<Vec<u8>>, VaultError> {
        self.0.open(&body_file(Some(network), program_id)).load()
    }

    fn save(
        &self,
        network: IdlNetwork,
        program_id: &Pubkey,
        bytes: &[u8],
    ) -> Result<(), VaultError> {
        self.0
            .open(&body_file(Some(network), program_id))
            .save(bytes)
    }

    fn remove(&self, network: IdlNetwork, program_id: &Pubkey) -> Result<(), VaultError> {
        self.0.remove(&body_file(Some(network), program_id))
    }

    fn load_unscoped(&self, program_id: &Pubkey) -> Result<Option<Vec<u8>>, VaultError> {
        self.0.open(&body_file(None, program_id)).load()
    }

    fn remove_unscoped(&self, program_id: &Pubkey) -> Result<(), VaultError> {
        self.0.remove(&body_file(None, program_id))
    }
}

/// The IDL catalog, showing the IDLs of `network`.
pub fn open_idls_in(storage: Arc<dyn Storage>, network: IdlNetwork) -> AppIdls {
    IdlStore::open_on(
        BoxedStore(storage.open(INDEX)),
        StoredIdlBodies(storage),
        network,
    )
    .with_builtins()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::storage::FileStorage;
    use wallet_core::IdlOrigin;

    const MEMO: &[u8] = include_bytes!("../../../../resources/idls/memo.json");

    fn imported(idls: &AppIdls) -> usize {
        idls.records()
            .iter()
            .filter(|record| record.origin == IdlOrigin::File)
            .count()
    }

    /// The files are where builds before the catalog went through
    /// [`Storage`] kept them, and one left by a build from before networks
    /// is moved under the network in use.
    #[test]
    fn the_catalogs_files_are_in_the_idls_folder() {
        let dir = tempfile::tempdir().unwrap();
        let open = |network| open_idls_in(Arc::new(FileStorage::new(dir.path())), network);
        let folder = dir.path().join("idls");

        let mut idls = open(IdlNetwork::Mainnet);
        let id = idls.import(MEMO, None).unwrap().program_id;
        let body = folder.join("mainnet").join(format!("{id}.json"));
        assert_eq!(std::fs::read(&body).unwrap(), MEMO);
        let index = std::fs::read_to_string(folder.join("index.json")).unwrap();
        assert_eq!(imported(&open(IdlNetwork::Mainnet)), 1);
        assert_eq!(imported(&open(IdlNetwork::Devnet)), 0);

        // As it was before networks.
        let mut old: serde_json::Value = serde_json::from_str(&index).unwrap();
        old["records"][0].as_object_mut().unwrap().remove("network");
        std::fs::write(folder.join("index.json"), old.to_string()).unwrap();
        let unscoped = folder.join(format!("{id}.json"));
        std::fs::rename(&body, &unscoped).unwrap();
        let mut idls = open(IdlNetwork::Mainnet);
        assert_eq!(imported(&idls), 1);
        assert_eq!(std::fs::read(&body).unwrap(), MEMO);
        assert!(!unscoped.exists());

        idls.remove(&id).unwrap();
        assert!(!body.exists());
        assert_eq!(imported(&open(IdlNetwork::Mainnet)), 0);
    }

    #[test]
    fn each_storage_has_a_catalog_of_its_own() {
        let [first, second] = [(); 2].map(|()| {
            let storage = Arc::new(crate::testing::MemoryStorage::default());
            open_idls_in(storage, IdlNetwork::Mainnet)
        });
        let mut first = first;
        first.import(MEMO, None).unwrap();
        assert_eq!((imported(&first), imported(&second)), (1, 0));
    }
}
