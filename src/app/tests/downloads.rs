use super::*;
use std::sync::atomic::{AtomicU64, Ordering};

static NEXT_AUTO_ORGANIZE_FIXTURE: AtomicU64 = AtomicU64::new(1);

#[test]
fn missing_download_tools_keep_the_queue_pending_and_open_setup() {
    let mut app = App::new(100);
    app.downloads
        .pending
        .push_back(Song::remote("id", "title", "artist", "1:00"));
    assert!(app.block_downloads_for_missing(vec!["ffmpeg"]));
    assert_eq!(app.downloads.pending.len(), 1);
    assert!(matches!(
        app.tool_setup.as_ref().map(|prompt| prompt.context),
        Some(ToolSetupContext::Downloads)
    ));
}

fn test_import_context(
    session_id: &str,
    row_id: &str,
    source_order: u32,
    video_id: &str,
) -> crate::download::ImportDownloadContext {
    crate::download::ImportDownloadContext {
        session_id: session_id.to_owned(),
        row_id: row_id.to_owned(),
        source_order,
        video_id: video_id.to_owned(),
        claim: crate::transfer::artifact_identity::test_import_claim(
            session_id,
            row_id,
            source_order,
            video_id,
        ),
    }
}

struct AutoOrganizeFixture {
    root: PathBuf,
    session_id: String,
    session: crate::transfer::session::ImportSession,
}

impl AutoOrganizeFixture {
    fn new(label: &str, row_count: u32) -> Self {
        let sequence = NEXT_AUTO_ORGANIZE_FIXTURE.fetch_add(1, Ordering::Relaxed);
        let session_id = format!("sp2yt-auto-{label}-{}-{sequence}", std::process::id());
        let root = std::env::temp_dir().join(format!(
            "yututui-auto-organize-{label}-{}-{sequence}",
            std::process::id()
        ));
        std::fs::create_dir_all(&root).expect("create organize fixture root");
        let private_root = root.join(".yututui-inbox");
        let session_root = private_root.join(&session_id);
        let complete = session_root.join("complete");
        for directory in [&private_root, &session_root, &complete] {
            crate::util::safe_fs::ensure_private_dir(directory)
                .expect("create private organize fixture directory");
        }

        let rows = (1..=row_count)
            .map(|source_order| {
                let video_id = format!("auto{source_order:07}");
                let path = complete.join(format!("Track {source_order} [{video_id}].m4a"));
                std::fs::write(&path, format!("audio-{source_order}").as_bytes())
                    .expect("write organize fixture audio");
                crate::transfer::session::ImportSessionRow {
                    row_id: format!("row-{source_order:05}"),
                    source_order,
                    status: crate::transfer::session::ImportSessionRowStatus::Matched,
                    title: format!("Track {source_order}"),
                    artists: vec!["Artist".to_owned()],
                    album: Some("Album".to_owned()),
                    album_artists: vec!["Album Artist".to_owned()],
                    selected_key: Some(video_id),
                    written: true,
                    local_path: Some(path),
                    disc_number: Some(1),
                    track_number: Some(source_order),
                    ..crate::transfer::session::ImportSessionRow::default()
                }
            })
            .collect();
        let session = crate::transfer::session::ImportSession {
            session_id: session_id.clone(),
            job_id: session_id.clone(),
            rows,
            ..crate::transfer::session::ImportSession::default()
        };
        session.save().expect("save organize fixture session");
        Self {
            root,
            session_id,
            session,
        }
    }

    fn song(&self, source_order: u32) -> Song {
        let row = self
            .session
            .rows
            .iter()
            .find(|row| row.source_order == source_order)
            .expect("fixture row");
        Song::remote(
            row.selected_key.clone().expect("fixture video id"),
            row.title.clone(),
            row.artists.join(", "),
            "3:00",
        )
        .with_import_session(Some(self.session_id.clone()), Some(source_order))
    }

    fn source_path(&self, source_order: u32) -> PathBuf {
        self.session
            .rows
            .iter()
            .find(|row| row.source_order == source_order)
            .and_then(|row| row.local_path.clone())
            .expect("fixture source path")
    }

    fn configure(&self, app: &mut App) {
        app.config.local.roots = vec![crate::config::LocalRootConfig {
            path: self.root.clone(),
            enabled: Some(true),
            recursive: Some(true),
        }];
        app.config.local.import_path_template =
            Some("{album_artist}/{album}/{disc_track} - {title} [{youtube_id}]".to_owned());
    }

