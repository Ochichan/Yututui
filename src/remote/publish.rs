//! Owner-lane v8 publisher: reads core state via `CoreView` and omits `elapsed_ms` from player diffs.

use std::borrow::Cow;
use std::path::Path;
use std::sync::Arc;

use crate::api::Song;
use crate::queue::Queue;

use super::proto::{
    AbLoopModel, EqModel, InstanceMode, PlayerModel, PushEvent, QueueModel, RemoteResponse,
    ServerFrame, Topic, TrackModel,
};
use super::sessions::{RemoteSessionHub, RemoteSessionRef};

pub struct CoreView<'a> {
    pub queue: &'a Queue,
    pub paused: bool,
    pub volume: i64,
    pub speed_tenths: u16,
    pub elapsed_ms: Option<u64>,
    pub duration_ms: Option<u64>,
    pub position_epoch: u64,
    pub seek_landed: bool,
    pub streaming: bool,
    pub radio_mode: bool,
    pub stream_now_playing: Option<Cow<'a, str>>,
    pub chapter: Option<CoreChapter<'a>>,
    pub ab_loop: Option<AbLoopModel>,
    pub owner_mode: InstanceMode,
    pub eq_preset: &'a str,
    pub eq_bands: [f64; 10],
    pub eq_normalize: bool,
    pub config: &'a crate::config::Config,
    /// Requested mode comes from `config`; effective state and reason come from this actor snapshot (daemon-only).
    pub long_form_seek_status: Option<crate::player::long_form_seek::CacheStatus>,
    pub artwork: Option<CoreArtwork<'a>>,
    pub library: &'a crate::library::Library,
    pub signals: &'a crate::signals::Signals,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub struct CoreChapter<'a> {
    pub title: &'a str,
    pub index: usize,
    pub count: usize,
}

impl<'a> CoreChapter<'a> {
    pub fn at(chapters: &'a [crate::player::Chapter], position_secs: Option<f64>) -> Option<Self> {
        let index = yututui_core::chapters::current_index(
            chapters.iter().map(|chapter| chapter.start_secs),
            position_secs?,
        )?;
        Some(Self {
            title: chapters[index].title.trim(),
            index: index + 1,
            count: chapters.len(),
        })
    }

    fn to_wire(self) -> super::proto::ChapterModel {
        super::proto::ChapterModel {
            title: self.title.to_owned(),
            index: u32::try_from(self.index).unwrap_or(u32::MAX),
            count: u32::try_from(self.count).unwrap_or(u32::MAX),
        }
    }
}

pub struct CoreArtwork<'a> {
    pub key: &'a str,
    pub path: Option<&'a Path>,
    pub mime: Option<&'a str>,
}

impl CoreArtwork<'_> {
    fn to_wire(&self) -> super::proto::ArtworkRef {
        super::proto::ArtworkRef {
            key: self.key.to_owned(),
            path: self.path.map(|path| path.to_string_lossy().into_owned()),
            mime: self.mime.map(str::to_owned),
        }
    }
}

/// Excludes `elapsed_ms` so 1 Hz ticks never emit pushes; includes `duration_ms`.
struct PlayerFingerprint {
    video_id: Option<String>,
    paused: bool,
    volume: i64,
    speed_tenths: u16,
    position_epoch: u64,
    seek_landed: bool,
    duration_ms: Option<u64>,
    shuffle: bool,
    repeat: crate::queue::Repeat,
    streaming: bool,
    radio_mode: bool,
    stream_now_playing: Option<String>,
    chapter: Option<(String, usize, usize)>,
    ab_loop: Option<AbLoopModel>,
    eq_preset: String,
    eq_bands: [f64; 10],
    eq_normalize: bool,
    queue_pos: usize,
    queue_len: usize,
    artwork_key: Option<String>,
    /// Current track's rating flags; rating mutations do not bump queue rev.
    favorite: bool,
    disliked: bool,
}

