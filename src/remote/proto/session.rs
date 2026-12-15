//! Protocol v8 duplex sessions (shares the one-shot listener; distinguished by `hello` vs `command`).
//! Invariants: initial snapshots precede Subscribe `Reply`, `Reply` precedes same-turn `Event`, `seq` has no gaps.

use serde::{Deserialize, Serialize};

use super::model_player::{PlayerModel, QueueModel};
use super::{InstanceMode, RemoteCommand, RemoteResponse};

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloRequest {
    pub version: u8,
    pub token: String,
    pub hello: HelloBody,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloBody {
    pub client: String,
    pub min_version: u8,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub queue_deltas: bool,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct HelloAck {
    pub ok: bool,
    pub version: u8,
    pub session_id: u64,
    pub capabilities: Vec<String>,
    pub owner_mode: InstanceMode,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct ClientFrame {
    pub id: u64,
    /// Stable ID for 60 s mutation retention on one owner; ignored for non-commands, and `Status` re-executes.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_id: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub page_id: Option<String>,
    #[serde(flatten)]
    pub op: ClientOp,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
pub enum ClientOp {
    Subscribe { topics: Vec<Topic> },
    Unsubscribe { topics: Vec<Topic> },
    Command(RemoteCommand),
    Ping,
}

#[allow(clippy::large_enum_variant)]
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "frame", rename_all = "snake_case")]
pub enum ServerFrame {
    Reply {
        id: u64,
        resp: RemoteResponse,
    },
    Event {
        seq: u64,
        topic: Topic,
        event: PushEvent,
    },
    Pong {
        id: u64,
    },
    Goodbye {
        reason: String,
    },
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Topic {
    Player,
    Queue,
    Lyrics,
    Settings,
    System,
}

impl Topic {
    /// Exact serde snake_case string used by the session writer to splice event envelopes.
    pub fn wire_str(self) -> &'static str {
        match self {
            Topic::Player => "player",
            Topic::Queue => "queue",
            Topic::Lyrics => "lyrics",
            Topic::Settings => "settings",
            Topic::System => "system",
        }
    }

    pub const ALL: [Topic; 5] = [
        Topic::Player,
        Topic::Queue,
        Topic::Lyrics,
        Topic::Settings,
        Topic::System,
    ];
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub enum PushEvent {
    PlayerSnapshot {
        model: Box<PlayerModel>,
    },
    QueueSnapshot {
        model: QueueModel,
    },
    QueueDelta {
        delta: super::QueueDelta,
    },
    OwnerChanged {
        mode: InstanceMode,
    },
    ShuttingDown,
    SettingsSnapshot {
        model: Box<super::model_settings::SettingsModelV8>,
    },
    LyricsSnapshot {
        video_id: Option<String>,
        lines: Vec<super::model::LyricLineModel>,
    },
}

#[cfg(test)]
mod tests {
    use super::super::model::TrackModel;
    use super::super::model_player::EqModel;
    use super::*;
    use crate::queue::Repeat;
    use crate::search_source::SearchSource;

    #[test]
    fn topic_wire_strings_are_snake_case_and_exhaustive() {
        let expect = ["player", "queue", "lyrics", "settings", "system"];
        for (topic, want) in Topic::ALL.iter().zip(expect) {
            let got = serde_json::to_string(topic).unwrap();
            assert_eq!(got, format!("\"{want}\""));
            assert_eq!(topic.wire_str(), want, "wire_str must match serde");
            let back: Topic = serde_json::from_str(&got).unwrap();
            assert_eq!(back, *topic);
        }
    }

    #[test]
    fn hello_line_is_unambiguous_against_one_shot() {
        let hello = HelloRequest {
            version: 8,
            token: "tok".to_string(),
            hello: HelloBody {
                queue_deltas: false,
                client: "test".to_string(),
                min_version: 8,
            },
        };
        let line = serde_json::to_string(&hello).unwrap();
        assert_eq!(
            line,
            r#"{"version":8,"token":"tok","hello":{"client":"test","min_version":8}}"#
        );
        assert!(
            !serde_json::from_str::<HelloRequest>(&line)
                .unwrap()
                .hello
                .queue_deltas
        );
        assert!(serde_json::from_str::<super::super::RemoteRequest>(&line).is_err());
        let one_shot = r#"{"version":7,"token":"tok","command":{"cmd":"status"}}"#;
        assert!(serde_json::from_str::<HelloRequest>(one_shot).is_err());
        assert!(serde_json::from_str::<super::super::RemoteRequest>(one_shot).is_ok());
    }

    #[test]
    fn hello_ack_omits_reason_on_success() {
        let ack = HelloAck {
            ok: true,
            version: 8,
            session_id: 3,
            capabilities: vec!["events-v8".to_string()],
            owner_mode: InstanceMode::Daemon,
            reason: None,
        };
        let line = serde_json::to_string(&ack).unwrap();
        assert_eq!(
            line,
            r#"{"ok":true,"version":8,"session_id":3,"capabilities":["events-v8"],"owner_mode":"daemon"}"#
        );
        let back: HelloAck = serde_json::from_str(&line).unwrap();
        assert_eq!(back, ack);
    }

    #[test]
    fn client_frames_are_flat_objects() {
        let sub = ClientFrame {
            id: 1,
            request_id: None,
            page_id: None,
            op: ClientOp::Subscribe {
                topics: vec![Topic::Player, Topic::Queue],
            },
        };
        assert_eq!(
            serde_json::to_string(&sub).unwrap(),
            r#"{"id":1,"op":"subscribe","topics":["player","queue"]}"#
        );

        let cmd = ClientFrame {
            id: 2,
            request_id: None,
            page_id: Some("page-a".to_string()),
            op: ClientOp::Command(RemoteCommand::TogglePause),
        };
        assert_eq!(
            serde_json::to_string(&cmd).unwrap(),
            r#"{"id":2,"page_id":"page-a","op":"command","cmd":"toggle_pause"}"#
        );

        let ping = ClientFrame {
            id: 3,
            request_id: None,
            page_id: None,
            op: ClientOp::Ping,
        };
        assert_eq!(
            serde_json::to_string(&ping).unwrap(),
            r#"{"id":3,"op":"ping"}"#
        );

        for frame in [sub, cmd, ping] {
            let line = serde_json::to_string(&frame).unwrap();
            let back: ClientFrame = serde_json::from_str(&line).unwrap();
            assert_eq!(back, frame, "line: {line}");
        }
    }

    #[test]
    fn server_frames_round_trip_with_frame_tag() {
        let reply = ServerFrame::Reply {
            id: 9,
            resp: RemoteResponse::ok("done".to_string()),
        };
        let line = serde_json::to_string(&reply).unwrap();
        assert!(
            line.starts_with(r#"{"frame":"reply","id":9,"#),
            "got {line}"
        );

        let pong = ServerFrame::Pong { id: 4 };
        assert_eq!(
            serde_json::to_string(&pong).unwrap(),
            r#"{"frame":"pong","id":4}"#
        );

        let goodbye = ServerFrame::Goodbye {
            reason: "slow_consumer".to_string(),
        };
        assert_eq!(
            serde_json::to_string(&goodbye).unwrap(),
            r#"{"frame":"goodbye","reason":"slow_consumer"}"#
        );

        let event = ServerFrame::Event {
            seq: 12,
            topic: Topic::System,
            event: PushEvent::ShuttingDown,
        };
        assert_eq!(
            serde_json::to_string(&event).unwrap(),
            r#"{"frame":"event","seq":12,"topic":"system","event":{"kind":"shutting_down"}}"#
        );

        for frame in [reply, pong, goodbye, event] {
            let line = serde_json::to_string(&frame).unwrap();
            let back: ServerFrame = serde_json::from_str(&line).unwrap();
            assert_eq!(back, frame, "line: {line}");
        }
    }

    #[test]
    fn push_event_snapshots_round_trip() {
        let track = TrackModel {
            video_id: "vid".to_string(),
            title: "Song".to_string(),
            artist: "Artist".to_string(),
            album: None,
            duration_ms: Some(194_000),
            source: SearchSource::Youtube,
            is_local: false,
            downloaded: false,
            favorite: true,
            disliked: false,
            display_title: None,
            display_artist: None,
            artwork: None,
            watch_url: Some("https://music.youtube.com/watch?v=vid".to_string()),
            is_live: false,
        };
        let player = PushEvent::PlayerSnapshot {
            model: Box::new(PlayerModel {
                track: Some(track.clone()),
                paused: false,
                volume: 55,
                speed_tenths: 10,
                elapsed_ms: Some(61_500),
                duration_ms: Some(194_000),
                position_epoch: 4,
                seek_landed: false,
                shuffle: true,
                repeat: Repeat::All,
                streaming: false,
                radio_mode: false,
                stream_now_playing: None,
                chapter: None,
                ab_loop: None,
                owner_mode: InstanceMode::StandaloneTui,
                eq: EqModel {
                    preset: "Flat".to_string(),
                    bands: [0.0; 10],
                    normalize: false,
                },
                queue_pos: 2,
                queue_len: 3,
            }),
        };
        let queue = PushEvent::QueueSnapshot {
            model: QueueModel {
                rev: 7,
                items: vec![track],
            },
        };
        for event in [player, queue] {
            let line = serde_json::to_string(&event).unwrap();
            let back: PushEvent = serde_json::from_str(&line).unwrap();
            assert_eq!(back, event, "line: {line}");
        }
    }
}