    fn cleanup(&self) {
        let _ = crate::transfer::session::ImportSession::delete_record(&self.session_id);
        let _ = std::fs::remove_dir_all(&self.root);
    }
}

#[test]
fn copy_link_warns_for_local_only_track() {
    let mut app = App::new(100);
    app.queue.set(
        vec![Song::local_file(PathBuf::from("/tmp/copylink-local.m4a"))],
        0,
    );
    app.mode = Mode::Player;
    app.update(Msg::Key(key(KeyCode::Char('y'))));
    assert_ne!(app.status.kind, StatusKind::Info);
    assert_eq!(
        app.status.text,
        t!(
            "This track is local-only — no YouTube link",
            "로컬 전용 트랙이라 유튜브 링크가 없어요",
            "ローカル専用の曲のため YouTube リンクがありません"
        )
    );
}

fn open_subsonic_download_fixture() -> Song {
    use crate::open_subsonic::{
        AccountScopeId, BackendId, ItemId, OpenSubsonicItemRef, ServerSong,
    };

    Song::from_open_subsonic(ServerSong {
        item: OpenSubsonicItemRef::new(
            BackendId::new("test-backend").unwrap(),
            AccountScopeId::new("test-account").unwrap(),
            ItemId::new("test-song").unwrap(),
        ),
        title: "Server song".to_owned(),
        artist: "Server artist".to_owned(),
        artists: vec!["Server artist".to_owned()],
        album: None,
        album_id: None,
        album_artist: None,
        duration_secs: Some(180),
        track_number: None,
        disc_number: None,
        year: None,
        cover_art_id: None,
        content_type: Some("audio/flac".to_owned()),
        suffix: Some("flac".to_owned()),
        starred: false,
        user_rating: None,
        play_count: None,
        played_at: None,
    })
}

#[test]
fn music_server_download_is_rejected_before_queueing() {
    let mut app = App::new(100);

    let commands = app.start_download(open_subsonic_download_fixture());

    assert!(commands.is_empty());
    assert!(app.downloads.pending.is_empty());
    assert_eq!(app.status.kind, StatusKind::Info);
    assert_eq!(
        app.status.text,
        t!(
            "Music-server downloads are not available yet",
            "음악 서버 곡 다운로드는 아직 지원하지 않아요",
            "音楽サーバーの曲はまだダウンロードできません"
        )
    );
}

#[test]
fn bulk_download_confirm_flow_queues_and_emits() {
    let mut app = App::new(100);

    // A fully-skipped selection opens no modal and emits no downloads.
    let cmds = app.open_confirm_download(vec![bare_local("/dl/x.m4a", "X")]);
    assert!(cmds.is_empty());
    assert!(app.library_ui.confirm_download.is_none());

    // A real batch raises the confirm popup carrying the deduped count — still no downloads yet.
    let cmds = app.open_confirm_download(vec![fsong("a", "A", "x"), fsong("b", "B", "y")]);
    assert!(cmds.is_empty());
    assert_eq!(
        app.library_ui.confirm_download.as_ref().map(Vec::len),
        Some(2)
    );

    // Confirming clears the modal, queues the batch, and emits one DownloadCmd::Start per track.
    let cmds = app.confirm_download_apply();
    let downloads = cmds
        .iter()
        .filter(|c| matches!(c, Cmd::Download(DownloadCmd::Start(_))))
        .count();
    assert_eq!(downloads, 2);
    assert!(app.library_ui.confirm_download.is_none());
    assert_eq!(app.downloads.dispatched, 2);
}

#[test]
fn late_progress_cannot_reopen_terminal_download_state() {
    let mut app = App::new(100);
    app.downloads
        .active
        .insert("ordinary".to_owned(), DownloadState::Done);
    app.update(Msg::Download(DownloadMsg::Progress {
        video_id: "ordinary".to_owned(),
        percent: 55.0,
    }));
    assert_eq!(
        app.downloads.active.get("ordinary"),
        Some(&DownloadState::Done)
    );
    assert_eq!(
        app.start_download(Song::remote("ordinary", "Retry", "Artist", "1:00"))
            .len(),
        1
    );
    assert_eq!(
        app.downloads.active.get("ordinary"),
        Some(&DownloadState::Running(0)),
        "an explicit retry resets terminal state before new progress"
    );

    let context = test_import_context("sp2yt-late-progress", "row-00003", 3, "shared-video");
    let tracking_key = context.tracking_key();
    app.downloads
        .active
        .insert(tracking_key.clone(), DownloadState::Failed);
    app.update(Msg::Download(DownloadMsg::ImportProgress {
        context,
        percent: 88.0,
    }));
    assert_eq!(
        app.downloads.active.get(&tracking_key),
        Some(&DownloadState::Failed)
    );
}

