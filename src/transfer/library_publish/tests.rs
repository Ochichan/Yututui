use std::fs;
use std::path::PathBuf;
use std::sync::atomic::{AtomicU64, Ordering};

use super::{PublishOutcome, PublishTrack, plan_publish_path, publish_into_library};

fn temp_root(label: &str) -> PathBuf {
    static NEXT: AtomicU64 = AtomicU64::new(0);
    let sequence = NEXT.fetch_add(1, Ordering::Relaxed);
    let root = std::env::temp_dir().join(format!(
        "ytt-library-publish-{label}-{}-{sequence}",
        std::process::id()
    ));
    let _ = fs::remove_dir_all(&root);
    fs::create_dir_all(&root).unwrap();
    root
}

struct Fixture {
    root: PathBuf,
    music: PathBuf,
    downloads: PathBuf,
}

impl Fixture {
    fn new(label: &str) -> Self {
        let root = temp_root(label);
        let music = root.join("music");
        let downloads = root.join("downloads");
        fs::create_dir_all(&music).unwrap();
        fs::create_dir_all(&downloads).unwrap();
        Self {
            root,
            music,
            downloads,
        }
    }

    fn download(&self, name: &str, bytes: &[u8]) -> PathBuf {
        let path = self.downloads.join(name);
        fs::write(&path, bytes).unwrap();
        path
    }
}

impl Drop for Fixture {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.root);
    }
}

fn track<'a>(video_id: &'a str, title: &'a str) -> PublishTrack<'a> {
    PublishTrack {
        video_id,
        title,
        artist: Some("Some Artist"),
        album_artist: None,
        album: Some("Some Album"),
        track_number: Some(3),
    }
}

#[test]
fn an_interrupted_stage_is_reused_rather_than_duplicated_or_deleted() {
    let fixture = Fixture::new("stage-reuse");
    let source = fixture.download("song.m4a", b"audio bytes");
    let plan = plan_publish_path(&track("abcdefghijk", "Song"), Some("m4a"));
    let directory = fixture.music.join(&plan.relative_dir);
    fs::create_dir_all(&directory).unwrap();
    let stage = directory.join(&plan.stage_basename);
    // A crash mid-copy leaves exactly this: a partial file under the deterministic stage name.
    fs::write(&stage, b"partial garbage from an interrupted attempt").unwrap();

    let outcome = publish_into_library(&source, &fixture.music, &plan).unwrap();

    assert!(matches!(outcome, PublishOutcome::Published(_)));
    assert_eq!(
        fs::read(fixture.music.join(plan.relative_path())).unwrap(),
        b"audio bytes"
    );
    // The stage was promoted, so it is gone by rename, not by an unlink this module performed.
    assert!(!stage.exists());
    let strays: Vec<_> = fs::read_dir(&directory)
        .unwrap()
        .map(|entry| entry.unwrap().file_name())
        .filter(|name| name != plan.basename.as_os_str())
        .collect();
    assert!(strays.is_empty(), "unexpected leftovers: {strays:?}");
}

#[test]
fn a_hostile_extension_is_dropped_rather_than_written() {
    for hostile in ["../sh", "m4a/../..", "", ".", "exe\0", "averylongextension"] {
        let plan = plan_publish_path(&track("abcdefghijk", "Song"), Some(hostile));
        assert_eq!(
            plan.basename.to_string_lossy(),
            "03 - Song [abcdefghijk]",
            "extension {hostile:?} must not reach the filename"
        );
    }
}
