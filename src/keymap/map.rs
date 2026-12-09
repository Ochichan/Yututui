use std::collections::{BTreeMap, HashMap};

use crossterm::event::{KeyCode, KeyModifiers};

use super::compat;
use super::defaults::default_chord;
use super::metadata::all_contexts;
use super::{Action, Chord, KeyContext, chord_to_config, default_bindings, parse_chord};

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Conflict {
    pub ctx: KeyContext,
    pub existing: Action,
    pub chord: Chord,
}

pub const PRE_GLOBAL_CONTEXTS: &[KeyContext] = &[
    KeyContext::LocalDeck,
    KeyContext::Station,
    KeyContext::StationCard,
    KeyContext::Listening,
];

#[derive(Debug, Clone)]
pub struct KeyMap {
    bindings: HashMap<(KeyContext, Chord), Action>,
    labels: HashMap<(KeyContext, Action), Chord>,
}

impl Default for KeyMap {
    fn default() -> Self {
        Self::from_overrides(&BTreeMap::new())
    }
}

impl KeyMap {
    fn from_labels(labels: HashMap<(KeyContext, Action), Chord>) -> Self {
        let mut bindings = HashMap::with_capacity(labels.len());
        for (&(ctx, action), &chord) in &labels {
            bindings.insert((ctx, chord), action);
        }
        KeyMap { bindings, labels }
    }

    pub fn from_overrides(overrides: &BTreeMap<String, String>) -> Self {
        let mut labels: HashMap<(KeyContext, Action), Chord> = default_bindings()
            .into_iter()
            .map(|(c, a, ch)| ((c, a), ch))
            .collect();
        for (key, val) in overrides {
            let Some((ctx_id, action_id)) = key.split_once('.') else {
                tracing::warn!(key, "ignoring malformed keybinding override");
                continue;
            };
            let Some(mut ctx) = KeyContext::from_id(ctx_id) else {
                tracing::warn!(key, value = val, "ignoring unknown keybinding override");
                continue;
            };
            let Some(action) = Action::from_id(action_id) else {
                if !(ctx_id == "settings" && action_id == "settings_save") {
                    tracing::warn!(key, value = val, "ignoring unknown keybinding override");
                }
                continue;
            };
            if val.is_empty() {
                // Empty string marks an explicit unbind.
                labels.remove(&(ctx, action));
                continue;
            }
            let Some(chord) = parse_chord(val) else {
                tracing::warn!(key, value = val, "ignoring unknown keybinding override");
                continue;
            };
            if ctx == KeyContext::Global && action == Action::ToggleRadioMode {
                ctx = KeyContext::Player;
            }
            labels.insert((ctx, action), chord);
        }
        compat::preserve_legacy_lyrics_delay_overrides(overrides, &mut labels);
        compat::preserve_legacy_shuffle_override(overrides, &mut labels);
        compat::preserve_legacy_text_edit_overrides(overrides, &mut labels);
        // Unlisted compatibility alias: Player `OpenSearch` also focuses Search input from results.
        if !overrides.contains_key("search_results.focus_input")
            && let Some(&chord) = labels.get(&(KeyContext::Player, Action::OpenSearch))
        {
            let candidate = Self::from_labels(labels.clone());
            if let Some(conflict) =
                candidate.conflict(KeyContext::SearchResults, Action::FocusInput, chord)
            {
                tracing::warn!(
                    chord = %chord_to_config(chord),
                    conflict_ctx = ?conflict.ctx,
                    conflict_action = ?conflict.existing,
                    "not mirroring player.open_search to search_results.focus_input"
                );
            } else {
                labels.insert((KeyContext::SearchResults, Action::FocusInput), chord);
            }
        }
        Self::from_labels(labels)
    }

    pub fn from_config(cfg: &crate::config::Config) -> Self {
        Self::from_overrides(&cfg.keybindings)
    }