impl PlayerFingerprint {
    fn of(view: &CoreView<'_>) -> Self {
        let (pos, len) = view.queue.position();
        Self {
            video_id: view.queue.current().map(|song| song.video_id.clone()),
            paused: view.paused,
            volume: view.volume,
            speed_tenths: view.speed_tenths,
            position_epoch: view.position_epoch,
            seek_landed: view.seek_landed,
            duration_ms: view.duration_ms,
            shuffle: view.queue.shuffle,
            repeat: view.queue.repeat,
            streaming: view.streaming,
            radio_mode: view.radio_mode,
            stream_now_playing: view.stream_now_playing.as_deref().map(str::to_owned),
            chapter: view
                .chapter
                .map(|chapter| (chapter.title.to_owned(), chapter.index, chapter.count)),
            ab_loop: view.ab_loop,
            eq_preset: view.eq_preset.to_owned(),
            eq_bands: view.eq_bands,
            eq_normalize: view.eq_normalize,
            queue_pos: if len == 0 { 0 } else { pos.saturating_sub(1) },
            queue_len: len,
            artwork_key: view.artwork.as_ref().map(|art| art.key.to_owned()),
            favorite: view
                .queue
                .current()
                .is_some_and(|song| view.library.is_favorite(&song.video_id)),
            disliked: view
                .queue
                .current()
                .is_some_and(|song| view.signals.is_disliked(&song.video_id)),
        }
    }

    fn matches(&self, view: &CoreView<'_>) -> bool {
        let (pos, len) = view.queue.position();
        self.video_id.as_deref() == view.queue.current().map(|song| song.video_id.as_str())
            && self.paused == view.paused
            && self.volume == view.volume
            && self.speed_tenths == view.speed_tenths
            && self.position_epoch == view.position_epoch
            && self.seek_landed == view.seek_landed
            && self.duration_ms == view.duration_ms
            && self.shuffle == view.queue.shuffle
            && self.repeat == view.queue.repeat
            && self.streaming == view.streaming
            && self.radio_mode == view.radio_mode
            && self.stream_now_playing.as_deref() == view.stream_now_playing.as_deref()
            && self
                .chapter
                .as_ref()
                .map(|(title, index, count)| (title.as_str(), *index, *count))
                == view
                    .chapter
                    .map(|chapter| (chapter.title, chapter.index, chapter.count))
            && self.ab_loop == view.ab_loop
            && self.eq_preset == view.eq_preset
            && self.eq_bands == view.eq_bands
            && self.eq_normalize == view.eq_normalize
            && self.queue_pos == if len == 0 { 0 } else { pos.saturating_sub(1) }
            && self.queue_len == len
            && self.artwork_key.as_deref() == view.artwork.as_ref().map(|art| art.key)
            && self.favorite
                == view
                    .queue
                    .current()
                    .is_some_and(|song| view.library.is_favorite(&song.video_id))
            && self.disliked
                == view
                    .queue
                    .current()
                    .is_some_and(|song| view.signals.is_disliked(&song.video_id))
    }
}

pub struct Publisher {
    hub: Arc<RemoteSessionHub>,
    last_player: Option<PlayerFingerprint>,
    last_queue_rev: Option<u64>,
    /// Last serialized settings payload (with `rev: 0`) used for exact byte-diffing.
    last_settings: Option<Vec<u8>>,
    settings_rev: u64,
    /// Retained serialized `lyrics_snapshot` served as the initial snapshot on subscribe.
    last_lyrics: Option<Arc<Vec<u8>>>,
    #[cfg(test)]
    last_projection_work: ProjectionWork,
}

#[cfg(test)]
#[derive(Debug, Default, Clone, Copy, PartialEq, Eq)]
struct ProjectionWork {
    player_fingerprint: bool,
    queue_revision: bool,
    settings_model: bool,
}

