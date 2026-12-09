use super::super::*;

impl App {
    pub(in crate::app) fn settings_request_confirm(&mut self, confirm: SettingsConfirm) {
        self.overlays.pending_settings_confirm = Some(confirm);
        self.status.text.clear();
        self.dirty = true;
    }

    pub(in crate::app) fn settings_apply_confirm(&mut self, confirm: SettingsConfirm) -> Vec<Cmd> {
        self.overlays.pending_settings_confirm = None;
        match confirm {
            SettingsConfirm::RetroMode => {
                self.settings_toggle_retro_mode();
                Vec::new()
            }
            SettingsConfirm::ResetKeybindings => self.settings_reset_keybindings(),
            SettingsConfirm::ResetAll => self.settings_reset_all(),
            SettingsConfirm::ClearRomanizedTitleCache => {
                self.settings_clear_romanized_title_cache()
            }
            SettingsConfirm::LastfmDisconnect => {
                if let Some(st) = self.settings.as_mut() {
                    st.draft.lastfm_session_key.clear();
                    st.draft.lastfm_username.clear();
                }
                self.config.scrobble.lastfm.session_key = None;
                self.config.scrobble.lastfm.username = None;
                self.status.text = t!(
                    "Last.fm disconnected",
                    "Last.fm 연결을 해제했어요",
                    "Last.fmの接続を解除しました"
                )
                .to_owned();
                self.status.kind = StatusKind::Info;
                vec![
                    Cmd::Persist(PersistCmd::Config(Box::new(self.config.clone()))),
                    Cmd::Scrobble(ScrobbleCmd::Reconfigure(Box::new(
                        self.config.scrobble_settings(),
                    ))),
                ]
            }
            SettingsConfirm::SpotifyDisconnect => {
                vec![Cmd::Transfer(
                    crate::transfer::actor::TransferCmd::Disconnect,
                )]
            }
            SettingsConfirm::EditApiKey => {
                // Clear masked secret buffer to avoid blind append; secret_restore restores it if left empty.
                let st = self.settings_mut();
                st.secret_restore = Self::settings_text_buf(st).map(|buf| {
                    let prev = buf.clone();
                    buf.clear();
                    prev
                });
                st.text_cursor = TextCursor::default();
                st.editing_text = true;
                self.dirty = true;
                Vec::new()
            }
        }
    }

    pub(in crate::app) fn settings_toggle_retro_mode(&mut self) {
        let Some(st) = self.settings.as_mut() else {
            return;
        };
        st.draft.retro_mode = !st.draft.retro_mode;
        if st.draft.retro_mode {
            st.draft.theme.set_preset(crate::theme::ThemePreset::Retro);
            st.draft.language = crate::i18n::Language::English;
            self.theme = st.draft.theme.normalized();
            crate::i18n::set_language(crate::i18n::Language::English);
            self.status.text = t!(
                "Retro mode enabled: English + Retro theme",
                "레트로 모드 켜짐: 영어 + 레트로 테마",
                "レトロモードオン: 英語 + レトロテーマ"
            )
            .to_owned();
        } else {
            self.status.text = t!(
                "Retro mode disabled",
                "레트로 모드 꺼짐",
                "レトロモードオフ"
            )
            .to_owned();
        }
        self.dirty = true;
    }

    pub(in crate::app) fn settings_reset_keybindings(&mut self) -> Vec<Cmd> {
        let Some(st) = self.settings.as_mut() else {
            return Vec::new();
        };
        st.keymap = KeyMap::default();
        st.mousemap.reset_all();
        st.capturing = None;
        self.status.text = t!(
            "Keybindings reset to defaults",
            "단축키를 기본값으로 되돌렸어요",
            "ショートカットをデフォルトに戻しました"
        )
        .to_owned();
        self.dirty = true;
        Vec::new()
    }