    pub fn action(&self, ctx: KeyContext, chord: Chord) -> Option<Action> {
        self.bindings
            .get(&(ctx, chord))
            .or_else(|| self.bindings.get(&(KeyContext::Common, chord)))
            .copied()
    }

    pub fn context_action(&self, ctx: KeyContext, chord: Chord) -> Option<Action> {
        self.bindings.get(&(ctx, chord)).copied()
    }

    pub fn binds_beyond_delete_char(&self, chord: Chord) -> bool {
        self.bindings.iter().any(|(&(ctx, bound), &action)| {
            bound == chord && !(ctx == KeyContext::Common && action == Action::DeleteChar)
        })
    }

    pub fn global_action(&self, chord: Chord) -> Option<Action> {
        self.bindings.get(&(KeyContext::Global, chord)).copied()
    }

    /// Consulted before focused text editors accept input, bypassing screen-specific bindings.
    pub fn text_edit_action(&self, chord: Chord) -> Option<Action> {
        self.bindings
            .get(&(KeyContext::Common, chord))
            .copied()
            .filter(|action| {
                matches!(
                    action,
                    Action::DeleteChar
                        | Action::DeleteWord
                        | Action::MoveCursorLeft
                        | Action::MoveCursorRight
                        | Action::MoveCursorWordLeft
                        | Action::MoveCursorWordRight
                )
            })
    }

    /// Plain terminals encode Ctrl+Backspace and `^H` identically; treat `^H` as DeleteWord only
    /// while DeleteWord keeps its default chord and no Common/Global binding claims `^H`.
    pub fn legacy_ctrl_backspace_fallback_active(&self) -> bool {
        let ctrl_backspace = Chord::new(KeyCode::Backspace, KeyModifiers::CONTROL);
        let ctrl_h = Chord::new(KeyCode::Char('h'), KeyModifiers::CONTROL);

        self.chord(KeyContext::Common, Action::DeleteWord) == Some(ctrl_backspace)
            && self.context_action(KeyContext::Common, ctrl_backspace) == Some(Action::DeleteWord)
            && self.context_action(KeyContext::Common, ctrl_h).is_none()
            && matches!(self.global_action(ctrl_h), None | Some(Action::Home))
    }

    pub fn write_label_for_display(
        &self,
        ctx: KeyContext,
        action: Action,
        retro: bool,
        out: &mut impl std::fmt::Write,
    ) {
        let chord = self
            .labels
            .get(&(ctx, action))
            .or_else(|| self.labels.get(&(KeyContext::Common, action)))
            .or_else(|| self.labels.get(&(KeyContext::Global, action)))
            .copied();
        match chord {
            Some(chord) => super::display::write_chord_for_display(chord, retro, out),
            None => {
                let _ = out.write_str("?");
            }
        }
    }

    pub fn label_for_display(&self, ctx: KeyContext, action: Action, retro: bool) -> String {
        let mut s = String::with_capacity(8);
        self.write_label_for_display(ctx, action, retro, &mut s);
        s
    }

    pub fn chord(&self, ctx: KeyContext, action: Action) -> Option<Chord> {
        self.labels.get(&(ctx, action)).copied()
    }

    /// `Global` conflicts with every context; local contexts may shadow `Common`.
    fn conflict(&self, ctx: KeyContext, action: Action, chord: Chord) -> Option<Conflict> {
        if ctx == KeyContext::Global {
            return self.conflict_in_contexts(
                all_contexts().filter(|c| !PRE_GLOBAL_CONTEXTS.contains(c)),
                action,
                chord,
            );
        }
        if PRE_GLOBAL_CONTEXTS.contains(&ctx) {
            return self.conflict_in_context(ctx, action, chord);
        }

        self.conflict_in_context(ctx, action, chord)
            .or_else(|| self.conflict_in_context(KeyContext::Global, action, chord))
    }

    fn conflict_in_context(
        &self,
        ctx: KeyContext,
        action: Action,
        chord: Chord,
    ) -> Option<Conflict> {
        let existing = self.bindings.get(&(ctx, chord)).copied()?;
        if existing == action {
            return None;
        }
        Some(Conflict {
            ctx,
            existing,
            chord,
        })
    }