impl Publisher {
    pub fn new(hub: Arc<RemoteSessionHub>) -> Self {
        Self {
            hub,
            last_player: None,
            last_queue_rev: None,
            last_settings: None,
            settings_rev: 0,
            last_lyrics: None,
            #[cfg(test)]
            last_projection_work: ProjectionWork::default(),
        }
    }

    /// Update player/queue baselines even without subscribers; settings stay subscriber-gated.
    pub(crate) fn observe(&mut self, view: &CoreView<'_>) {
        #[cfg(test)]
        let mut work = ProjectionWork::default();

        let player_subscribed = self.hub.any_subscribed(Topic::Player);
        #[cfg(test)]
        {
            work.player_fingerprint = true;
        }
        if self
            .last_player
            .as_ref()
            .is_none_or(|last| !last.matches(view))
        {
            self.last_player = Some(PlayerFingerprint::of(view));
            if player_subscribed {
                let payload = event_payload(&PushEvent::PlayerSnapshot {
                    model: Box::new(player_model(view)),
                });
                self.hub.broadcast(Topic::Player, &payload);
            }
        }

        let queue_subscribed = self.hub.any_subscribed(Topic::Queue);
        #[cfg(test)]
        {
            work.queue_revision = true;
        }
        let queue_rev = view.queue.rev();
        if self.last_queue_rev != Some(queue_rev) {
            self.last_queue_rev = Some(queue_rev);
            if queue_subscribed {
                self.publish_queue(queue_model(view));
            }
        }

        // Prime `last_settings` once, then gate serialization on active Settings subscribers;
        // `handle_subscribe` sends the full current snapshot.
        let settings_subscribed = self.hub.any_subscribed(Topic::Settings);
        if settings_subscribed || self.last_settings.is_none() {
            #[cfg(test)]
            {
                work.settings_model = true;
            }
            let mut settings_now = settings_model(view, 0);
            let settings_bytes = serde_json::to_vec(&settings_now).unwrap_or_default();
            if self.last_settings.as_deref() != Some(settings_bytes.as_slice()) {
                let primed = self.last_settings.is_some();
                self.last_settings = Some(settings_bytes);
                self.settings_rev += 1;
                if primed && settings_subscribed {
                    settings_now.rev = self.settings_rev;
                    let payload = event_payload(&PushEvent::SettingsSnapshot {
                        model: Box::new(settings_now),
                    });
                    self.hub.broadcast(Topic::Settings, &payload);
                }
            }
        }

        #[cfg(test)]
        {
            self.last_projection_work = work;
        }
    }

    fn publish_queue(&self, model: QueueModel) {
        let subscribers = self.hub.subscribers(Topic::Queue);
        if !subscribers
            .iter()
            .any(RemoteSessionRef::accepts_queue_deltas)
        {
            let payload = event_payload(&PushEvent::QueueSnapshot { model });
            for session in subscribers {
                self.hub.send_queue_update(&session, &payload, None);
            }
            return;
        }

        let current = Arc::new(model);
        let mut full = None;
        // New subscribers can have different metadata at the same revision.
        // Share a patch only for sessions that actually received the same baseline.
        let mut patches = Vec::<(Arc<QueueModel>, Option<Arc<Vec<u8>>>)>::new();
        for session in subscribers {
            let patch = session.queue_base().and_then(|old| {
                if let Some((_, bytes)) = patches.iter().find(|(base, _)| Arc::ptr_eq(base, &old)) {
                    return bytes.clone();
                }
                let bytes = super::proto::QueueDelta::between(&old, &current)
                    .map(|delta| event_payload(&PushEvent::QueueDelta { delta }));
                patches.push((old, bytes.clone()));
                bytes
            });
            let payload = patch.as_ref().unwrap_or_else(|| {
                full.get_or_insert_with(|| {
                    event_payload(&PushEvent::QueueSnapshot {
                        model: (*current).clone(),
                    })
                })
            });
            self.hub
                .send_queue_update(&session, payload, Some(&current));
        }
    }