    pub(in crate::app) fn settings_clear_romanized_title_cache(&mut self) -> Vec<Cmd> {
        self.romanization.cache.clear();
        self.romanization.pending.clear();
        self.romanization.min_valid_request_id =
            self.romanization.next_request_id.saturating_add(1);
        self.status.text = t!(
            "Romanized title cache cleared",
            "로마자 제목 캐시를 삭제했어요",
            "ローマ字タイトルのキャッシュを削除しました"
        )
        .to_owned();
        self.dirty = true;
        vec![Cmd::Persist(PersistCmd::ClearRomanizedTitles)]
    }

    pub(in crate::app) fn settings_edit_text(&mut self, k: KeyEvent) -> Vec<Cmd> {
        let Some(field) = self.settings.as_ref().and_then(|s| s.current_field()) else {
            return Vec::new();
        };
        self.dirty = true;
        if let Some(action) = self.keymap.text_edit_action(k.into()) {
            if let Some(st) = self.settings.as_mut() {
                let mut cursor = st.text_cursor;
                if let Some(buf) = Self::settings_text_buf(st) {
                    let _ = apply_text_edit_action(action, &mut cursor, buf);
                }
                st.text_cursor = cursor;
            }
            return Vec::new();
        }
        match k.code {
            KeyCode::Enter | KeyCode::Esc => {
                if let Field::ThemeColor(role) = field {
                    return self.settings_commit_color(role);
                }
                if let Some(st) = self.settings.as_mut() {
                    st.editing_text = false;
                    if let Some(prev) = st.secret_restore.take()
                        && let Some(buf) = Self::settings_text_buf(st)
                        && buf.is_empty()
                    {
                        *buf = prev;
                    }
                }
                self.settings_persist_text_field(field)
            }
            KeyCode::Char(c) => {
                if let Some(st) = self.settings.as_mut() {
                    let mut cursor = st.text_cursor;
                    if let Some(buf) = Self::settings_text_buf(st) {
                        cursor.insert_char(buf, c);
                    }
                    st.text_cursor = cursor;
                }
                Vec::new()
            }
            _ => Vec::new(),
        }
    }

    pub(in crate::app) fn settings_commit_color(&mut self, role: ThemeRole) -> Vec<Cmd> {
        let value = self
            .settings
            .as_ref()
            .and_then(|s| s.draft.text_value(Field::ThemeColor(role)))
            .unwrap_or_default()
            .to_owned();
        let Some(st) = self.settings.as_mut() else {
            return Vec::new();
        };
        match st.draft.theme.set_override(role, &value) {
            Ok(()) => {
                st.editing_text = false;
                self.theme = st.draft.theme.normalized();
                let label = role.label();
                let hex = st.draft.theme.effective_hex(role);
                self.status.text = match crate::i18n::current() {
                    crate::i18n::Language::Korean => format!("{label} 을(를) {hex} 로 설정함"),
                    crate::i18n::Language::Japanese => format!("{label} を {hex} に設定"),
                    _ => format!("Set {label} to {hex}"),
                };
            }
            Err(msg) => {
                st.editing_text = true;
                self.status.text = msg;
            }
        }
        self.dirty = true;
        Vec::new()
    }

    pub(in crate::app) fn settings_text_buf(st: &mut SettingsState) -> Option<&mut String> {
        match st.current_field()? {
            Field::CookiesFile => Some(&mut st.draft.cookies_file),
            Field::DownloadDir => Some(&mut st.draft.download_dir),
            Field::LocalMusicRoot => Some(&mut st.draft.local_music_root),
            Field::AudioMpvOutput => Some(&mut st.draft.audio_mpv_output),
            Field::AudioMpvDevice => Some(&mut st.draft.audio_mpv_device),
            Field::AudioMpvCacheForward => Some(&mut st.draft.audio_mpv_cache_forward),
            Field::AudioMpvCacheBack => Some(&mut st.draft.audio_mpv_cache_back),
            Field::AudiusAppName => st.draft.search.audius_app_name.as_mut(),
            Field::JamendoClientId => st.draft.search.jamendo_client_id.as_mut(),
            Field::ApiKey => Some(&mut st.draft.gemini_api_key),
            Field::ListenBrainzToken => Some(&mut st.draft.listenbrainz_token),
            Field::SpotifyClientId => Some(&mut st.draft.spotify_client_id),
            Field::SpotifyRedirectPort => Some(&mut st.draft.spotify_redirect_port),
            Field::ThemeColor(role) => st.draft.theme.override_value_mut(role),
            _ => None,
        }
    }

