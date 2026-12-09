use super::*;

const ART_REFRESH_OVERLAY_CLEAR_FRAMES: u8 = 3;

pub(in crate::app) const ART_OVERLAY_EQ_BIT: u32 = 1 << 0;
pub(in crate::app) const ART_OVERLAY_STREAMING_BIT: u32 = 1 << 1;
pub(in crate::app) const ART_OVERLAY_QUEUE_BIT: u32 = 1 << 2;
pub(in crate::app) const ART_OVERLAY_HELP_BIT: u32 = 1 << 3;
pub(in crate::app) const ART_OVERLAY_ABOUT_BIT: u32 = 1 << 4;
pub(in crate::app) const ART_OVERLAY_WHY_AI_BIT: u32 = 1 << 5;
pub(in crate::app) const ART_OVERLAY_KEY_CONFLICT_BIT: u32 = 1 << 6;
pub(in crate::app) const ART_OVERLAY_RADIO_CONFIRM_BIT: u32 = 1 << 7;
pub(in crate::app) const ART_OVERLAY_SETTINGS_CONFIRM_BIT: u32 = 1 << 8;
pub(in crate::app) const ART_OVERLAY_LIBRARY_CONFIRM_BIT: u32 = 1 << 9;
pub(in crate::app) const ART_OVERLAY_NOT_PLAYER_BIT: u32 = 1 << 10;
pub(in crate::app) const ART_OVERLAY_MOUSE_HELP_BIT: u32 = 1 << 11;
pub(in crate::app) const ART_OVERLAY_CREATE_PLAYLIST_BIT: u32 = 1 << 12;
pub(in crate::app) const ART_OVERLAY_DELETE_PLAYLIST_BIT: u32 = 1 << 13;
pub(in crate::app) const ART_OVERLAY_PLAYLIST_PICKER_BIT: u32 = 1 << 14;
pub(in crate::app) const ART_OVERLAY_SEARCH_FILTER_BIT: u32 = 1 << 15;
pub(in crate::app) const ART_OVERLAY_CONTEXT_MENU_BIT: u32 = 1 << 16;
pub(in crate::app) const ART_OVERLAY_TOOL_SETUP_BIT: u32 = 1 << 17;
// Bit 18 is reserved for the search-source popup in `fx_popup_mask`.
pub(in crate::app) const ART_OVERLAY_BEGINNER_BIT: u32 = 1 << 19;
pub(in crate::app) const ART_OVERLAY_AUDIO_OUTPUT_BIT: u32 = 1 << 20;
pub(in crate::app) const ART_OVERLAY_STATION_CARD_BIT: u32 = 1 << 21;
pub(in crate::app) const ART_OVERLAY_LISTENING_BIT: u32 = 1 << 22;
pub(in crate::app) const ART_OVERLAY_COMMAND_PALETTE_BIT: u32 = 1 << 23;

#[cfg(test)]
pub(in crate::app) const ART_OVERLAY_BITS: &[(&str, u32)] = &[
    ("eq", ART_OVERLAY_EQ_BIT),
    ("streaming", ART_OVERLAY_STREAMING_BIT),
    ("queue", ART_OVERLAY_QUEUE_BIT),
    ("help", ART_OVERLAY_HELP_BIT),
    ("about", ART_OVERLAY_ABOUT_BIT),
    ("why_ai", ART_OVERLAY_WHY_AI_BIT),
    ("key_conflict", ART_OVERLAY_KEY_CONFLICT_BIT),
    ("radio_confirm", ART_OVERLAY_RADIO_CONFIRM_BIT),
    ("settings_confirm", ART_OVERLAY_SETTINGS_CONFIRM_BIT),
    ("library_confirm", ART_OVERLAY_LIBRARY_CONFIRM_BIT),
    ("not_player", ART_OVERLAY_NOT_PLAYER_BIT),
    ("mouse_help", ART_OVERLAY_MOUSE_HELP_BIT),
    ("create_playlist", ART_OVERLAY_CREATE_PLAYLIST_BIT),
    ("delete_playlist", ART_OVERLAY_DELETE_PLAYLIST_BIT),
    ("playlist_picker", ART_OVERLAY_PLAYLIST_PICKER_BIT),
    ("search_filter", ART_OVERLAY_SEARCH_FILTER_BIT),
    ("context_menu", ART_OVERLAY_CONTEXT_MENU_BIT),
    ("tool_setup", ART_OVERLAY_TOOL_SETUP_BIT),
    ("beginner", ART_OVERLAY_BEGINNER_BIT),
    ("audio_output", ART_OVERLAY_AUDIO_OUTPUT_BIT),
    ("station_card", ART_OVERLAY_STATION_CARD_BIT),
    ("listening", ART_OVERLAY_LISTENING_BIT),
    ("command_palette", ART_OVERLAY_COMMAND_PALETTE_BIT),
];

