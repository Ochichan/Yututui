use crate::app::{Msg, PlayerMsg, SearchMsg, StreamingMsg};
use crate::util::event_policy::{EventKey as Key, EventLane as Lane, EventPolicy};

pub(super) fn app_msg_policy(msg: &Msg) -> EventPolicy {
    match msg {
        Msg::Quit | Msg::Media(_) => EventPolicy::MustDeliver {
            lane: Lane::Control,
        },
        Msg::Remote(_, _) => EventPolicy::MustReplyOrBusy {
            lane: Lane::RemoteCommand,
        },
        Msg::Data(_) | Msg::Server(_) => EventPolicy::MustDeliver {
            lane: Lane::WorkResult,
        },
        Msg::Player(player) => player_msg_policy(player),
        Msg::ArtworkResized(_) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::ArtResize,
        },
        Msg::Download(
            crate::app::DownloadMsg::Progress { .. }
            | crate::app::DownloadMsg::ImportProgress { .. },
        ) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::DownloadProgress,
        },
        Msg::MediaArtworkReady(_) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::MediaArtVideo,
        },
        Msg::Local(crate::app::LocalMsg::ScanProgress(_)) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::LocalScanProgress,
        },
        Msg::Tools(crate::tools::ToolsEvent::Progress { .. }) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::ToolProgress,
        },
        Msg::UpdateChecked(_) => EventPolicy::CoalesceLatest {
            lane: Lane::WorkResult,
            key: Key::UpdateCheck,
        },
        Msg::Transfer(crate::transfer::actor::TransferEvent::Progress(_)) => {
            EventPolicy::CoalesceLatest {
                lane: Lane::Telemetry,
                key: Key::TransferJob,
            }
        }
        Msg::Search(SearchMsg::Results { .. } | SearchMsg::Error { .. }) => {
            EventPolicy::DropIfStale {
                stale_key: Key::SearchRequest,
            }
        }
        Msg::ArtworkResult { .. } => EventPolicy::DropIfStale {
            stale_key: Key::ArtworkVideo,
        },
        Msg::LyricsResult { .. } => EventPolicy::DropIfStale {
            stale_key: Key::LyricsVideo,
        },
        Msg::Streaming(StreamingMsg::Resolved {
            self_heal: true, ..
        })
        | Msg::Streaming(StreamingMsg::CookiesRejected)
        | Msg::ResolveFailed { .. } => EventPolicy::MustDeliver {
            lane: Lane::WorkResult,
        },
        Msg::Streaming(_) => EventPolicy::DropIfStale {
            stale_key: Key::StreamingSeed,
        },
        Msg::TrackResolved { .. } => EventPolicy::DropIfStale {
            stale_key: Key::ResolverVideo,
        },
        Msg::Noop
        | Msg::StatusTick
        | Msg::AutomaticSyncTick
        | Msg::LyricsTick
        | Msg::AnimTick
        | Msg::RecordingTick
        | Msg::SleepTick => EventPolicy::BestEffort {
            reason: "loop-owned ticks and inert messages are redraw/status hints",
        },
        Msg::MouseMove { .. } => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::MouseMove,
        },
        Msg::Key(_)
        | Msg::MouseClick { .. }
        | Msg::MouseDoubleClick { .. }
        | Msg::MouseRightClick { .. }
        | Msg::MouseRightDoubleClick { .. }
        | Msg::MouseDrag { .. }
        | Msg::MouseLeftUp
        | Msg::MouseScroll { .. }
        | Msg::Resize
        | Msg::TerminalResize { .. }
        | Msg::Focus(_)
        | Msg::Autoplay
        | Msg::ApiModeResolved { .. }
        | Msg::Recorder(_)
        | Msg::Search(
            SearchMsg::PlaylistTracks { .. }
            | SearchMsg::PlaylistTracksError { .. }
            | SearchMsg::ArtistPage { .. }
            | SearchMsg::ArtistPageError { .. },
        )
        | Msg::DownloadsDeleted { .. }
        | Msg::Local(_)
        | Msg::Download(
            crate::app::DownloadMsg::Done { .. }
            | crate::app::DownloadMsg::ImportDone { .. }
            | crate::app::DownloadMsg::Error { .. }
            | crate::app::DownloadMsg::ImportError { .. }
            | crate::app::DownloadMsg::Rejected { .. }
            | crate::app::DownloadMsg::DirError { .. },
        )
        | Msg::PersistFailed { .. }
        | Msg::PersonalStatePersisted { .. }
        | Msg::Ai(_)
        | Msg::Scrobble(_)
        | Msg::Tools(
            crate::tools::ToolsEvent::Installed { .. } | crate::tools::ToolsEvent::Failed { .. },
        )
        | Msg::YtdlpHealResult { .. }
        | Msg::Atlas(_)
        | Msg::Transfer(
            crate::transfer::actor::TransferEvent::AuthUrl(_)
            | crate::transfer::actor::TransferEvent::AuthDone { .. }
            | crate::transfer::actor::TransferEvent::AuthError(_)
            | crate::transfer::actor::TransferEvent::Disconnected
            | crate::transfer::actor::TransferEvent::SpotifyPlaylists(_)
            | crate::transfer::actor::TransferEvent::LocalPlaylistRequest(_)
            | crate::transfer::actor::TransferEvent::JobDone(_)
            | crate::transfer::actor::TransferEvent::JobRejected { .. }
            | crate::transfer::actor::TransferEvent::JobFailed { .. },
        ) => EventPolicy::MustDeliver {
            lane: Lane::WorkResult,
        },
    }
}