    pub(in crate::app) fn finish_settings_text_edit(&mut self) {
        let Some(st) = self.settings.as_mut() else {
            return;
        };
        if !st.editing_text {
            return;
        }
        st.editing_text = false;
        if let Some(prev) = st.secret_restore.take()
            && let Some(buf) = Self::settings_text_buf(st)
            && buf.is_empty()
        {
            *buf = prev;
        }
    }

    pub(in crate::app) fn apply_settings_save(&mut self, st: SettingsState) -> Vec<Cmd> {
        self.overlays.pending_settings_confirm = None;
        self.overlays.recording_settings = None;
        self.overlays.recordings_browser = None;
        self.overlays.spotify_picker = None;
        self.overlays.audio_output_picker = None;
        self.cancel_music_server_session();
        self.settings = None;
        self.mode = Mode::Player;
        self.dirty = true;
        let d = &st.draft;
        self.playback.speed = d.speed;
        self.audio.seek_seconds = d.seek_seconds;
        self.audio.local_crossfade = d.local_crossfade;
        self.audio.bands = d.eq_bands;
        self.audio.preset = d.eq_preset;
        self.audio.normalize = d.normalize;
        let old_autoplay_streaming = self.autoplay_streaming;
        let old_streaming_mode = self.config.streaming.mode;
        let old_streaming_ai_enabled = self.config.streaming.ai.enabled;
        let old_streaming_source = self.config.effective_search().streaming_source;
        // Post-admission commit only: do not reset failure counters or trigger refills here.
        self.autoplay_streaming = d.autoplay_streaming;
        let model_changed = self.ai.model != d.gemini_model;
        self.ai.model = d.gemini_model;
        let old_key = self.config.gemini_api_key.clone();
        let old_beginner_mode = self.config.beginner_mode;
        let old_ai_enabled = self.config.effective_ai_enabled();
        let old_romanized_titles = self.config.effective_romanized_titles();
        let old_album_art_quality = self.config.album_art_quality;
        let old_download_dir = self.config.effective_download_dir();
        let old_local_roots = self.local_scan_roots();
        let normal_theme = if self.radio_dedicated_mode {
            Some(
                self.radio_mode
                    .normal_mode_theme
                    .clone()
                    .unwrap_or_else(|| self.config.effective_theme()),
            )
        } else if self.local_dedicated_mode {
            Some(
                self.local_mode
                    .normal_mode_theme
                    .clone()
                    .unwrap_or_else(|| self.config.effective_theme()),
            )
        } else {
            None
        };
        let old_zoom = self.zoom.percent();
        d.apply_to(&mut self.config);
        let streaming_generation_changed = (old_autoplay_streaming && !self.autoplay_streaming)
            || old_streaming_mode != self.config.streaming.mode
            || old_streaming_ai_enabled != self.config.streaming.ai.enabled
            || old_streaming_source != self.config.effective_search().streaming_source
            || old_ai_enabled != self.config.effective_ai_enabled()
            || old_key != self.config.gemini_api_key
            || model_changed;
        if streaming_generation_changed {
            self.cancel_pending_streaming_recommendation();
        }
        if old_ai_enabled != self.config.effective_ai_enabled()
            || old_key != self.config.gemini_api_key
            || model_changed
        {
            self.streaming.ai_cache.clear();
        }
        let album_art_quality_changed = self.config.album_art_quality != old_album_art_quality;
        crate::i18n::set_dj_gem_language(self.config.effective_dj_gem_language());
        if self.zoom.supported() && self.zoom.set(self.config.effective_text_zoom()) != old_zoom {
            self.request_native_image_clear();
        }
        self.search.source = self.config.effective_search().source;
        self.keymap = st.keymap.clone();
        self.config.keybindings = self.keymap.to_overrides();
        self.mousemap = st.mousemap.clone();
        self.config.mouse_bindings = self.mousemap.to_overrides();
        self.theme = st.draft.theme.normalized();
        if self.radio_dedicated_mode {
            self.radio_mode.radio_mode_theme = Some(self.theme.clone());
            self.config.radio_theme = Some(self.theme.clone());
            if let Some(normal_theme) = normal_theme {
                self.radio_mode.normal_mode_theme = Some(normal_theme.clone());
                self.config.theme = normal_theme;
            }
        } else if self.local_dedicated_mode {
            self.local_mode.local_mode_theme = Some(self.theme.clone());
            // apply_to overwrites config.theme with the mode draft; restore the stashed normal theme.
            self.config.local_theme = Some(self.theme.clone());
            if let Some(normal_theme) = normal_theme {
                self.local_mode.normal_mode_theme = Some(normal_theme.clone());
                self.config.theme = normal_theme;
            }
        } else {
            self.config.theme = self.theme.clone();
        }
        self.ensure_radio_mode_constraints();
        let key_changed = self.config.gemini_api_key != old_key;
        let ai_enabled_changed = self.config.effective_ai_enabled() != old_ai_enabled;
        let romanized_changed = self.config.effective_romanized_titles() != old_romanized_titles;
        // Fold live volume changes in so saving does not overwrite with the startup value.
        self.config.volume = self.playback.volume;
        self.sync_playback_modes_to_config();
        self.status.text =
            t!("Settings saved", "설정을 저장했어요", "設定を保存しました").to_owned();
        if !self.zoom.supported() && st.draft.big_text && old_zoom <= 100 {
            self.status.text = t!(
                "Large text saved, but this terminal can't scale text (kitty 0.40+, Windows Terminal, …)",
                "큰 글자 설정은 저장됐지만 이 터미널은 글자 확대를 지원하지 않아요 (kitty 0.40+, Windows Terminal 등 가능)",
                "大きな文字の設定は保存されましたが、このターミナルは文字の拡大に対応していません (kitty 0.40+, Windows Terminal など)"
            )
            .to_owned();
        }
        // Run after generic save toast and before cloning Config for persistence.
        self.apply_beginner_mode_settings_transition(
            old_beginner_mode,
            d.restart_beginner_tutorial,
        );
        let mut cmds = vec![Cmd::Persist(PersistCmd::Config(Box::new(
            self.config.clone(),
        )))];
        if key_changed || ai_enabled_changed || romanized_changed {
            cmds.push(Cmd::ReloadAi {
                key: self.config.effective_ai_service_key(),
                model: self.ai.model,
                assistant_enabled: self.config.effective_ai_enabled(),
            });
            if key_changed || romanized_changed {
                cmds.extend(self.request_current_surfaces_romanization());
            }
        } else if model_changed {
            cmds.push(Cmd::SetAiModel(self.ai.model));
        }
        let new_download_dir = self.config.effective_download_dir();
        if new_download_dir != old_download_dir {
            cmds.push(Cmd::Download(DownloadCmd::SetDir(new_download_dir.clone())));
            cmds.push(Cmd::Download(DownloadCmd::Scan(new_download_dir)));
        }
        if self.local_dedicated_mode && self.local_scan_roots() != old_local_roots {
            cmds.extend(self.request_local_scan(false));
        }
        cmds.extend(self.reconcile_recorder());
        cmds.push(Cmd::Scrobble(ScrobbleCmd::Reconfigure(Box::new(
            self.config.scrobble_settings(),
        ))));
        if !self.config.effective_album_art() {
            self.clear_artwork();
        } else if let Some(song) = self.queue.current().cloned() {
            // Local embedded covers use a fixed 768px cap, so remote quality changes skip re-decoding them.
            if album_art_quality_changed && song.local_path.is_none() {
                self.clear_artwork();
            }
            if self.art.video_id.as_deref() != Some(song.video_id.as_str())
                && let Some(source) = self.artwork_source(&song)
            {
                self.art.loading = true;
                cmds.push(Cmd::FetchArtwork {
                    video_id: song.video_id.clone(),
                    source,
                });
            }
        }
        cmds
    }
}