const fn flag(on: bool, bit: u32) -> u32 {
    if on { bit } else { 0 }
}

impl App {
    pub fn set_art_resize_tx(&mut self, tx: tokio::sync::mpsc::Sender<ResizeRequest>) {
        self.art.resize_tx = Some(tx);
    }

    pub fn art_active(&self) -> bool {
        !self.radio_dedicated_mode
            && self.config.effective_album_art()
            && self.art.picker.is_some()
            && self.art.protocol.borrow().is_some()
            && !self.zoom_suppresses_native_art()
    }

    fn zoom_suppresses_native_art(&self) -> bool {
        self.zoom.scale() > 1
            && self.native_image_protocol_selected()
            && !self.native_art_zoom_supported()
    }

    fn native_art_zoom_supported(&self) -> bool {
        let protocol = self
            .art
            .picker
            .as_ref()
            .map(|picker| picker.protocol_type());
        matches!(
            (self.zoom.mode(), protocol),
            (
                crate::zoom::ZoomMode::Osc66,
                Some(ratatui_image::picker::ProtocolType::Kitty)
            ) | (
                crate::zoom::ZoomMode::Decdhl,
                Some(ratatui_image::picker::ProtocolType::Sixel)
            )
        )
    }

    // Direct Kitty placements can outlive the protocol object, so check the outer protocol even
    // while hidden or encoding.
    fn zoomed_kitty_direct_placement_may_be_visible(&self) -> bool {
        self.zoom.scale() > 1
            && self.zoom.mode() == crate::zoom::ZoomMode::Osc66
            && self.art.picker.as_ref().is_some_and(|picker| {
                picker.protocol_type() == ratatui_image::picker::ProtocolType::Kitty
            })
            && self.art.protocol.borrow().is_some()
    }

    pub(crate) fn art_render_scale(&self) -> ratatui_image::RenderScale {
        if self.zoom.scale() <= 1 || !self.native_image_protocol_selected() {
            return ratatui_image::RenderScale::Normal;
        }

        match (
            self.zoom.mode(),
            self.art
                .picker
                .as_ref()
                .map(|picker| picker.protocol_type()),
        ) {
            (crate::zoom::ZoomMode::Osc66, Some(ratatui_image::picker::ProtocolType::Kitty)) => {
                ratatui_image::RenderScale::Uniform {
                    factor: u16::from(self.zoom.scale()),
                    double_width_lines: false,
                }
            }
            (crate::zoom::ZoomMode::Decdhl, Some(ratatui_image::picker::ProtocolType::Sixel)) => {
                ratatui_image::RenderScale::Uniform {
                    factor: 2,
                    double_width_lines: true,
                }
            }
            _ => ratatui_image::RenderScale::Normal,
        }
    }

    fn native_image_protocol_selected(&self) -> bool {
        !self.retro_mode()
            && self.art.picker.as_ref().is_some_and(|picker| {
                picker.protocol_type() != ratatui_image::picker::ProtocolType::Halfblocks
            })
    }