#[test]
fn duplicate_terminal_does_not_release_or_pump_an_inflight_slot_twice() {
    let mut app = App::new(100);
    let songs: Vec<_> = (0..98)
        .map(|index| fsong(&format!("terminal-{index}"), "Title", "Artist"))
        .collect();
    app.library_ui.confirm_download = Some(songs);
    app.confirm_download_apply();
    assert_eq!(app.downloads.dispatched, 96);
    assert_eq!(app.downloads.pending.len(), 2);

    let terminal = || {
        Msg::Download(DownloadMsg::Done {
            video_id: "terminal-0".to_owned(),
            path: String::new(),
        })
    };
    let first = app.update(terminal());
    assert_eq!(
        first
            .iter()
            .filter(|command| matches!(command, Cmd::Download(DownloadCmd::Start(_))))
            .count(),
        1
    );
    assert_eq!(app.downloads.dispatched, 96);
    assert_eq!(app.downloads.pending.len(), 1);

    assert!(app.update(terminal()).is_empty());
    assert_eq!(app.downloads.dispatched, 96);
    assert_eq!(
        app.downloads.pending.len(),
        1,
        "an at-least-once terminal replay must not admit another queued job"
    );
}

#[test]
fn bulk_download_backlog_overflow_is_retained_for_explicit_retry() {
    let mut app = App::new(100);
    let many: Vec<Song> = (0..1_000)
        .map(|i| fsong(&format!("overflow-{i}"), "T", "A"))
        .collect();
    app.library_ui.confirm_download = Some(many);

    let cmds = app.confirm_download_apply();

    assert_eq!(
        cmds.iter()
            .filter(|cmd| matches!(cmd, Cmd::Download(DownloadCmd::Start(_))))
            .count(),
        96
    );
    assert_eq!(app.downloads.dispatched, 96);
    assert_eq!(app.downloads.pending.len(), 903);
    let retained = app
        .library_ui
        .confirm_download
        .as_ref()
        .expect("overflow remains available for retry");
    assert_eq!(retained.len(), 1);
    assert_eq!(retained[0].video_id, "overflow-999");
    assert_eq!(app.status.kind, StatusKind::Error);
    assert!(app.status.text.contains("999"));
    assert!(app.status.text.contains('1'));
}

#[test]
fn enrich_downloads_restores_id_from_manifest_then_title_match() {
    let mut app = App::new(100);
    // Manifest remembers an enriched download (real artist + YouTube id), keyed by video_id.
    let rich = Song::remote("dQw4w9WgXcQ", "Title", "Real Artist", "3:00")
        .with_local_path(PathBuf::from("/tmp/whatever.m4a"));
    app.download_store.record(&rich);
    let from_manifest = app.enrich_downloads(vec![bare_local("/tmp/whatever.m4a", "Title")]);
    assert_eq!(from_manifest[0].artist, "Real Artist");
    assert_eq!(from_manifest[0].youtube_id(), Some("dQw4w9WgXcQ"));

    // Legacy best-effort: an id-less scanned file borrows the id of a remote favorite with the
    // same normalized title.
    app.library_mut().favorites = vec![Song::remote("favmatch1234", "My Tune", "A", "3:00")];
    let from_title = app.enrich_downloads(vec![bare_local("/tmp/plain.m4a", "my tune")]);
    assert_eq!(from_title[0].youtube_id(), Some("favmatch1234"));

    // A *local-only* favorite (no YouTube origin) must NOT be borrowed from.
    app.library_mut().favorites = vec![bare_local("/tmp/other.m4a", "Lonely")];
    let unmatched = app.enrich_downloads(vec![bare_local("/tmp/lonely.m4a", "Lonely")]);
    assert_eq!(unmatched[0].youtube_id(), None);
}

