//! Where the IDL files themselves are kept, one per program and network.

use super::*;

/// Loads and saves one program's original IDL bytes for one network.
pub trait IdlBodies: Send {
    fn load(&self, network: IdlNetwork, program_id: &Pubkey)
        -> Result<Option<Vec<u8>>, VaultError>;
    fn save(
        &self,
        network: IdlNetwork,
        program_id: &Pubkey,
        bytes: &[u8],
    ) -> Result<(), VaultError>;
    fn remove(&self, network: IdlNetwork, program_id: &Pubkey) -> Result<(), VaultError>;
    /// A file saved before IDLs were kept per network, under its program alone.
    fn load_unscoped(&self, program_id: &Pubkey) -> Result<Option<Vec<u8>>, VaultError>;
    fn remove_unscoped(&self, program_id: &Pubkey) -> Result<(), VaultError>;
}

#[derive(Default)]
pub struct MemoryBodies {
    pub(super) inner: std::sync::Mutex<BTreeMap<String, Vec<u8>>>,
}

impl MemoryBodies {
    pub fn new() -> Self {
        Self::default()
    }

    fn key(network: IdlNetwork, program_id: &Pubkey) -> String {
        format!("{network}/{program_id}")
    }

    fn get(&self, key: &str) -> Option<Vec<u8>> {
        self.inner.lock().expect("idl bodies").get(key).cloned()
    }

    fn drop_key(&self, key: &str) {
        self.inner.lock().expect("idl bodies").remove(key);
    }
}

impl IdlBodies for MemoryBodies {
    fn load(
        &self,
        network: IdlNetwork,
        program_id: &Pubkey,
    ) -> Result<Option<Vec<u8>>, VaultError> {
        Ok(self.get(&Self::key(network, program_id)))
    }

    fn save(
        &self,
        network: IdlNetwork,
        program_id: &Pubkey,
        bytes: &[u8],
    ) -> Result<(), VaultError> {
        self.inner
            .lock()
            .expect("idl bodies")
            .insert(Self::key(network, program_id), bytes.to_vec());
        Ok(())
    }

    fn remove(&self, network: IdlNetwork, program_id: &Pubkey) -> Result<(), VaultError> {
        self.drop_key(&Self::key(network, program_id));
        Ok(())
    }

    fn load_unscoped(&self, program_id: &Pubkey) -> Result<Option<Vec<u8>>, VaultError> {
        Ok(self.get(&program_id.to_string()))
    }

    fn remove_unscoped(&self, program_id: &Pubkey) -> Result<(), VaultError> {
        self.drop_key(&program_id.to_string());
        Ok(())
    }
}