    pub fn art_source_image(&self) -> Option<(&str, &DynamicImage)> {
        match (self.art.video_id.as_deref(), self.art.source.as_ref()) {
            (Some(id), Some(img)) => Some((id, img.as_ref())),
            _ => None,
        }
    }

    pub(in crate::app) fn native_art_active(&self) -> bool {
        self.art_active() && self.native_image_protocol_selected()
    }

    fn native_about_icon_touched(&self, previous: u32, next: u32) -> bool {
        ((previous | next) & ART_OVERLAY_ABOUT_BIT) != 0 && self.native_image_protocol_selected()
    }

    pub fn animation_active(&self) -> bool {
        let a = self.animations();
        let player_running = matches!(self.mode, Mode::Player)
            && !self.playback.paused
            && self.queue.current().is_some();
        let radio_art_running = player_running
            && self.radio_dedicated_mode
            && self.config.effective_album_art()
            && a.master
            && !self.radio_mode.atlas.open;
        let player_effect_running = player_running && self.player_animation_config_active(a);
        let running = player_effect_running
            || radio_art_running
            || self.atlas_motion_active()
            || self.ai_mascot_active()
            || self.fx_active()
            || self.ambient_animation_running()
            || self.bridges.marquee_ran.get();
        running && (!a.pause_unfocused || self.focused)
    }

    fn player_animation_config_active(&self, a: crate::config::AnimationsConfig) -> bool {
        a.master
            && (a.title
                || a.heart
                || a.seekbar
                || a.spinner
                || a.eq_bars
                || a.controls
                || a.border
                || a.time_glow
                || a.progress_sparkle
                || a.border_chase
                || self.bridges.canvas_active.get())
    }

    pub fn fx_active(&self) -> bool {
        self.animations().master && self.anim.anim_frame < self.fx.until
    }

    fn ambient_animation_running(&self) -> bool {
        let a = self.animations();
        if !a.master {
            return false;
        }
        if a.about_fx && self.overlays.about_visible {
            return true;
        }
        if a.caret && self.text_input_caret_visible() {
            return true;
        }
        if a.selection && (self.playlist_picker.is_some() || self.dropdowns.search_source_open) {
            return true;
        }
        match self.mode {
            Mode::Player => {
                let playing = !self.playback.paused && self.queue.current().is_some();
                let downloading = self.queue.current().is_some_and(|song| {
                    matches!(
                        self.downloads.active.get(&song.video_id),
                        Some(DownloadState::Running(_))
                    )
                });
                (playing
                    && a.selection
                    && (self.queue_popup.open
                        || self.dropdowns.eq_open
                        || self.dropdowns.streaming_open))
                    || (playing && a.lyrics && self.lyrics.visible)
                    || (playing
                        && a.activity
                        && ((self.lyrics.visible && self.lyrics.loading) || downloading))
            }
            Mode::Search => {
                (a.activity && self.search.searching)
                    || (a.selection
                        && self.search.focus == SearchFocus::Results
                        && !self.search.results.is_empty())
            }
            Mode::Library => a.selection,
            Mode::Settings => false,
            Mode::Ai => {
                (a.activity && self.ai.thinking)
                    || (a.selection
                        && self.ai.focus == AiFocus::Suggestions
                        && !self.ai.suggestions.is_empty())
            }
            Mode::Artist => {
                a.selection
                    && self
                        .search
                        .artist
                        .as_ref()
                        .is_some_and(|st| !st.section_rows().is_empty())
            }
        }
    }

    pub fn text_input_caret_visible(&self) -> bool {
        self.in_text_entry()
    }

    pub fn animation_tick_fps(&self) -> u16 {
        self.config.animations.effective_fps()
    }

