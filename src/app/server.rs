use super::{MusicServerEvent, MusicServerSettingsState, ServerLibraryEvent, ServerLibraryState};

#[derive(Default)]
pub struct ServerUiState {
    pub library: ServerLibraryState,
    pub settings: MusicServerSettingsState,
}

pub enum ServerEvent {
    Settings(MusicServerEvent),
    Library(ServerLibraryEvent),
}