#[test]
fn copy_link_recovers_id_from_filename_for_bare_local_track() {
    let _guard = crate::i18n::lock_for_test();
    let mut app = App::new(100);
    // A bare queue entry (no yt id) whose on-disk file carries the `[id]` tag.
    app.queue.set(
        vec![bare_local(
            "/tmp/Great Song [dQw4w9WgXcQ].m4a",
            "Great Song",
        )],
        0,
    );
    app.mode = Mode::Player;
    app.update(Msg::Key(key(KeyCode::Char('y'))));
    assert_eq!(
        app.status.kind,
        StatusKind::Info,
        "id recovered from filename"
    );
}

#[test]
fn app_import_done_does_not_rewrite_worker_owned_session_row() {
    let mut app = App::new(100);
    let session_id = "sp2yt-app-download-row";
    let session = crate::transfer::session::ImportSession {
        session_id: session_id.to_owned(),
        job_id: session_id.to_owned(),
        rows: vec![crate::transfer::session::ImportSessionRow {
            row_id: "row-00003".to_owned(),
            source_order: 3,
            status: crate::transfer::session::ImportSessionRowStatus::Matched,
            title: "Title".to_owned(),
            artists: vec!["Artist".to_owned()],
            selected_key: Some("dQw4w9WgXcQ".to_owned()),
            ..crate::transfer::session::ImportSessionRow::default()
        }],
        ..crate::transfer::session::ImportSession::default()
    };
    session.save().expect("save import session");
    let remote = Song::remote("dQw4w9WgXcQ", "Title", "Artist", "3:00")
        .with_import_session(Some(session_id.to_owned()), Some(3));
    app.start_download(remote);

    app.update(Msg::Download(DownloadMsg::ImportDone {
        context: test_import_context(session_id, "row-00003", 3, "dQw4w9WgXcQ"),
        path: "/tmp/Title [dQw4w9WgXcQ].m4a".to_owned(),
    }));

    let session = crate::transfer::session::ImportSession::load(session_id)
        .expect("load unchanged import session");
    assert!(!session.rows[0].written);
    assert!(session.rows[0].local_path.is_none());
    assert_eq!(session.counts.written, 0);
    let _ = crate::transfer::session::ImportSession::delete_record(session_id);
}

#[test]
fn import_batch_auto_organize_moves_successes_and_leaves_failures_retryable() {
    let _guard = crate::i18n::lock_for_test();
    let fixture = AutoOrganizeFixture::new("partial-failure", 2);
    let mut persisted = fixture.session.clone();
    persisted.rows[1].written = false;
    persisted.rows[1].local_path = None;
    persisted.rows[1].errors = vec!["private video".to_owned()];
    persisted.save().expect("save partial failure session");

    let mut app = App::new(100);
    fixture.configure(&mut app);
    app.library_ui.confirm_download = Some(vec![fixture.song(1), fixture.song(2)]);
    app.confirm_download_apply();
    app.update(Msg::Download(DownloadMsg::ImportDone {
        context: test_import_context(&fixture.session_id, "row-00001", 1, "auto0000001"),
        path: fixture.source_path(1).to_string_lossy().into_owned(),
    }));
    let final_commands = app.update(Msg::Download(DownloadMsg::ImportError {
        context: test_import_context(&fixture.session_id, "row-00002", 2, "auto0000002"),
        error: "private video".to_owned(),
    }));

    let organized = crate::transfer::session::ImportSession::load(&fixture.session_id)
        .expect("load partial organize session");
    let success = organized.rows[0]
        .local_path
        .as_ref()
        .expect("successful row published");
    assert!(!success.to_string_lossy().contains(".yututui-inbox"));
    assert!(organized.rows[0].written);
    assert!(!organized.rows[1].written);
    assert!(organized.rows[1].local_path.is_none());
    assert_eq!(organized.rows[1].errors, vec!["private video"]);
    let manifest = app
        .download_store
        .tracks()
        .iter()
        .find(|song| song.import_source_order == Some(1))
        .expect("successful manifest row");
    assert_eq!(manifest.local_path.as_ref(), Some(success));
    assert!(
        final_commands
            .iter()
            .any(|cmd| matches!(cmd, Cmd::Persist(PersistCmd::Downloads)))
    );
    assert!(app.status.text.contains("retry from Local Deck"));
    fixture.cleanup();
}

