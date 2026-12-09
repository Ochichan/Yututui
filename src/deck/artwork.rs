use std::path::{Path, PathBuf};

use image::DynamicImage;
use ratatui_image::picker::Picker;
use ratatui_image::protocol::StatefulProtocol;
use tokio::sync::mpsc;

use crate::remote::proto::ArtworkRef;

const MAX_ARTWORK_BYTES: u64 = 8 * 1024 * 1024;
const DECODE_CHANNEL_CAPACITY: usize = 4;

pub struct DecodedDeckArt {
    pub key: String,
    pub path: PathBuf,
    pub image: DynamicImage,
}

pub struct DeckArtwork {
    picker: Option<Picker>,
    active_key: Option<String>,
    active_path: Option<PathBuf>,
    protocol: Option<StatefulProtocol>,
    tx: mpsc::Sender<DecodedDeckArt>,
    rx: mpsc::Receiver<DecodedDeckArt>,
}

impl DeckArtwork {
    pub fn new(picker: Option<Picker>) -> Self {
        let (tx, rx) = mpsc::channel(DECODE_CHANNEL_CAPACITY);
        Self {
            picker,
            active_key: None,
            active_path: None,
            protocol: None,
            tx,
            rx,
        }
    }

    pub fn protocol_mut(&mut self) -> Option<&mut StatefulProtocol> {
        self.protocol.as_mut()
    }

    pub fn clear(&mut self) {
        self.active_key = None;
        self.active_path = None;
        self.protocol = None;
    }

    pub fn sync_target(&mut self, enabled: bool, art: Option<&ArtworkRef>) {
        if !enabled || self.picker.is_none() {
            self.clear();
            return;
        }
        let Some(art) = art else {
            self.clear();
            return;
        };
        let Some(path_str) = art.path.as_deref().filter(|path| !path.is_empty()) else {
            if self.active_key.as_deref() != Some(art.key.as_str()) {
                self.active_key = Some(art.key.clone());
                self.active_path = None;
                self.protocol = None;
            }
            return;
        };
        let path = PathBuf::from(path_str);
        if self.active_key.as_deref() == Some(art.key.as_str())
            && self.active_path.as_deref() == Some(path.as_path())
        {
            return;
        }
        self.active_key = Some(art.key.clone());
        self.active_path = Some(path.clone());
        self.protocol = None;

        let key = art.key.clone();
        let tx = self.tx.clone();
        tokio::task::spawn_blocking(move || {
            let Some(image) = load_artwork_image(&path) else {
                return;
            };
            let _ = tx.try_send(DecodedDeckArt { key, path, image });
        });
    }

    pub async fn recv(&mut self) -> Option<DecodedDeckArt> {
        self.rx.recv().await
    }

    pub fn apply_decoded(&mut self, decoded: DecodedDeckArt) -> bool {
        if self.active_key.as_deref() != Some(decoded.key.as_str())
            || self.active_path.as_deref() != Some(decoded.path.as_path())
        {
            return false;
        }
        let Some(picker) = self.picker.as_ref() else {
            return false;
        };
        self.protocol = Some(picker.new_resize_protocol(decoded.image));
        true
    }
}

fn load_artwork_image(path: &Path) -> Option<DynamicImage> {
    let bytes = crate::util::safe_fs::read_no_symlink_limited(path, MAX_ARTWORK_BYTES).ok()?;
    image::load_from_memory(&bytes).ok()
}