pub(super) fn player_msg_policy(msg: &PlayerMsg) -> EventPolicy {
    match msg {
        PlayerMsg::TimePos(_) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::PlayerTimePos,
        },
        PlayerMsg::SponsorBlock(_) => EventPolicy::MustDeliver {
            lane: Lane::WorkResult,
        },
        PlayerMsg::Duration(_) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::PlayerDuration,
        },
        PlayerMsg::Paused(_) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::PlayerPaused,
        },
        PlayerMsg::Seekable(_) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::PlayerSeekable,
        },
        PlayerMsg::Buffering(_) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::PlayerBuffering,
        },
        PlayerMsg::Volume(_) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::PlayerVolume,
        },
        PlayerMsg::Metadata(_) => EventPolicy::CoalesceLatest {
            lane: Lane::WorkResult,
            key: Key::PlayerMetadata,
        },
        PlayerMsg::CacheTime(_) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::PlayerCacheTime,
        },
        PlayerMsg::AudioCodec(_) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::PlayerAudioCodec,
        },
        PlayerMsg::FileFormat(_) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::PlayerFileFormat,
        },
        PlayerMsg::Chapters(_) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::PlayerChapters,
        },
        PlayerMsg::AudioDeviceList(_) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::PlayerAudioDeviceList,
        },
        PlayerMsg::AudioDeviceRefreshFailed(_) => EventPolicy::MustDeliver {
            lane: Lane::Control,
        },
        PlayerMsg::AudioDeviceChanged(_) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::PlayerAudioDevice,
        },
        PlayerMsg::CurrentAudioOutput(_) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::PlayerCurrentAudioOutput,
        },
        PlayerMsg::AudioDeviceSelectionResult { .. } => EventPolicy::MustDeliver {
            lane: Lane::Control,
        },
        PlayerMsg::SeekLanded { .. }
        | PlayerMsg::FileLoaded
        | PlayerMsg::Eof
        | PlayerMsg::Error(_)
        | PlayerMsg::TransportClosed(_)
        | PlayerMsg::CacheEmergency { .. }
        | PlayerMsg::CacheReplacementEmergency { .. }
        | PlayerMsg::OverlapUnavailable(_)
        | PlayerMsg::IntentAdmitted(_) => EventPolicy::MustDeliver {
            lane: Lane::Control,
        },
        PlayerMsg::VideoOverlay { event, .. } => video_event_policy(event),
    }
}

pub(super) fn video_event_policy(event: &crate::player::video::VideoEvent) -> EventPolicy {
    match event {
        crate::player::video::VideoEvent::Paused(_) => EventPolicy::CoalesceLatest {
            lane: Lane::Telemetry,
            key: Key::VideoOverlayPaused,
        },
        crate::player::video::VideoEvent::Failed(_)
        | crate::player::video::VideoEvent::Eof
        | crate::player::video::VideoEvent::Quit
        | crate::player::video::VideoEvent::Closed
        | crate::player::video::VideoEvent::Next
        | crate::player::video::VideoEvent::Prev
        | crate::player::video::VideoEvent::TogglePause
        | crate::player::video::VideoEvent::Close
        | crate::player::video::VideoEvent::ToggleFullscreen
        | crate::player::video::VideoEvent::ToggleMute => EventPolicy::MustDeliver {
            lane: Lane::Control,
        },
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn player_msg_file_loaded_is_must_deliver_on_control_lane() {
        assert_eq!(
            player_msg_policy(&PlayerMsg::FileLoaded),
            EventPolicy::MustDeliver {
                lane: Lane::Control,
            }
        );
    }
}