    pub fn animation_draw_fps(&self) -> u16 {
        let fps = self.animation_tick_fps();
        let a = self.animations();
        if self.fx_active() {
            return fps;
        }
        let player_running = matches!(self.mode, Mode::Player)
            && !self.playback.paused
            && self.queue.current().is_some();
        if player_running && a.master && self.bridges.canvas_heavy_active.get() {
            return fps.min(20);
        }
        if self.atlas_motion_active() {
            return fps.min(20);
        }
        if player_running
            && (self.player_animation_config_active(a)
                || (self.radio_dedicated_mode
                    && self.config.effective_album_art()
                    && a.master
                    && !self.radio_mode.atlas.open))
        {
            return fps;
        }
        if self.ambient_animation_running() {
            return fps.min(12);
        }
        if self.ai_mascot_active() {
            return fps.min(
                crate::ui::mascot::generated::momoring::LADDER[0]
                    .1
                    .fps
                    .max(1),
            );
        }
        if self.bridges.marquee_ran.get() {
            // Marquee advances one column every 6 ticks.
            return (fps / 6).max(1);
        }
        fps
    }

    pub fn reset_animation_cadence(&mut self) {
        self.anim.anim_draw_credit = 0;
        self.anim.anim_last_draw_fps = 0;
    }

    pub(in crate::app) fn advance_animation(&mut self) {
        self.anim.anim_frame = self.anim.anim_frame.wrapping_add(1);

        let tick_fps = self.animation_tick_fps().max(1);
        let draw_fps = self.animation_draw_fps().clamp(1, tick_fps);
        if self.anim.anim_last_draw_fps != draw_fps {
            self.anim.anim_last_draw_fps = draw_fps;
            self.anim.anim_draw_credit = 0;
        }
        if draw_fps >= tick_fps {
            self.dirty = true;
            return;
        }

        self.anim.anim_draw_credit = self.anim.anim_draw_credit.saturating_add(draw_fps);
        if self.anim.anim_draw_credit >= tick_fps {
            self.anim.anim_draw_credit -= tick_fps;
            self.dirty = true;
        }
    }

    pub fn anim_ms_frames(&self, ms: u64) -> u64 {
        (u64::from(self.animation_tick_fps()) * ms)
            .div_ceil(1000)
            .max(1)
    }

    fn fx_arm(&mut self, ms: u64) -> u64 {
        let start = self.anim.anim_frame;
        self.fx.until = self.fx.until.max(start + self.anim_ms_frames(ms) + 1);
        self.dirty = true;
        start
    }

    fn fx_popup_mask(&self) -> u32 {
        (self.art_overlay_mask() & !ART_OVERLAY_NOT_PLAYER_BIT)
            | ((self.overlays.spotify_picker.is_some() as u32) << 17)
            | ((self.dropdowns.search_source_open as u32) << 18)
    }

