use super::App;

impl App {
    pub(crate) fn apply_open_subsonic_bridge_import(
        &mut self,
        import: &crate::open_subsonic::OpenSubsonicBridgeImport,
    ) -> Result<Vec<String>, crate::personal_state::PersonalStateError> {
        let current = self.reconcile_personal_state(&self.playlists)?;
        if import.remote_playlist_is_absent(&current)? {
            // Keep local winner if a deletion raced the bridge; runtime still persists before ack.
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