#[test]
fn import_batch_auto_organize_failure_keeps_inbox_and_points_to_manual_retry() {
    let _guard = crate::i18n::lock_for_test();
    let fixture = AutoOrganizeFixture::new("organize-error", 1);
    let bad_root = fixture.root.with_extension("not-a-directory");
    std::fs::write(&bad_root, b"not a directory").expect("write invalid organize root");
    let source = fixture.source_path(1);
    let mut app = App::new(100);
    app.config.local.roots = vec![crate::config::LocalRootConfig {
        path: bad_root.clone(),
        enabled: Some(true),
        recursive: Some(true),
    }];

    app.start_download(fixture.song(1));
    app.update(Msg::Download(DownloadMsg::ImportDone {
        context: test_import_context(&fixture.session_id, "row-00001", 1, "auto0000001"),
        path: source.to_string_lossy().into_owned(),
    }));

    assert!(source.is_file(), "the inbox artifact remains available");
    let saved = crate::transfer::session::ImportSession::load(&fixture.session_id)
        .expect("load failed organize session");
    assert_eq!(saved.rows[0].local_path.as_deref(), Some(source.as_path()));
    assert_eq!(app.status.kind, StatusKind::Error);
    assert!(app.status.text.contains("artifacts remain recoverable"));
    assert!(app.status.text.contains("press m to retry"));
    assert!(app.downloads.auto_organize_rows.is_empty());
    let _ = std::fs::remove_file(bad_root);
    fixture.cleanup();
}

/// A real, empty audio file in the temp dir, named uniquely so parallel tests don't clash.

#[test]
fn library_delete_range_removes_from_history() {
    let mut app = App::new(100);
    app.library_mut()
        .record_play(&Song::remote("a", "ta", "x", "0:10"));
    app.library_mut()
        .record_play(&Song::remote("b", "tb", "x", "0:10"));
    app.library_mut()
        .record_play(&Song::remote("c", "tc", "x", "0:10")); // front->back: c, b, a
    open_library_tab(&mut app, LibraryTab::History);
    app.library_ui.selected = 1;
    app.library_ui.anchor = 2; // rows 1..=2 = b, a
    let cmds = app.update(Msg::Key(key(KeyCode::Delete)));
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Persist(PersistCmd::Library)))
    );
    let ids: Vec<&str> = app
        .library
        .history
        .iter()
        .map(|s| s.video_id.as_str())
        .collect();
    assert_eq!(ids, vec!["c"]);
}

#[test]
fn library_page_and_jump_keys_move_the_cursor() {
    let mut app = App::new(100);
    for i in 0..30 {
        app.library_mut().record_play(&Song::remote(
            format!("id{i}"),
            format!("t{i}"),
            "x",
            "0:10",
        ));
    }
    open_library_tab(&mut app, LibraryTab::History);
    let len = app.library_len();
    assert_eq!(len, 30);
    app.library_ui.selected = 0;
    app.library_ui.anchor = 0;
    // A 12-row viewport pages by 11 (one row of overlap).
    app.bridges.list_viewport_rows.set(12);

    app.update(Msg::Key(key(KeyCode::PageDown)));
    assert_eq!(app.library_ui.selected, 11);
    assert_eq!(app.library_ui.anchor, 11);
    app.update(Msg::Key(key(KeyCode::PageUp)));
    assert_eq!(app.library_ui.selected, 0);

    app.update(Msg::Key(key(KeyCode::End)));
    assert_eq!(app.library_ui.selected, len - 1);
    assert_eq!(app.library_ui.anchor, len - 1);
    app.update(Msg::Key(key(KeyCode::Home)));
    assert_eq!(app.library_ui.selected, 0);
    assert_eq!(app.library_ui.anchor, 0);
}

#[test]
fn search_page_and_jump_keys_move_the_cursor() {
    let mut app = App::new(100);
    app.mode = Mode::Search;
    app.search.focus = SearchFocus::Results;
    app.search.results = songs(30);
    app.search.selected = 0;
    app.bridges.list_viewport_rows.set(12);

    app.update(Msg::Key(key(KeyCode::PageDown)));
    assert_eq!(app.search.selected, 11);
    app.update(Msg::Key(key(KeyCode::End)));
    assert_eq!(app.search.selected, 29);
    app.update(Msg::Key(key(KeyCode::PageUp)));
    assert_eq!(app.search.selected, 18);
    app.update(Msg::Key(key(KeyCode::Home)));
    assert_eq!(app.search.selected, 0);
}