    pub(in crate::app) fn detect_fx(&mut self, status_changed: bool, seeked: bool) {
        use crate::ui::anim::fx_window as w;
        let a = self.animations();
        let on = |flag: bool| a.master && flag;

        let current_id = self.queue.current().map(|s| s.video_id.as_str());
        let track_changed = current_id != self.fx.last_track_id.as_deref();
        if track_changed {
            self.fx.last_track_id = current_id.map(ToOwned::to_owned);
            self.fx.last_lyric_index = None;
            if on(a.track_intro) && self.fx.last_track_id.is_some() {
                self.fx.track_intro = Some(self.fx_arm(w::TRACK_INTRO_MS));
            }
        }

        let liked_now = self
            .queue
            .current()
            .is_some_and(|s| self.library.is_favorite(&s.video_id));
        if liked_now != self.fx.last_liked {
            self.fx.last_liked = liked_now;
            if liked_now && !track_changed && on(a.like_burst) {
                self.fx.like = Some(self.fx_arm(w::LIKE_MS));
            }
        }

        if self.playback.volume != self.fx.last_volume {
            self.fx.last_volume = self.playback.volume;
            if on(a.volume_flash) {
                self.fx.volume = Some(self.fx_arm(w::VOLUME_MS));
            }
        }

        if seeked && on(a.seek_flash) {
            self.fx.seek = Some(self.fx_arm(w::SEEK_MS));
        }

        // Loader flips paused while time_pos is None; gate on time_pos to fire only on user toggles.
        if self.playback.paused != self.fx.last_paused {
            self.fx.last_paused = self.playback.paused;
            if on(a.pause_flash)
                && !track_changed
                && self.queue.current().is_some()
                && self.playback.time_pos().is_some()
            {
                self.fx.pause = Some(self.fx_arm(w::PAUSE_MS));
            }
        }

        let shake = on(a.error_shake) && matches!(self.status.kind, crate::app::StatusKind::Error);
        if status_changed && !self.status.text.is_empty() && (on(a.toast) || shake) {
            let cols = unicode_width::UnicodeWidthStr::width(self.status.text.as_str());
            self.fx.toast = Some(self.fx_arm(w::toast_ms(cols)));
        }

        if self.mode != self.fx.last_mode {
            self.fx.last_mode = self.mode;
            if on(a.tabs) {
                self.fx.switch = Some((self.fx_arm(w::SWITCH_MS), self.mode));
            }
            if on(a.stagger) {
                self.fx.list = Some((self.fx_arm(w::LIST_MS), self.mode));
            }
            if self.mode == Mode::Player
                && on(a.track_intro)
                && self.queue.current().is_some()
                && !track_changed
            {
                self.fx.track_intro = Some(self.fx_arm(w::TRACK_INTRO_MS));
            }
        }

        if self.library_ui.tab != self.fx.last_library_tab {
            self.fx.last_library_tab = self.library_ui.tab;
            if on(a.tabs) {
                self.fx.tabbar = Some(self.fx_arm(w::SWITCH_MS));
            }
            if on(a.stagger) {
                self.fx.list = Some((self.fx_arm(w::LIST_MS), Mode::Library));
            }
        }
        if self.library_ui.open_playlist != self.fx.last_open_playlist {
            self.fx.last_open_playlist = self.library_ui.open_playlist.clone();
            if on(a.stagger) {
                self.fx.list = Some((self.fx_arm(w::LIST_MS), Mode::Library));
            }
        }
        let settings_tab = self.settings.as_ref().map(|s| s.tab);
        if settings_tab != self.fx.last_settings_tab {
            let switched_within = settings_tab.is_some() && self.fx.last_settings_tab.is_some();
            self.fx.last_settings_tab = settings_tab;
            if switched_within {
                if on(a.tabs) {
                    self.fx.tabbar = Some(self.fx_arm(w::SWITCH_MS));
                }
                if on(a.stagger) {
                    self.fx.list = Some((self.fx_arm(w::LIST_MS), Mode::Settings));
                }
            }
        }

        if self.search.searching != self.fx.last_searching {
            let finished = self.fx.last_searching && !self.search.searching;
            self.fx.last_searching = self.search.searching;
            if finished && on(a.stagger) {
                self.fx.list = Some((self.fx_arm(w::LIST_MS), Mode::Search));
            }
        }

        let popup_mask = self.fx_popup_mask();
        let newly_opened = popup_mask & !self.fx.last_popup_mask;
        self.fx.last_popup_mask = popup_mask;
        if newly_opened != 0 && on(a.popup_fade) {
            self.fx.popup = Some(self.fx_arm(w::POPUP_MS));
        }

        self.detect_lyrics_fx_when(on(a.lyrics));
    }

    pub(in crate::app) fn detect_lyrics_fx(&mut self) {
        let a = self.animations();
        self.detect_lyrics_fx_when(a.master && a.lyrics);
    }

