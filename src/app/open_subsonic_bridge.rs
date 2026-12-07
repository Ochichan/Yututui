//! Owner-lane installation of durable OpenSubsonic observations.

use super::App;

impl App {
    /// Merge an exactly-once server observation into the canonical ledger and refresh all runtime
    /// projections. The runtime persists the resulting snapshot before acknowledging the bridge.
    pub(crate) fn apply_open_subsonic_bridge_import(
        &mut self,
        import: &crate::open_subsonic::OpenSubsonicBridgeImport,
    ) -> Result<Vec<String>, crate::personal_state::PersonalStateError> {
        let current = self.reconcile_personal_state(&self.playlists)?;
        if import.remote_playlist_is_absent(&current)? {
            // The event may already have crossed the must-deliver owner queue before the bridge
            // observed the local deletion and retired its source record. Keep the current local
            // winner; the runtime still persists this snapshot before acknowledging the import.
            self.install_personal_state_runtime(current)?;
            return Ok(Vec::new());
        }
        let origin = import.origin()?;
        let operations = import.external_operations();
        let (candidate, envelope_ids) = match &self.personal_state.device_id {
            Some(device_id) => crate::personal_state::append_external_operations_as(
                &current,
                device_id,
                origin,
                &operations,
            )?,
            None => {
                crate::personal_state::append_external_operations(&current, origin, &operations)?
            }
        };
        self.install_personal_state_runtime(candidate)?;
        Ok(envelope_ids)
    }
}
