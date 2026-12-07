use super::*;

fn device(name: &str) -> crate::player::AudioDevice {
    crate::player::AudioDevice {
        name: name.to_owned(),
        description: format!("Output {name}"),
    }
}

fn selection_command(cmds: &[Cmd]) -> (u64, Option<String>) {
    cmds.iter()
        .flat_map(Cmd::player_commands)
        .find_map(|command| match command {
            PlayerCmd::SelectAudioDevice {
                correlation_id,
                device,
            } => Some((*correlation_id, device.clone())),
            _ => None,
        })
        .expect("audio-device selection command")
}

fn request_and_admit(
    app: &mut App,
    target: Option<&str>,
    source: AudioOutputSelectionSource,
) -> u64 {
    let mut commands = app.request_audio_output_selection(target.map(str::to_owned), source);
    let (correlation_id, command_target) = selection_command(&commands);
    assert_eq!(command_target.as_deref(), target);
    assert!(save_config(&commands).is_none());
    admit_player_transition(app, &mut commands);
    assert!(save_config(&commands).is_none());
    assert_eq!(
        app.audio_devices
            .pending
            .as_ref()
            .map(|pending| pending.correlation_id),
        Some(correlation_id)
    );
    correlation_id
}

#[test]
fn missing_legacy_or_manual_device_does_not_trigger_automatic_fallback() {
    let mut legacy = App::new(100);
    legacy.config.audio.mpv.device = Some("wasapi/legacy".to_owned());
    assert!(!legacy.config.audio.mpv.device_is_detected());
    let legacy_effects = legacy.update(PlayerMsg::AudioDeviceList(vec![device("wasapi/other")]));
    assert!(legacy_effects.is_empty());
    assert!(legacy.audio_devices.pending.is_none());
    assert_eq!(
        legacy.config.audio.mpv.device.as_deref(),
        Some("wasapi/legacy")
    );

    let mut manual = App::new(100);
    manual
        .config
        .audio
        .mpv
        .set_manual_device(Some("alsa/manual".to_owned()));
    assert!(!manual.config.audio.mpv.device_is_detected());
    let manual_effects = manual.update(PlayerMsg::AudioDeviceList(vec![device("alsa/other")]));
    assert!(manual_effects.is_empty());
    assert!(manual.audio_devices.pending.is_none());
    assert_eq!(
        manual.config.audio.mpv.device.as_deref(),
        Some("alsa/manual")
    );
}

#[test]
fn stale_selection_result_cannot_complete_or_overwrite_the_current_request() {
    let mut app = App::new(100);
    app.open_settings();

    let stale_id = request_and_admit(
        &mut app,
        Some("pipewire/stale"),
        AudioOutputSelectionSource::Detected,
    );
    let failed = app.update(PlayerMsg::AudioDeviceSelectionResult {
        correlation_id: stale_id,
        device: Some("pipewire/stale".to_owned()),
        result: Err("first request failed".to_owned()),
    });
    assert!(save_config(&failed).is_none());

    let current_id = request_and_admit(
        &mut app,
        Some("pipewire/current"),
        AudioOutputSelectionSource::Detected,
    );
    assert_ne!(stale_id, current_id);
    let before = app.config.audio.mpv.clone();
    let stale_effects = app.update(PlayerMsg::AudioDeviceSelectionResult {
        correlation_id: stale_id,
        device: Some("pipewire/stale".to_owned()),
        result: Ok(()),
    });

    assert!(stale_effects.is_empty());
    assert_eq!(app.config.audio.mpv, before);
    assert_eq!(
        app.audio_devices
            .pending
            .as_ref()
            .map(|pending| pending.correlation_id),
        Some(current_id)
    );

    let current_effects = app.update(PlayerMsg::AudioDeviceSelectionResult {
        correlation_id: current_id,
        device: Some("pipewire/current".to_owned()),
        result: Ok(()),
    });
    assert!(save_config(&current_effects).is_some());
    assert_eq!(
        app.config.audio.mpv.device.as_deref(),
        Some("pipewire/current")
    );
    assert!(app.config.audio.mpv.device_is_detected());
}