    fn detect_lyrics_fx_when(&mut self, enabled: bool) {
        use crate::ui::anim::fx_window as w;

        if matches!(self.mode, Mode::Player) && self.lyrics.visible && enabled {
            let idx = self.current_loaded_lyrics().and(self.lyrics.active_index);
            if idx != self.fx.last_lyric_index {
                self.fx.last_lyric_index = idx;
                if idx.is_some() {
                    self.fx.lyric = Some(self.fx_arm(w::LYRIC_MS));
                }
            }
        }
    }

    pub fn synchronized_draw_active(&self) -> bool {
        self.art_active()
            || (matches!(self.mode, Mode::Player) && self.bridges.canvas_heavy_active.get())
    }

    pub fn ai_mascot_active(&self) -> bool {
        matches!(self.mode, Mode::Ai)
            && self.ai.messages.is_empty()
            && !self.playback.paused
            && self.queue.current().is_some()
            && self.animations().master
    }

    /// Resolved copy for rendering; persist `self.config` instead to preserve Radio inheritance.
    pub fn animations(&self) -> crate::config::AnimationsConfig {
        self.config.animations.effective(self.radio_dedicated_mode)
    }

    pub fn anim_frame(&self) -> u64 {
        self.anim.anim_frame
    }

    pub(in crate::app) fn toggle_animations(&mut self) -> Vec<Cmd> {
        let on = !self.animations().master;
        if self.radio_dedicated_mode {
            self.config.animations.radio_master = Some(on);
        } else {
            self.config.animations.master = on;
        }
        if !on {
            self.fx.cancel();
        }
        // Mirror into the open Settings draft so closing Settings does not revert the toggle.
        let radio = self.radio_dedicated_mode;
        if let Some(s) = self.settings.as_mut() {
            if radio {
                s.draft.animations.radio_master = Some(on);
            } else {
                s.draft.animations.master = on;
            }
        }
        self.status.kind = StatusKind::Info;
        self.status.text = format!(
            "{}: {}",
            if radio {
                t!(
                    "Animations (Radio)",
                    "애니메이션(라디오)",
                    "アニメーション(ラジオ)"
                )
            } else {
                t!("Animations", "애니메이션", "アニメーション")
            },
            if on { "✓" } else { "✗" }
        );
        self.dirty = true;
        vec![Cmd::Persist(PersistCmd::Config(Box::new(
            self.config.clone(),
        )))]
    }

