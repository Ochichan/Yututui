use serde_json::{Value, json};

pub enum MpvIncoming {
    PropertyChange {
        id: Option<u64>,
        name: String,
        value: Value,
    },
    StartFile {
        playlist_entry_id: Option<u64>,
    },
    FileLoaded {
        playlist_entry_id: Option<u64>,
    },
    EndFile {
        reason: String,
        file_error: Option<String>,
        playlist_entry_id: Option<u64>,
        playlist_insert_id: Option<u64>,
        playlist_insert_num_entries: Option<u64>,
    },
    /// Explicit `--idle` event; unlike `idle-active`, cannot collapse across a fast failed load.
    Idle,
    PlaybackRestart,
    ClientMessage {
        args: Vec<String>,
    },
    CommandReply {
        request_id: u64,
        error: String,
        data: Option<Value>,
    },
    Other,
}

pub fn parse_line(line: &str) -> Option<MpvIncoming> {
    let mut v: Value = serde_json::from_slice(line.trim().as_bytes()).ok()?;
    let event = v.get("event").and_then(Value::as_str).map(str::to_owned);
    match event.as_deref() {
        Some("property-change") => {
            let id = v.get("id").and_then(Value::as_u64);
            let name = v.get("name")?.as_str()?.to_owned();
            let value = v
                .as_object_mut()
                .and_then(|object| object.remove("data"))
                .unwrap_or(Value::Null);
            Some(MpvIncoming::PropertyChange { id, name, value })
        }
        Some("start-file") => Some(MpvIncoming::StartFile {
            playlist_entry_id: v.get("playlist_entry_id").and_then(Value::as_u64),
        }),
        Some("file-loaded") => Some(MpvIncoming::FileLoaded {
            playlist_entry_id: v.get("playlist_entry_id").and_then(Value::as_u64),
        }),
        Some("end-file") => {
            let reason = v
                .get("reason")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_owned();
            let file_error = v
                .get("file_error")
                .and_then(Value::as_str)
                .map(str::to_owned);
            Some(MpvIncoming::EndFile {
                reason,
                file_error,
                playlist_entry_id: v.get("playlist_entry_id").and_then(Value::as_u64),
                playlist_insert_id: v.get("playlist_insert_id").and_then(Value::as_u64),
                playlist_insert_num_entries: v
                    .get("playlist_insert_num_entries")
                    .and_then(Value::as_u64),
            })
        }
        Some("idle") => Some(MpvIncoming::Idle),
        Some("playback-restart") => Some(MpvIncoming::PlaybackRestart),
        Some("client-message") => {
            let args = v
                .get("args")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::to_owned)
                        .collect()
                })
                .unwrap_or_default();
            Some(MpvIncoming::ClientMessage { args })
        }
        _ => {
            if v.get("event").is_none()
                && let Some(request_id) = v.get("request_id").and_then(Value::as_u64)
            {
                let error = v
                    .get("error")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_owned();
                // Move data out instead of cloning large demuxer-cache-state payloads.
                let data = v.as_object_mut().and_then(|object| object.remove("data"));
                Some(MpvIncoming::CommandReply {
                    request_id,
                    error,
                    data,
                })
            } else {
                Some(MpvIncoming::Other)
            }
        }
    }
}

pub fn cmd_keybind(key: &str, command: &str, request_id: u64) -> String {
    json!({ "command": ["keybind", key, command], "request_id": request_id }).to_string()
}

pub fn cmd_loadfile(url: &str, mode: &str, request_id: u64) -> String {
    json!({ "command": ["loadfile", url, mode], "request_id": request_id }).to_string()
}

pub fn cmd_stop(request_id: u64) -> String {
    json!({ "command": ["stop"], "request_id": request_id }).to_string()
}

pub fn cmd_observe(id: u64, name: &str) -> String {
    json!({ "command": ["observe_property", id, name], "request_id": id }).to_string()
}

pub fn cmd_get_property(name: &str, request_id: u64) -> String {
    json!({ "command": ["get_property", name], "request_id": request_id }).to_string()
}

pub fn cmd_cycle(property: &str, request_id: u64) -> String {
    json!({ "command": ["cycle", property], "request_id": request_id }).to_string()
}

pub fn cmd_seek_relative(seconds: f64, request_id: u64) -> String {
    json!({ "command": ["seek", seconds, "relative"], "request_id": request_id }).to_string()
}

/// Both precisions send `"absolute"` while keeping interactive intent typed for coalescing.
pub fn cmd_seek_absolute(seconds: f64, precision: super::SeekPrecision, request_id: u64) -> String {
    let mode = match precision {
        super::SeekPrecision::InteractiveFast | super::SeekPrecision::Exact => "absolute",
    };
    json!({ "command": ["seek", seconds, mode], "request_id": request_id }).to_string()
}

pub fn cmd_set_volume(volume: i64, request_id: u64) -> String {
    json!({ "command": ["set_property", "volume", volume], "request_id": request_id }).to_string()
}

pub fn cmd_set_property(name: &str, value: &Value, request_id: u64) -> String {
    json!({ "command": ["set_property", name, value], "request_id": request_id }).to_string()
}

/// `label` is the bare filter name without `@`, matching mpv's `af-command` convention.
pub fn cmd_af_command(label: &str, command: &str, arg: &str, request_id: u64) -> String {
    json!({ "command": ["af-command", label, command, arg], "request_id": request_id }).to_string()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn interactive_seek_fails_closed_to_exact_until_accuracy_is_ship_eligible() {
        let s = cmd_seek_absolute(42.5, super::super::SeekPrecision::InteractiveFast, 13);
        let v: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["command"], json!(["seek", 42.5, "absolute"]));
        assert_eq!(v["request_id"], 13);
    }

    #[test]
    fn builds_af_command() {
        let s = cmd_af_command("eq3", "gain", "5", 22);
        let v: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["command"][0], "af-command");
        assert_eq!(v["command"][1], "eq3");
        assert_eq!(v["command"][2], "gain");
        assert_eq!(v["command"][3], "5");
        assert_eq!(v["request_id"], 22);
    }

    #[test]
    fn builds_loadfile() {
        let s = cmd_loadfile("http://x/a.mp3", "replace", 11);
        let v: Value = serde_json::from_str(&s).unwrap();
        assert_eq!(v["command"][0], "loadfile");
        assert_eq!(v["command"][1], "http://x/a.mp3");
        assert_eq!(v["command"][2], "replace");
        assert_eq!(v["request_id"], 11);
    }
}
