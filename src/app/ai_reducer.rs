use super::*;

pub enum AiMsg {
    Thinking(bool),
    Chat(String),
    Error(String),
    PlayTracks(Vec<Song>),
    Enqueue(Vec<Song>),
    Suggestions(Vec<Song>),
    SetAutoplay(bool),
    SetStationProfile {
        query: String,
        explore: Option<String>,
        avoid_artists: Vec<String>,
    },
    CreatePlaylist(String),
    AddToPlaylist {
        playlist: String,
        songs: Vec<Song>,
    },
    PlayPlaylist(String),
    /// Always delivered (empty on failure) to clear the in-flight guard.
    StationPatch {
        down_artists: Vec<String>,
        boost_artists: Vec<String>,
    },
    /// Always delivered (`entries` empty on failure) so `keys` clear the in-flight guard.
    RomanizedTitles {
        request_id: u64,
        keys: Vec<String>,
        entries: Vec<RomanizedResult>,
    },
}

impl From<AiMsg> for Msg {
    fn from(msg: AiMsg) -> Self {
        Msg::Ai(msg)
    }
}

impl App {
    pub(in crate::app) fn enter_ai(&mut self) {
        self.mode = Mode::Ai;
        self.ai.focus = AiFocus::Input;
        self.dropdowns.eq_open = false;
        self.dropdowns.streaming_open = false;
        self.dropdowns.search_source_open = false;
        self.ai.select_all = false;
        self.ai.input_cursor = TextCursor::at_end(&self.ai.input);
        self.status.text.clear();
        self.bridges.ai_transcript_scroll.scroll_to_end();
        self.dirty = true;
    }

    pub(in crate::app) fn cycle_ai_model_from_chat(&mut self) -> Vec<Cmd> {
        let next = self.ai.model.cycled(true);
        self.ai.model = next;
        self.config.gemini_model = next;
        self.status.kind = StatusKind::Info;
        self.status.text = format!("DJ Gem model: {}", next.label());
        self.dirty = true;
        vec![
            Cmd::Persist(PersistCmd::Config(Box::new(self.config.clone()))),
            Cmd::SetAiModel(next),
        ]
    }

    pub(in crate::app) fn on_key_ai(&mut self, k: KeyEvent) -> Vec<Cmd> {
        match self.ai.focus {
            AiFocus::Input => {
                let text_action = self.keymap.text_edit_action(k.into());
                if let Some(action) = text_action {
                    if std::mem::take(&mut self.ai.select_all) {
                        match action {
                            Action::DeleteChar | Action::DeleteWord => {
                                self.ai.input.clear();
                                self.ai.input_cursor = TextCursor::default();
                            }
                            Action::MoveCursorLeft | Action::MoveCursorWordLeft => {
                                self.ai.input_cursor.move_to_start();
                            }
                            Action::MoveCursorRight | Action::MoveCursorWordRight => {
                                self.ai.input_cursor.move_to_end(&self.ai.input);
                            }
                            _ => {}
                        }
                        self.dirty = true;
                    } else if matches!(
                        apply_text_edit_action(
                            action,
                            &mut self.ai.input_cursor,
                            &mut self.ai.input
                        ),
                        Some(
                            TextEditResult::BufferChanged(true) | TextEditResult::CursorMoved(true)
                        )
                    ) {
                        self.dirty = true;
                    }
                    return Vec::new();
                }
                if matches!(
                    self.keymap.action(KeyContext::AiInput, k.into()),
                    Some(Action::SelectAll)
                ) {
                    self.ai.select_all = !self.ai.input.is_empty();
                    self.dirty = true;
                    return Vec::new();
                }
                if std::mem::take(&mut self.ai.select_all) {
                    self.dirty = true;
                    let chord = Chord::from(k);
                    if chord.is_typeable()
                        && let KeyCode::Char(c) = k.code
                    {
                        self.ai.input.clear();
                        self.ai.input_cursor = TextCursor::default();
                        self.ai.input_cursor.insert_char(&mut self.ai.input, c);
                        return Vec::new();
                    }
                }
                let chord = Chord::from(k);
                if chord.is_typeable()
                    && let KeyCode::Char(c) = k.code
                {
                    self.ai.input_cursor.insert_char(&mut self.ai.input, c);
                    self.dirty = true;
                    return Vec::new();
                }
                match self.keymap.action(KeyContext::AiInput, k.into()) {
                    Some(Action::Back) => {
                        self.mode = Mode::Player;
                        self.dirty = true;
                        return Vec::new();
                    }
                    Some(Action::Confirm) => return self.submit_ai_prompt(),
                    Some(Action::MoveDown | Action::FocusNext)
                        if !self.ai.suggestions.is_empty() =>
                    {
                        self.ai.focus = AiFocus::Suggestions;
                        self.dirty = true;
                        return Vec::new();
                    }
                    _ => {}
                }
                Vec::new()
            }
            AiFocus::Suggestions => match self.keymap.action(KeyContext::AiSuggestions, k.into()) {
                Some(Action::Back) => {
                    self.mode = Mode::Player;
                    self.dirty = true;
                    Vec::new()
                }
                Some(Action::MoveUp) => {
                    if self.ai.suggestions_selected == 0 {
                        self.ai.focus = AiFocus::Input;
                    } else {
                        self.ai.suggestions_selected -= 1;
                    }
                    self.dirty = true;
                    Vec::new()
                }
                Some(Action::MoveDown) => {
                    if self.ai.suggestions_selected + 1 < self.ai.suggestions.len() {
                        self.ai.suggestions_selected += 1;
                    }
                    self.dirty = true;
                    Vec::new()
                }
                Some(Action::FocusNext) => {
                    self.ai.focus = AiFocus::Input;
                    self.dirty = true;
                    Vec::new()
                }
                Some(Action::Confirm) => self.play_ai_suggestion(),
                _ => Vec::new(),
            },
        }
    }