    pub fn should_observe(&self, state_changed: bool) -> bool {
        state_changed
            || self.last_player.is_none()
            || self.last_queue_rev.is_none()
            || self.last_settings.is_none()
            || self.hub.any_subscribed(Topic::Player)
            || self.hub.any_subscribed(Topic::Queue)
            || self.hub.any_subscribed(Topic::Settings)
    }

    /// Enqueue initial snapshots for newly subscribed topics before `Reply`.
    pub fn handle_subscribe(
        &mut self,
        view: &CoreView<'_>,
        session: &RemoteSessionRef,
        page_id: Option<&str>,
        frame_id: u64,
        topics: &[Topic],
    ) -> bool {
        self.handle_subscribe_with_settlement(view, session, page_id, frame_id, topics, None)
    }

    pub(crate) fn handle_tracked_subscribe(
        &mut self,
        view: &CoreView<'_>,
        session: &RemoteSessionRef,
        page_id: Option<&str>,
        frame_id: u64,
        topics: &[Topic],
        settlement: super::WireSettlement,
    ) -> bool {
        self.handle_subscribe_with_settlement(
            view,
            session,
            page_id,
            frame_id,
            topics,
            Some(settlement),
        )
    }

    fn handle_subscribe_with_settlement(
        &mut self,
        view: &CoreView<'_>,
        session: &RemoteSessionRef,
        page_id: Option<&str>,
        frame_id: u64,
        topics: &[Topic],
        settlement: Option<super::WireSettlement>,
    ) -> bool {
        session
            .apply_subscribe(page_id, topics, |new_topics| {
                for &topic in new_topics {
                    let payload = match topic {
                        Topic::Player => Some(event_payload(&PushEvent::PlayerSnapshot {
                            model: Box::new(player_model(view)),
                        })),
                        Topic::Queue => {
                            let model = queue_model(view);
                            if session.accepts_queue_deltas() {
                                session.set_queue_base(Arc::new(model.clone()));
                            }
                            Some(event_payload(&PushEvent::QueueSnapshot { model }))
                        }
                        Topic::Settings => Some(event_payload(&PushEvent::SettingsSnapshot {
                            model: Box::new(settings_model(view, self.settings_rev)),
                        })),
                        Topic::Lyrics => self.last_lyrics.clone(),
                        Topic::System => None,
                    };
                    if let Some(payload) = payload
                        && !self.hub.send_event_to(session, topic, &payload)
                    {
                        return false;
                    }
                }
                let reply = ServerFrame::Reply {
                    id: frame_id,
                    resp: RemoteResponse::ok("subscribed".to_string()),
                };
                match settlement {
                    Some(settlement) => self.hub.send_tracked_raw_to(session, &reply, settlement),
                    None => self.hub.send_raw_to(session, &reply),
                }
            })
            .unwrap_or(false)
    }

    /// Advance page generation with empty topics and emit a failure reply while writer is live.
    pub(crate) fn reject_subscribe_for_shutdown(
        &self,
        session: &RemoteSessionRef,
        page_id: Option<&str>,
        frame_id: u64,
        settlement: super::WireSettlement,
    ) -> bool {
        session
            .apply_subscribe(page_id, &[], |_| {
                self.hub.send_tracked_raw_to(
                    session,
                    &ServerFrame::Reply {
                        id: frame_id,
                        resp: RemoteResponse::err("shutting_down"),
                    },
                    settlement,
                )
            })
            .unwrap_or(false)
    }

    pub fn lyrics_subscribed(&self) -> bool {
        self.hub.any_subscribed(Topic::Lyrics)
    }