fn settle_confirmed_download_delete(app: &mut App, commands: Vec<Cmd>) -> Vec<Cmd> {
    let mut commands = commands.into_iter();
    let (paths, root) = match commands.next() {
        Some(Cmd::Download(DownloadCmd::Delete { paths, root })) => (paths, root),
        _ => panic!("confirmed deletion must emit one typed delete effect"),
    };
    assert!(commands.next().is_none());
    let (deleted, failures) = crate::download::delete_download_files(paths, &root);
    app.update(Msg::DownloadsDeleted {
        root,
        deleted,
        failed: failures.len(),
    })
}

#[test]
fn downloads_delete_confirms_then_removes_file() {
    let file = temp_audio_file("del");
    let mut app = App::new(100);
    app.config.download_dir = file.parent().map(PathBuf::from);
    app.library_ui.downloaded = vec![Song::local_file(file.clone())];
    open_library_tab(&mut app, LibraryTab::Downloads);
    // Delete opens the confirmation modal rather than deleting outright.
    let cmds = app.update(Msg::Key(key(KeyCode::Delete)));
    assert!(cmds.is_empty());
    assert!(app.library_ui.confirm_delete.is_some());
    assert!(file.exists());
    // Confirming only transfers ownership to the runtime; reducer code cannot unlink first.
    let cmds = app.update(Msg::Key(key(KeyCode::Enter)));
    assert!(app.library_ui.confirm_delete.is_none());
    assert!(file.exists());
    let cmds = settle_confirmed_download_delete(&mut app, cmds);
    assert!(!file.exists());
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Download(DownloadCmd::Scan(_))))
    );
}

#[test]
fn downloads_delete_refuses_file_outside_download_dir() {
    let file = temp_audio_file("outside");
    let root = std::env::temp_dir().join(format!("yututui-app-test-root-{}", std::process::id()));
    std::fs::create_dir_all(&root).unwrap();
    let mut app = App::new(100);
    app.config.download_dir = Some(root.clone());
    app.library_ui.downloaded = vec![Song::local_file(file.clone())];
    open_library_tab(&mut app, LibraryTab::Downloads);
    app.update(Msg::Key(key(KeyCode::Delete)));
    let cmds = app.update(Msg::Key(key(KeyCode::Enter)));
    let cmds = settle_confirmed_download_delete(&mut app, cmds);
    assert!(file.exists());
    assert_eq!(app.library_ui.downloaded.len(), 1);
    assert!(
        cmds.iter()
            .any(|c| matches!(c, Cmd::Download(DownloadCmd::Scan(_))))
    );
    let _ = std::fs::remove_file(&file);
    let _ = std::fs::remove_dir_all(root);
}

#[cfg(unix)]
#[test]
fn downloads_delete_refuses_symlink() {
    use std::os::unix::fs::symlink;

    let root = std::env::temp_dir().join(format!(
        "yututui-app-test-symlink-root-{}",
        std::process::id()
    ));
    std::fs::create_dir_all(&root).unwrap();
    let real = root.join("real.m4a");
    let link = root.join("link.m4a");
    std::fs::write(&real, b"").unwrap();
    symlink(&real, &link).unwrap();
    let mut app = App::new(100);
    app.config.download_dir = Some(root.clone());
    app.library_ui.downloaded = vec![Song::local_file(link.clone())];
    open_library_tab(&mut app, LibraryTab::Downloads);
    app.update(Msg::Key(key(KeyCode::Delete)));
    let cmds = app.update(Msg::Key(key(KeyCode::Enter)));
    settle_confirmed_download_delete(&mut app, cmds);
    assert!(link.exists());
    assert!(real.exists());
    assert_eq!(app.library_ui.downloaded.len(), 1);
    let _ = std::fs::remove_file(&link);
    let _ = std::fs::remove_file(&real);
    let _ = std::fs::remove_dir_all(root);
}

#[test]
fn downloads_delete_cancel_keeps_file() {
    let file = temp_audio_file("keep");
    let mut app = App::new(100);
    app.library_ui.downloaded = vec![Song::local_file(file.clone())];
    open_library_tab(&mut app, LibraryTab::Downloads);
    app.update(Msg::Key(key(KeyCode::Delete)));
    assert!(app.library_ui.confirm_delete.is_some());
    // Any non-confirming key backs out and leaves the file alone.
    let cmds = app.update(Msg::Key(key(KeyCode::Esc)));
    assert!(app.library_ui.confirm_delete.is_none());
    assert!(file.exists());
    assert!(cmds.is_empty());
    let _ = std::fs::remove_file(&file);
}