    pub(in crate::app) fn submit_ai_prompt(&mut self) -> Vec<Cmd> {
        let prompt = self.ai.input.trim().to_owned();
        if prompt.is_empty() {
            return Vec::new();
        }
        const PROMPT_MAX: usize = 16 * 1024;
        let prompt = if prompt.len() > PROMPT_MAX {
            let end = prompt.floor_char_boundary(PROMPT_MAX);
            prompt[..end].to_owned()
        } else {
            prompt
        };
        self.ai.input.clear();
        self.ai.input_cursor = TextCursor::default();
        self.ai.select_all = false;
        self.push_ai_message(AiRole::User, prompt.clone());
        self.dirty = true;
        if !self.ai.available {
            self.push_ai_message(
                AiRole::Error,
                "No Gemini API key. Add one under Settings > DJ Gem or set GEMINI_API_KEY."
                    .to_owned(),
            );
            return Vec::new();
        }
        if self.ai.thinking {
            return Vec::new();
        }
        self.ai.thinking = true;
        self.bridges.ai_transcript_scroll.scroll_to_end();
        vec![Cmd::AskAi {
            prompt,
            context: Box::new(self.build_ai_context()),
        }]
    }

    pub(in crate::app) fn play_ai_suggestion(&mut self) -> Vec<Cmd> {
        if self.ai.suggestions.is_empty() {
            return Vec::new();
        }
        let start = self
            .ai
            .suggestions_selected
            .min(self.ai.suggestions.len() - 1);
        let requested_songs = self.ai.suggestions.clone();
        let origin = super::why_gem::dj_gem_origin_model();
        let why_gem = super::why_gem::models_for_songs(&requested_songs, &[], &origin);
        self.replace_queue_and_load(
            requested_songs,
            start,
            None,
            QueueReplacementOptions {
                romanize_all: true,
                why_gem: Some(why_gem),
                ..QueueReplacementOptions::default()
            },
        )
    }

    pub(in crate::app) fn push_ai_message(&mut self, role: AiRole, text: String) {
        self.ai.messages.push(AiMessage { role, text });
        if self.ai.messages.len() > AI_HISTORY_MAX {
            let overflow = self.ai.messages.len() - AI_HISTORY_MAX;
            self.ai.messages.drain(0..overflow);
        }
        self.ai.transcript_revision = self.ai.transcript_revision.wrapping_add(1);
        self.bridges.ai_transcript_scroll.scroll_to_end();
    }

    pub(in crate::app) fn build_ai_context(&self) -> AiContext {
        let fmt = |s: &Song| format!("{} — {}", s.title, s.artist);
        let current_radio_station = self
            .queue
            .current()
            .filter(|song| song.is_radio_station())
            .map(|song| self.display_song_label(song));
        let current_radio_now_playing = current_radio_station
            .as_ref()
            .and(self.playback.stream_now_playing.as_ref())
            .map(StreamNowPlaying::label);
        AiContext {
            current_track: self.queue.current().map(fmt),
            current_radio_station,
            current_radio_now_playing,
            queue_upcoming: self.queue.upcoming(10).into_iter().map(fmt).collect(),
            queue_len: self.queue.len(),
            queue_remaining: self.queue.remaining(),
            recent_history: self.library.history.iter().take(5).map(fmt).collect(),
            favorites: self.library.favorites.iter().take(20).map(fmt).collect(),
            playlists: self
                .playlists
                .list()
                .iter()
                .map(|p| PlaylistInfo {
                    id: p.id.clone(),
                    name: p.name.clone(),
                    count: p.songs.len(),
                })
                .collect(),
            search: self.config.effective_search(),
            authenticated: self.authenticated,
            autoplay_streaming: self.autoplay_streaming,
            repeat_on: self.queue.repeat.is_on(),
        }
    }
}