    pub fn publish_lyrics(
        &mut self,
        video_id: Option<String>,
        lines: Vec<super::proto::LyricLineModel>,
    ) {
        let payload = event_payload(&PushEvent::LyricsSnapshot { video_id, lines });
        self.last_lyrics = Some(Arc::clone(&payload));
        if self.hub.any_subscribed(Topic::Lyrics) {
            self.hub.broadcast(Topic::Lyrics, &payload);
        }
    }

    pub(crate) fn quiesce_owner_admission(&self) {
        self.hub.quiesce_owner_admission();
    }

    pub(crate) async fn wait_for_wire_settlements(&self) -> bool {
        self.hub.wait_for_wire_settlements().await
    }

    pub fn shutting_down(&self) {
        if self.hub.any_subscribed(Topic::System) {
            let payload = event_payload(&PushEvent::ShuttingDown);
            self.hub.broadcast(Topic::System, &payload);
        }
        self.hub.shutdown_all();
    }
}

fn event_payload(event: &PushEvent) -> Arc<Vec<u8>> {
    Arc::new(serde_json::to_vec(event).unwrap_or_else(|_| b"{\"kind\":\"shutting_down\"}".to_vec()))
}

pub(crate) fn player_model(view: &CoreView<'_>) -> PlayerModel {
    let (pos, len) = view.queue.position();
    PlayerModel {
        track: view.queue.current().map(|song| {
            let mut track = track_model(song, view.library, view.signals);
            track.artwork = view.artwork.as_ref().map(CoreArtwork::to_wire);
            track
        }),
        paused: view.paused,
        volume: view.volume,
        speed_tenths: view.speed_tenths,
        elapsed_ms: view.elapsed_ms,
        duration_ms: view.duration_ms,
        position_epoch: view.position_epoch,
        seek_landed: view.seek_landed,
        shuffle: view.queue.shuffle,
        repeat: view.queue.repeat,
        streaming: view.streaming,
        radio_mode: view.radio_mode,
        stream_now_playing: view.stream_now_playing.as_deref().map(str::to_owned),
        chapter: view.chapter.map(CoreChapter::to_wire),
        ab_loop: view.ab_loop,
        owner_mode: view.owner_mode,
        eq: EqModel {
            preset: view.eq_preset.to_owned(),
            bands: view.eq_bands,
            normalize: view.eq_normalize,
        },
        queue_pos: if len == 0 { 0 } else { pos.saturating_sub(1) },
        queue_len: len,
    }
}

pub(crate) fn queue_model(view: &CoreView<'_>) -> QueueModel {
    QueueModel {
        rev: view.queue.rev(),
        items: view
            .queue
            .ordered_iter()
            .map(|song| track_model(song, view.library, view.signals))
            .collect(),
    }
}

