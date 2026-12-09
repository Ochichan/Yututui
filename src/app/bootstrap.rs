use super::*;

impl App {
    pub fn new(volume: i64) -> Self {
        let personal_state = crate::personal_state::legacy_state(
            &Library::default(),
            &Playlists::default(),
            &Signals::default(),
            &StationStore::default(),
        )
        .unwrap_or_default();
        let revision_guard = crate::sync::OwnerRevisionGuard::new(personal_state.revision);
        Self {
            should_quit: false,
            dirty: true,
            // Armed at launch to scrub any IME preedit ghost left by the parent shell.
            ime_scrub_burst: IME_SCRUB_BURST_TICKS,
            mode: Mode::Player,
            authenticated: false,
            keymap: KeyMap::default(),
            terminal_keyboard_mode: crate::terminal_keyboard::KeyboardInputMode::default(),
            mousemap: MouseMap::default(),
            theme: ThemeConfig::default(),
            radio_dedicated_mode: false,
            radio_mode: RadioMode::default(),
            local_dedicated_mode: false,
            local_mode: LocalMode::default(),
            overlays: Overlays::default(),
            transfer_running: false,
            personal_export: PersonalDataExportState::default(),
            personal_state: PersonalStateRuntime {
                ledger: personal_state,
                revision_guard,
                sync_ui: SyncUiState::default(),
                ..PersonalStateRuntime::default()
            },
            playback: Playback {
                volume: volume.clamp(0, VOLUME_MAX),
                speed: 1.0,
                ..Default::default()
            },
            sleep: SleepState::default(),
            recorder: crate::recorder::RecorderState::default(),
            media_art: None,
            queue: Queue::default(),
            status: Status::default(),
            status_text_prev: String::new(),
            video: Video::default(),
            anim: Animation::default(),
            fx: FxState::new(volume.clamp(0, VOLUME_MAX)),
            audio: AudioEq::default(),
            audio_devices: AudioDeviceRuntime::default(),
            autoplay_streaming: false,
            dropdowns: Dropdowns::default(),
            queue_popup: QueuePopup::default(),
            search_filter: SearchFilterPopup::default(),
            config: Config::default(),
            onboarding: OnboardingState::default(),
            tool_setup: None,
            runtime_tool_checks: false,
            settings: None,
            ai: AiState {
                available: false,
                model: GeminiModel::default(),
                messages: Vec::new(),
                transcript_revision: 0,
                transcript_cache_token: Arc::new(()),
                input: String::new(),
                input_cursor: TextCursor::default(),
                select_all: false,
                thinking: false,
                suggestions: Vec::new(),
                suggestions_selected: 0,
                focus: AiFocus::Input,
            },
            romanization: RomanizationRuntime::default(),
            streaming: StreamingRuntime::default(),
            why_gem: crate::why_gem::WhyGemLedger::default(),
            consecutive_play_errors: 0,
            playlists: Arc::new(Playlists::default()),
            station: StationStore::default(),
            search: SearchState {
                input: String::new(),
                input_cursor: TextCursor::default(),
                source: SearchSource::Youtube,
                select_all: false,
                focus: SearchFocus::Input,
                results: Vec::new(),
                selected: 0,
                anchor: 0,
                picked: BTreeSet::new(),
                kind: SearchKind::default(),
                searching: false,
                failed: false,
                request_id: 0,
                artist: None,
            },
            library: Arc::new(Library::default()),
            signals: Arc::new(Signals::default()),
            session: Session::default(),
            library_ui: LibraryView::default(),
            server: ServerUiState::default(),
            library_rows_cache: RefCell::new(None),
            favorite_index: RefCell::new(None),
            playlist_rows_cache: RefCell::new(None),
            all_count_cache: Cell::new(None),
            yid_scan_memo: RefCell::new(None),
            playlist_picker: None,
            interaction: Interaction::default(),
            lyrics: Lyrics::default(),
            art: ArtState::default(),
            downloads: Downloads::default(),
            download_store: DownloadStore::default(),
            prefetch: Prefetch::default(),
            heal: YtdlpHeal::default(),
            bridges: RenderBridges::default(),
            hits: HitMap::default(),
            radio_resync_at: None,
            focused: true,
            zoom: crate::zoom::ZoomHandle::default(),
        }
    }