    fn conflict_in_contexts(
        &self,
        contexts: impl IntoIterator<Item = KeyContext>,
        action: Action,
        chord: Chord,
    ) -> Option<Conflict> {
        contexts
            .into_iter()
            .find_map(|ctx| self.conflict_in_context(ctx, action, chord))
    }

    pub fn rebind(
        &mut self,
        ctx: KeyContext,
        action: Action,
        chord: Chord,
    ) -> Result<(), Conflict> {
        for (target_ctx, target_action) in
            std::iter::once((ctx, action)).chain(linked_rebinds(ctx, action).iter().copied())
        {
            if let Some(conflict) = self.conflict(target_ctx, target_action, chord) {
                return Err(conflict);
            }
        }
        for (target_ctx, target_action) in
            std::iter::once((ctx, action)).chain(linked_rebinds(ctx, action).iter().copied())
        {
            if let Some(old) = self.labels.get(&(target_ctx, target_action)).copied() {
                self.bindings.remove(&(target_ctx, old));
            }
            self.bindings.insert((target_ctx, chord), target_action);
            self.labels.insert((target_ctx, target_action), chord);
        }
        Ok(())
    }

    pub fn reset(&mut self, ctx: KeyContext, action: Action) -> Result<(), Conflict> {
        match default_chord(ctx, action) {
            Some(def) => self.rebind(ctx, action, def),
            None => Ok(()),
        }
    }

    pub fn to_overrides(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for (ctx, action, def) in default_bindings() {
            match self.labels.get(&(ctx, action)).copied() {
                None => {
                    out.insert(format!("{}.{}", ctx.id(), action.id()), String::new());
                }
                Some(cur) if cur != def => {
                    out.insert(
                        format!("{}.{}", ctx.id(), action.id()),
                        chord_to_config(cur),
                    );
                }
                Some(_) => {}
            }
        }
        out
    }

    pub fn unbind(&mut self, ctx: KeyContext, action: Action) {
        if let Some(old) = self.labels.remove(&(ctx, action)) {
            self.bindings.remove(&(ctx, old));
        }
    }

    pub fn wire_bindings(&self) -> BTreeMap<String, String> {
        let mut out = BTreeMap::new();
        for (ctx, action, _) in default_bindings() {
            let chord = self
                .labels
                .get(&(ctx, action))
                .map(|chord| chord_to_config(*chord))
                .unwrap_or_default();
            out.insert(format!("{}.{}", ctx.id(), action.id()), chord);
        }
        out
    }
}

fn linked_rebinds(ctx: KeyContext, action: Action) -> &'static [(KeyContext, Action)] {
    match (ctx, action) {
        (KeyContext::Player, Action::OpenSearch) => {
            &[(KeyContext::SearchResults, Action::FocusInput)]
        }
        (KeyContext::SearchInput, Action::FocusPrev) => {
            &[(KeyContext::SearchResults, Action::FocusPrev)]
        }
        (KeyContext::SearchResults, Action::FocusPrev) => {
            &[(KeyContext::SearchInput, Action::FocusPrev)]
        }
        (KeyContext::SearchInput, Action::ToggleSearchSourceMenu) => {
            &[(KeyContext::SearchResults, Action::ToggleSearchSourceMenu)]
        }
        (KeyContext::SearchResults, Action::ToggleSearchSourceMenu) => {
            &[(KeyContext::SearchInput, Action::ToggleSearchSourceMenu)]
        }
        (KeyContext::SearchInput, Action::ToggleSearchKind) => {
            &[(KeyContext::SearchResults, Action::ToggleSearchKind)]
        }
        (KeyContext::SearchResults, Action::ToggleSearchKind) => {
            &[(KeyContext::SearchInput, Action::ToggleSearchKind)]
        }
        _ => &[],
    }
}