pub(crate) fn settings_model(view: &CoreView<'_>, rev: u64) -> super::proto::SettingsModelV8 {
    use super::proto::{
        AnimationsModel, AudioSettingsModel, KeymapSettingsModel, LongFormSeekEffective,
        LongFormSeekReason, PlaybackSettingsModel, SearchSettingsModel, SettingsModelV8,
        StorageSettingsModel, StreamingSettingsModel, ThemePresetModel, ThemeSettingsModel,
        UiSettingsModel,
    };
    use crate::theme::{ThemePreset, ThemeRole};

    let c = view.config;
    let audio = c.audio.runtime();
    let anim = &c.animations;
    let has_key = std::env::var_os("GEMINI_API_KEY").is_some_and(|v| !v.is_empty())
        || c.gemini_api_key
            .as_deref()
            .is_some_and(|key| !key.trim().is_empty());
    let long_form_seek = matches!(
        view.owner_mode,
        InstanceMode::Daemon | InstanceMode::StandaloneTui
    )
    .then(|| {
        let requested = c.audio.mpv.long_form_seek_optimization;
        let (effective, reason) = view.long_form_seek_status.map_or(
            (LongFormSeekEffective::NoMedia, LongFormSeekReason::NoMedia),
            |status| {
                (
                    long_form_seek_effective(status.effective),
                    long_form_seek_reason(status.reason),
                )
            },
        );
        (requested, effective, reason)
    });

    SettingsModelV8 {
        rev,
        playback: PlaybackSettingsModel {
            speed_tenths: view.speed_tenths,
            seek_seconds: c.effective_seek_seconds().round() as u16,
            gapless: c.gapless.unwrap_or(true),
            enqueue_next: c.enqueue_next.unwrap_or(false),
            autoplay_on_start: c.autoplay_on_start.unwrap_or(false),
            mouse_wheel_volume: c.mouse_wheel_volume.unwrap_or(true),
            media_controls: c.media_controls.unwrap_or(true),
            volume: view.volume,
            shuffle: view.queue.shuffle,
            repeat: view.queue.repeat,
        },
        eq: EqModel {
            preset: view.eq_preset.to_owned(),
            bands: view.eq_bands,
            normalize: view.eq_normalize,
        },
        streaming: StreamingSettingsModel {
            ai_enabled: c.ai_enabled.unwrap_or(true),
            gemini_model: c.gemini_model.api_id().to_string(),
            autoplay: c.autoplay_streaming.unwrap_or(false),
            mode: serde_json::to_value(c.streaming.mode)
                .ok()
                .and_then(|v| v.as_str().map(str::to_string))
                .unwrap_or_else(|| "balanced".to_string()),
            has_gemini_key: has_key,
        },
        search: SearchSettingsModel {
            default_source: c.search.source,
            soundcloud_enabled: c.search.soundcloud,
            audius_enabled: c.search.audius,
            jamendo_enabled: c.search.jamendo,
            internet_archive_enabled: c.search.internet_archive,
            radio_browser_enabled: c.search.radio_browser,
            audius_app_name: c.search.audius_app_name.clone(),
            jamendo_client_id: c.search.jamendo_client_id.clone(),
        },
        ui: UiSettingsModel {
            language: match c.language {
                crate::i18n::Language::English => "en".to_string(),
                crate::i18n::Language::Korean => "ko".to_string(),
                crate::i18n::Language::Japanese => "ja".to_string(),
            },
            mouse: c.mouse.unwrap_or(true),
            album_art: c.album_art.unwrap_or(false),
            romanized_titles: c.romanized_titles.unwrap_or(false),
        },
        storage: StorageSettingsModel {
            download_dir: c.download_dir.as_ref().map(|p| p.display().to_string()),
            cookies_file: c.cookies_file.as_ref().map(|p| p.display().to_string()),
            download_concurrency: c.download_concurrency.unwrap_or(3) as u32,
        },
        audio: AudioSettingsModel {
            backend: audio.backend.id().to_owned(),
            mpv_output: audio.mpv.output,
            mpv_device: audio.mpv.device,
            mpv_cache_forward: audio.mpv.cache_forward,
            mpv_cache_back: audio.mpv.cache_back,
            long_form_seek_optimization: long_form_seek.map(|status| status.0),
            long_form_seek_effective: long_form_seek.map(|status| status.1),
            long_form_seek_reason: long_form_seek.map(|status| status.2),
        },
        animations: AnimationsModel {
            master: anim.master,
            pause_unfocused: anim.pause_unfocused,
            fps: anim.effective_fps(),
            title: anim.title,
            heart: anim.heart,
            seekbar: anim.seekbar,
            spinner: anim.spinner,
            eq_bars: anim.eq_bars,
            controls: anim.controls,
            border: anim.border,
            track_intro: anim.track_intro,
            lyrics: anim.lyrics,
            toast: anim.toast,
            volume_flash: anim.volume_flash,
            like_burst: anim.like_burst,
            seek_flash: anim.seek_flash,
            selection: anim.selection,
            stagger: anim.stagger,
            caret: anim.caret,
            tabs: anim.tabs,
            popup_fade: anim.popup_fade,
            activity: anim.activity,
            about_fx: anim.about_fx,
            time_glow: anim.time_glow,
            progress_sparkle: anim.progress_sparkle,
            border_chase: anim.border_chase,
            pause_flash: anim.pause_flash,
            error_shake: anim.error_shake,
            visualizer: anim.visualizer,
            rain: anim.rain,
            donut: anim.donut,
            starfield: anim.starfield,
            bounce: anim.bounce,
            comets: anim.comets,
            snow: anim.snow,
            fireflies: anim.fireflies,
            cube: anim.cube,
            aquarium: anim.aquarium,
            waves: anim.waves,
            fireworks: anim.fireworks,
            life: anim.life,
            pipes: anim.pipes,
            plasma: anim.plasma,
        },
        theme: ThemeSettingsModel {
            preset: c.theme.preset.clone(),
            roles: ThemeRole::ALL
                .into_iter()
                .map(|role| (role.id().to_string(), c.theme.effective_hex(role)))
                .collect(),
            overrides: c.theme.active_overrides().clone(),
            background_none: c.theme.is_role_transparent(ThemeRole::Background),
            retro: c.retro_mode,
            presets: ThemePreset::ALL
                .into_iter()
                .map(|preset| ThemePresetModel {
                    name: preset.id().to_string(),
                    label: preset.label().to_string(),
                    swatch: ThemeRole::ALL
                        .into_iter()
                        .take(6)
                        .map(|role| (role.id().to_string(), role.default_hex(preset).to_string()))
                        .collect(),
                })
                .collect(),
        },
        keymap: {
            let keymap = crate::keymap::KeyMap::from_config(c);
            KeymapSettingsModel {
                bindings: keymap.wire_bindings(),
                actions: crate::keymap::wire_actions()
                    .into_iter()
                    .map(|action| super::proto::ActionInfoModel {
                        context: action.context.to_owned(),
                        id: action.id.to_owned(),
                        label: action.label,
                        default_chord: action.default_chord,
                    })
                    .collect(),
            }
        },
    }
}

