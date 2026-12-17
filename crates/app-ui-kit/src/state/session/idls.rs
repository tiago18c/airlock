//! The IDL catalog.

use super::*;

impl Session {
    pub fn idl_records(&self) -> Vec<IdlRecord> {
        self.idls.read().records().to_vec()
    }

    /// The network whose IDLs the catalog shows: the cluster in use.
    pub fn idl_network(&self) -> wallet_core::IdlNetwork {
        self.idls.read().network()
    }

    /// The network whose IDLs explain transactions in place of the connected
    /// one's: the developer setting "IDLs from", in an app started with
    /// developer settings on, when it names another network than this one.
    pub fn borrowed_idls(&self) -> Option<wallet_core::IdlNetwork> {
        wallet_core::IdlNetwork::borrowed_on(&(self.network)().cluster, (self.settings)().idls_from)
    }

    /// The catalog as it stands, for reading a transaction: with the IDLs
    /// of [`Self::borrowed_idls`] in place of this network's when there is
    /// one. Everything that explains an instruction reads through this.
    /// Build, Programs and the account inspector read the catalog itself.
    pub fn reading_idls(&self) -> wallet_core::CatalogView {
        let idls = self.idls.read();
        match self.borrowed_idls() {
            Some(from) => idls.view_borrowing(from),
            None => idls.view(),
        }
    }

    /// [`Self::reading_idls`], for an effect that is not to run again when
    /// the catalog or the setting changes.
    pub fn reading_idls_untracked(&self) -> wallet_core::CatalogView {
        let idls = self.idls.peek();
        let from = wallet_core::IdlNetwork::borrowed_on(
            &self.network.peek().cluster,
            self.settings.peek().idls_from,
        );
        match from {
            Some(from) => idls.view_borrowing(from),
            None => idls.view(),
        }
    }

    /// The IDL that ships with the app for a program on the network shown,
    /// core or from the IDL pack: where it came from, and what was changed.
    pub fn embedded_idl(&self, program_id: &Pubkey) -> Option<wallet_core::EmbeddedIdl> {
        self.idls.read().embedded(program_id).cloned()
    }

    /// Why the IDL pack is not in the catalog: still loading, or refused.
    pub fn idl_pack_note(&self) -> Option<String> {
        use crate::platform::idl_pack::IdlPackState;
        match (self.idl_pack)() {
            IdlPackState::Ready => None,
            IdlPackState::Loading => Some("Loading the IDLs that ship with the app…".into()),
            IdlPackState::Failed(why) => Some(format!(
                "The IDLs that ship with the app for programs such as Raydium and Orca could not be read ({why}). Those programs read raw."
            )),
        }
    }

    /// One program's outline, a program read from another one's file included.
    pub fn idl_outline(&self, program_id: &Pubkey) -> Result<wallet_core::IdlOutline, IdlError> {
        self.idls.read().outline(program_id)
    }

    pub fn idl_body(&self, program_id: &Pubkey) -> Option<Vec<u8>> {
        self.idls
            .read()
            .body(program_id)
            .map(|bytes| bytes.to_vec())
    }

    /// Import one IDL file. A rejected file leaves the catalog unchanged.
    pub fn import_idl(
        &self,
        bytes: &[u8],
        program_id: Option<Pubkey>,
    ) -> Result<IdlRecord, IdlError> {
        self.import_idl_with_origin(bytes, program_id, wallet_core::IdlOrigin::File)
    }

    pub fn import_idl_with_origin(
        &self,
        bytes: &[u8],
        program_id: Option<Pubkey>,
        origin: wallet_core::IdlOrigin,
    ) -> Result<IdlRecord, IdlError> {
        let imported = {
            let mut idls = self.idls;
            let imported = idls.write().import_with_origin(bytes, program_id, origin);
            imported
        };
        self.note_idl(imported)
    }

    /// Store a file already found good, without reading it again.
    pub fn import_inspected_idl(
        &self,
        bytes: &[u8],
        inspected: wallet_core::InspectedIdl,
        origin: wallet_core::IdlOrigin,
    ) -> Result<IdlRecord, IdlError> {
        let imported = {
            let mut idls = self.idls;
            let imported = idls.write().import_inspected(bytes, inspected, origin);
            imported
        };
        self.note_idl(imported)
    }

    /// Import every program named by `index.json`. Missing bodies are reported
    /// and skipped.
    pub fn import_idl_bundle(&self, files: &[(&str, &[u8])]) -> Result<IdlBundleReport, IdlError> {
        let report = {
            let mut idls = self.idls;
            let report = idls.write().import_bundle(files);
            report
        };
        self.note_idl(report)
    }

    /// Store a checksum comparison. The imported file bytes stay as they are.
    pub fn record_idl_check(
        &self,
        program_id: &Pubkey,
        remote: &[u8],
    ) -> Result<IdlCheck, IdlError> {
        let checked = {
            let mut idls = self.idls;
            let checked = idls.write().record_check(program_id, remote);
            checked
        };
        self.note_idl(checked)
    }

    pub fn remove_idl(&self, program_id: &Pubkey) -> Result<(), IdlError> {
        let removed = {
            let mut idls = self.idls;
            let removed = idls.write().remove(program_id);
            removed
        };
        self.note_idl(removed)
    }

    pub fn export_idl_files(&self) -> Result<Vec<(String, Vec<u8>)>, IdlError> {
        self.note_idl(self.idls.read().export_files())
    }

    pub(super) fn note_idl<T>(&self, result: Result<T, IdlError>) -> Result<T, IdlError> {
        let mut shown = self.save_error;
        match &result {
            Ok(_) => shown.set(None),
            Err(err) => shown.set(Some(format!("Could not save: {err}"))),
        }
        result
    }
}