    pub fn apply_config(&mut self, cfg: &Config) {
        let animations_were_on = self.animations().master;
        self.audio.preset = cfg.eq_preset;
        self.audio.bands = cfg.effective_eq_bands();
        self.audio.normalize = cfg.effective_normalize();
        self.playback.speed = cfg.effective_speed();
        self.audio.seek_seconds = cfg.effective_seek_seconds();
        self.audio.local_crossfade = cfg.effective_local_crossfade();
        // Overlap capability is populated asynchronously after startup to avoid a blocking mpv probe before first frame.
        self.queue.set_shuffle(cfg.effective_shuffle());
        self.queue.repeat = cfg.effective_repeat();
        // Streaming and repeat are mutually exclusive in music mode; repeat wins on hand-edited configs.
        self.autoplay_streaming = crate::playback_policy::streaming_enabled_with_repeat(
            cfg.effective_autoplay_streaming(),
            self.queue.repeat,
        );
        self.ai.available = cfg.effective_ai_key().is_some();
        self.ai.model = cfg.effective_gemini_model();
        self.keymap = KeyMap::from_config(cfg);
        self.mousemap = MouseMap::from_config(cfg);
        let normal_theme = cfg.effective_theme();
        // Preserve a live in-session radio theme pick when config has none.
        if let Some(radio_theme) = cfg.effective_radio_theme() {
            self.radio_mode.radio_mode_theme = Some(radio_theme);
        }
        // Preserve a live in-session Local Deck theme pick when reapplying a config without one.
        if cfg.local_theme.is_some() || self.local_mode.local_mode_theme.is_none() {
            self.local_mode.local_mode_theme = Some(cfg.effective_local_theme());
        }
        if self.radio_dedicated_mode {
            self.radio_mode.normal_mode_theme = Some(normal_theme);
            self.theme = self
                .radio_mode
                .radio_mode_theme
                .clone()
                .unwrap_or_else(ThemeConfig::radio);
        } else if self.local_dedicated_mode {
            self.local_mode.normal_mode_theme = Some(normal_theme);
            self.theme = self
                .local_mode
                .local_mode_theme
                .clone()
                .unwrap_or_else(ThemeConfig::local_launch);
        } else {
            self.theme = normal_theme;
        }
        let search =
            Self::search_config_for_radio_mode(cfg.effective_search(), self.radio_dedicated_mode);
        self.search.source = search.normalized_source(search.source);
        crate::i18n::set_language(cfg.effective_language());
        crate::i18n::set_dj_gem_language(cfg.effective_dj_gem_language());
        // Guard with supported() so zoom saved under kitty does not garble a later tmux session.
        if self.zoom.supported() {
            self.zoom.set(cfg.effective_text_zoom());
        }
        self.config = cfg.clone();
        self.ensure_radio_mode_constraints();
        if animations_were_on && !self.animations().master {
            self.fx.cancel();
        }
    }

    pub fn search_config_for_mode(&self) -> SearchConfig {
        Self::search_config_for_radio_mode(
            self.config.effective_search(),
            self.radio_dedicated_mode,
        )
    }

    fn search_config_for_radio_mode(
        mut search: SearchConfig,
        streaming_mode: bool,
    ) -> SearchConfig {
        if streaming_mode {
            search.youtube = false;
            search.soundcloud = false;
            search.audius = false;
            search.jamendo = false;
            search.internet_archive = false;
            search.open_subsonic = false;
            search.radio_browser = true;
            search.source = SearchSource::RadioBrowser;
        } else {
            search.radio_browser = false;
            if search.source == SearchSource::RadioBrowser {
                search.source = SearchSource::Youtube;
            }
        }
        search.normalized()
    }

    pub fn retro_mode(&self) -> bool {
        self.settings.as_ref().map_or_else(
            || self.config.effective_retro_mode(),
            |s| s.draft.retro_mode,
        )
    }

    pub fn beginner_mode(&self) -> bool {
        self.settings
            .as_ref()
            .map_or(self.config.beginner_mode, |settings| {
                settings.draft.beginner_mode
            })
    }

    pub fn beginner_labels_enabled(&self) -> bool {
        self.beginner_mode()
    }

    pub fn player_bar_position(&self) -> crate::config::PlayerBarPosition {
        self.settings.as_ref().map_or_else(
            || self.config.effective_player_bar_position(),
            |s| s.draft.player_bar_position,
        )
    }

    pub fn control_box_active(&self) -> bool {
        self.player_bar_position() == crate::config::PlayerBarPosition::Bottom
            && (self.mode == Mode::Player || !self.config.control_box_collapsed())
    }
}