pub(crate) fn long_form_seek_effective(
    state: crate::player::long_form_seek::CacheEffectiveState,
) -> super::proto::LongFormSeekEffective {
    use super::proto::LongFormSeekEffective as Wire;
    use crate::player::long_form_seek::CacheEffectiveState as Player;

    match state {
        Player::NoMedia => Wire::NoMedia,
        Player::RamOnly => Wire::RamOnly,
        Player::Probing => Wire::Probing,
        Player::EnablePending => Wire::EnablePending,
        Player::DiskActive => Wire::DiskActive,
        Player::DisablePending => Wire::DisablePending,
        Player::LatchedUntilClose => Wire::LatchedUntilClose,
        Player::EmergencyClosePending => Wire::EmergencyClosePending,
        Player::Overridden => Wire::Overridden,
        Player::Unavailable => Wire::Unavailable,
    }
}

pub(crate) fn long_form_seek_reason(
    reason: crate::player::long_form_seek::CacheReason,
) -> super::proto::LongFormSeekReason {
    use super::proto::LongFormSeekReason as Wire;
    use crate::player::long_form_seek::CacheReason as Player;

    match reason {
        Player::RequestedOff => Wire::RequestedOff,
        Player::NoMedia => Wire::NoMedia,
        Player::AwaitingMediaFacts => Wire::AwaitingMediaFacts,
        Player::ShortMedia => Wire::ShortMedia,
        Player::SequentialPlayback => Wire::SequentialPlayback,
        Player::SeekBelowThreshold => Wire::SeekBelowThreshold,
        Player::SeekWithinCachedRange => Wire::SeekWithinCachedRange,
        Player::LocalSource => Wire::LocalSource,
        Player::LiveSource => Wire::LiveSource,
        Player::UnseekableSource => Wire::UnseekableSource,
        Player::PartiallySeekableUnproven => Wire::PartiallySeekableUnproven,
        Player::ReadOnlyInstance => Wire::ReadOnlyInstance,
        Player::UnsupportedMpv => Wire::UnsupportedMpv,
        Player::CustomMpvOverride => Wire::CustomMpvOverride,
        Player::CacheRootUnavailable => Wire::CacheRootUnavailable,
        Player::InsufficientFreeSpace => Wire::InsufficientFreeSpace,
        Player::UnsafeRateBound => Wire::UnsafeRateBound,
        Player::InvalidRangeState => Wire::InvalidRangeState,
        Player::ProbeFailed => Wire::ProbeFailed,
        Player::AutoUncachedSeek => Wire::AutoUncachedSeek,
        Player::OnEligibleMedia => Wire::OnEligibleMedia,
        Player::UserRequestedOff => Wire::UserRequestedOff,
        Player::SoftCapReached => Wire::SoftCapReached,
        Player::FreeSpaceFloor => Wire::FreeSpaceFloor,
        Player::WriteBudgetExhausted => Wire::WriteBudgetExhausted,
        Player::PropertyRejected => Wire::PropertyRejected,
        Player::PropertyTimeout => Wire::PropertyTimeout,
        Player::PropertyVerificationFailed => Wire::PropertyVerificationFailed,
        Player::DisableFailed => Wire::DisableFailed,
        Player::MediaClosed => Wire::MediaClosed,
    }
}