    pub fn art_overlay_mask(&self) -> u32 {
        flag(self.dropdowns.eq_open, ART_OVERLAY_EQ_BIT)
            | flag(self.dropdowns.streaming_open, ART_OVERLAY_STREAMING_BIT)
            | flag(self.queue_popup.open, ART_OVERLAY_QUEUE_BIT)
            | flag(self.overlays.help_visible, ART_OVERLAY_HELP_BIT)
            | flag(self.overlays.about_visible, ART_OVERLAY_ABOUT_BIT)
            | flag(
                self.overlays.why_gem_video_id.is_some(),
                ART_OVERLAY_WHY_AI_BIT,
            )
            | flag(
                self.overlays.key_conflict.is_some(),
                ART_OVERLAY_KEY_CONFLICT_BIT,
            )
            | flag(
                self.radio_mode.pending_radio_mode_confirm.is_some(),
                ART_OVERLAY_RADIO_CONFIRM_BIT,
            )
            | flag(
                self.overlays.pending_settings_confirm.is_some(),
                ART_OVERLAY_SETTINGS_CONFIRM_BIT,
            )
            | flag(
                self.library_ui.confirm_delete.is_some()
                    || self.library_ui.confirm_download.is_some()
                    || self.server.library.playlist_preview.is_some()
                    || self.server.library.playlist_create.is_some()
                    || self.server.library.playlist_recovery.is_some()
                    || self.local_mode.pending_organize_confirm.is_some()
                    || self.local_mode.pending_accept_all_confirm.is_some()
                    || self.local_mode.pending_import_record_delete.is_some()
                    || self.local_mode.find.pending_bulk_confirm.is_some(),
                ART_OVERLAY_LIBRARY_CONFIRM_BIT,
            )
            | flag(
                !matches!(self.mode, Mode::Player),
                ART_OVERLAY_NOT_PLAYER_BIT,
            )
            | flag(self.overlays.mouse_help_visible, ART_OVERLAY_MOUSE_HELP_BIT)
            | flag(
                self.library_ui.create_input.is_some(),
                ART_OVERLAY_CREATE_PLAYLIST_BIT,
            )
            | flag(
                self.library_ui.confirm_playlist_delete.is_some(),
                ART_OVERLAY_DELETE_PLAYLIST_BIT,
            )
            | flag(
                self.playlist_picker.is_some(),
                ART_OVERLAY_PLAYLIST_PICKER_BIT,
            )
            | flag(
                self.search_filter.open || self.local_mode.find.refine_popup.open,
                ART_OVERLAY_SEARCH_FILTER_BIT,
            )
            | flag(
                self.overlays.context_menu.is_some(),
                ART_OVERLAY_CONTEXT_MENU_BIT,
            )
            | flag(self.tool_setup.is_some(), ART_OVERLAY_TOOL_SETUP_BIT)
            | flag(self.onboarding.visible(), ART_OVERLAY_BEGINNER_BIT)
            | flag(
                self.overlays.audio_output_picker.is_some(),
                ART_OVERLAY_AUDIO_OUTPUT_BIT,
            )
            | flag(
                self.overlays.station_card.is_some(),
                ART_OVERLAY_STATION_CARD_BIT,
            )
            | flag(self.overlays.listening.is_some(), ART_OVERLAY_LISTENING_BIT)
            | flag(
                self.overlays.command_palette.is_some(),
                ART_OVERLAY_COMMAND_PALETTE_BIT,
            )
    }

    /// Full-clear on overlay transitions because Sixel/Kitty anchor bytes bypass ratatui's diff.
    pub(in crate::app) fn sync_art_overlay_state(&mut self) {
        let next = self.art_overlay_mask();
        if self.art.overlay_mask == next {
            return;
        }
        let previous = self.art.overlay_mask;
        self.art.overlay_mask = next;
        if self.native_art_active() || self.native_about_icon_touched(previous, next) {
            self.request_native_image_clear();
            tracing::debug!(
                previous,
                next,
                "native-image overlay state changed; next frame will clear before draw"
            );
        }
    }

    pub(in crate::app) fn sync_art_geometry(&mut self) {
        let key = (
            self.player_bar_position(),
            self.lyrics.visible,
            self.bridges.ui_tier.get(),
        );
        if self.art.geometry_key == Some(key) {
            return;
        }
        let moved = self.art.geometry_key.is_some();
        self.art.geometry_key = Some(key);
        if moved && self.native_art_active() {
            self.request_native_image_clear();
            tracing::debug!(?key, "art layout geometry changed; next frame will clear");
        }
    }

    pub(in crate::app) fn request_native_image_clear(&mut self) {
        self.art.force_clear_next_frame = true;
        self.dirty = true;
    }

    fn reinforce_overlay_for_art_refresh(&mut self) {
        if self.art.overlay_mask == 0 || !self.native_image_protocol_selected() {
            return;
        }
        self.art.overlay_refresh_clear_frames = self
            .art
            .overlay_refresh_clear_frames
            .max(ART_REFRESH_OVERLAY_CLEAR_FRAMES.saturating_sub(1));
        self.request_native_image_clear();
    }

    pub fn take_clear_before_draw(&mut self) -> bool {
        if std::mem::take(&mut self.art.force_clear_next_frame) {
            return true;
        }
        if self.art.overlay_refresh_clear_frames > 0 {
            self.art.overlay_refresh_clear_frames -= 1;
            return true;
        }
        false
    }