pub(crate) fn track_model(
    song: &Song,
    library: &crate::library::Library,
    signals: &crate::signals::Signals,
) -> TrackModel {
    TrackModel {
        video_id: crate::api::sanitize_provider_id(&song.video_id),
        title: crate::api::sanitize_title(&song.title),
        artist: crate::api::sanitize_artist(&song.artist),
        album: song.album.as_deref().map(crate::api::sanitize_album),
        duration_ms: song_duration_ms(song),
        source: song.source,
        is_local: song.local_path.is_some(),
        downloaded: false,
        favorite: library.is_favorite(&song.video_id),
        disliked: signals.is_disliked(&song.video_id),
        display_title: None,
        display_artist: None,
        artwork: None,
        watch_url: None,
        is_live: song.is_radio_station(),
    }
}

fn song_duration_ms(song: &Song) -> Option<u64> {
    if let Some(secs) = song.duration_secs {
        return Some(u64::from(secs) * 1000);
    }
    let mut total: u64 = 0;
    let mut any = false;
    for part in song.duration.split(':') {
        let field: u64 = part.trim().parse().ok()?;
        total = total.checked_mul(60)?.checked_add(field)?;
        any = true;
    }
    if any && !song.duration.trim().is_empty() {
        // Reject overflow on garbage duration strings instead of wrapping or panicking.
        total.checked_mul(1000)
    } else {
        None
    }
}

/// Test-only helper; leaks a default `Config` so callers can borrow a `CoreView` in one line.
#[cfg(test)]
pub(crate) fn test_view(queue: &Queue) -> CoreView<'_> {
    CoreView {
        queue,
        paused: false,
        volume: 55,
        speed_tenths: 10,
        elapsed_ms: Some(1_000),
        duration_ms: Some(10_000),
        position_epoch: 1,
        seek_landed: false,
        streaming: false,
        radio_mode: false,
        stream_now_playing: None,
        chapter: None,
        ab_loop: None,
        owner_mode: InstanceMode::StandaloneTui,
        eq_preset: "Flat",
        eq_bands: [0.0; 10],
        eq_normalize: false,
        config: Box::leak(Box::new(crate::config::Config::default())),
        long_form_seek_status: None,
        artwork: None,
        library: Box::leak(Box::new(crate::library::Library::default())),
        signals: Box::leak(Box::new(crate::signals::Signals::default())),
    }
}

#[cfg(test)]
mod tests;