    pub fn clear_before_draw_pending(&self) -> bool {
        self.art.force_clear_next_frame || self.art.overlay_refresh_clear_frames > 0
    }

    pub(in crate::app) fn set_artwork(&mut self, video_id: String, image: Option<DynamicImage>) {
        match (image, self.art.picker.as_ref()) {
            (Some(img), Some(picker)) if self.art.resize_tx.is_some() => {
                let img = Arc::new(img);
                self.art.dims = (img.width(), img.height());
                let tx = self.art.resize_tx.as_ref().expect("checked above").clone();
                *self.art.protocol.borrow_mut() = Some(ThreadProtocol::new(
                    tx,
                    Some(picker.new_resize_protocol_shared(Arc::clone(&img))),
                ));
                self.art.source = Some(img);
                self.art.video_id = Some(video_id);
                self.reinforce_overlay_for_art_refresh();
            }
            _ => self.clear_artwork(),
        }
    }

    pub(in crate::app) fn apply_artwork_resize(&mut self, response: ResizeResponse) {
        let updated = {
            let mut protocol = self.art.protocol.borrow_mut();
            protocol
                .as_mut()
                .is_some_and(|proto| proto.update_resized_protocol(response))
        };
        if updated {
            self.reinforce_overlay_for_art_refresh();
            self.dirty = true;
        }
    }

    pub(in crate::app) fn clear_artwork(&mut self) {
        let had_native_art_under_overlay = self.native_art_active() && self.art.overlay_mask != 0;
        let had_zoomed_kitty_direct_placement = self.zoomed_kitty_direct_placement_may_be_visible();
        *self.art.protocol.borrow_mut() = None;
        self.art.source = None;
        self.art.video_id = None;
        self.art.dims = (0, 0);
        self.art.loading = false;
        if had_native_art_under_overlay {
            self.reinforce_overlay_for_art_refresh();
        }
        if had_zoomed_kitty_direct_placement {
            // Dropping the protocol does not delete Kitty direct placements; clear once.
            self.request_native_image_clear();
        }
    }

    pub(in crate::app) fn artwork_source(&self, song: &Song) -> Option<ArtSource> {
        if self.radio_dedicated_mode
            || !self.config.effective_album_art()
            || self.art.picker.is_none()
        {
            return None;
        }
        if let Some(path) = &song.local_path {
            return Some(ArtSource::Local(path.clone()));
        }
        if let Some(crate::api::PlayableRef::OpenSubsonic {
            item,
            cover_art_id: Some(cover_art_id),
        }) = &song.playable
        {
            return Some(ArtSource::OpenSubsonic {
                item: item.clone(),
                cover_art_id: cover_art_id.clone(),
                quality: self.config.album_art_quality,
            });
        }
        Some(ArtSource::Remote {
            video_id: song.youtube_id()?.to_owned(),
            quality: self.config.album_art_quality,
        })
    }

    pub fn art_fit_rect(&self, area: Rect) -> Rect {
        let (iw, ih) = self.art.dims;
        let Some(font) = self.art.picker.as_ref().map(Picker::font_size) else {
            return area;
        };
        if iw == 0 || ih == 0 || font.width == 0 || font.height == 0 {
            return area;
        }
        let avail_w = f64::from(area.width) * f64::from(font.width);
        let avail_h = f64::from(area.height) * f64::from(font.height);
        let scale = (avail_w / f64::from(iw)).min(avail_h / f64::from(ih));
        let w =
            (((f64::from(iw) * scale) / f64::from(font.width)).round() as u16).clamp(1, area.width);
        let h = (((f64::from(ih) * scale) / f64::from(font.height)).round() as u16)
            .clamp(1, area.height);
        Rect {
            x: area.x + (area.width - w) / 2,
            y: area.y + (area.height - h) / 2,
            width: w,
            height: h,
        }
    }
}
