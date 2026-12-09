use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

use image::DynamicImage;
use ratatui_image::picker::Picker;
use ratatui_image::protocol::StatefulProtocol;
use tokio::sync::Notify;

use crate::remote::proto::ArtworkRef;

const MAX_ARTWORK_BYTES: u64 = 8 * 1024 * 1024;

pub struct DecodedDeckArt {
    pub generation: u64,
    pub key: String,
    pub path: PathBuf,
    pub image: DynamicImage,
}

pub struct DeckArtwork {
    picker: Option<Picker>,
    active_key: Option<String>,
    active_path: Option<PathBuf>,
    protocol: Option<StatefulProtocol>,
    generation: Arc<AtomicU64>,
    latest: Arc<Mutex<Option<DecodedDeckArt>>>,
    notify: Arc<Notify>,
}

impl DeckArtwork {
    pub fn new(picker: Option<Picker>) -> Self {
        Self {
            picker,
            active_key: None,
            active_path: None,
            protocol: None,
            generation: Arc::new(AtomicU64::new(0)),
            latest: Arc::new(Mutex::new(None)),
            notify: Arc::new(Notify::new()),
        }
    }

    pub fn protocol_mut(&mut self) -> Option<&mut StatefulProtocol> {
        self.protocol.as_mut()
    }

    pub fn clear(&mut self) {
        self.generation.fetch_add(1, Ordering::AcqRel);
        self.active_key = None;
        self.active_path = None;
        self.protocol = None;
        self.latest
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .take();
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
                self.generation.fetch_add(1, Ordering::AcqRel);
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
        let gen_id = self.generation.fetch_add(1, Ordering::AcqRel) + 1;
        self.active_key = Some(art.key.clone());
        self.active_path = Some(path.clone());
        self.protocol = None;

        let key = art.key.clone();
        let latest = Arc::clone(&self.latest);
        let notify = Arc::clone(&self.notify);
        let current_gen = Arc::clone(&self.generation);
        tokio::task::spawn_blocking(move || {
            if current_gen.load(Ordering::Acquire) != gen_id {
                return;
            }
            let Some(image) = load_artwork_image(&path) else {
                return;
            };
            store_if_current(
                &latest,
                &current_gen,
                &notify,
                DecodedDeckArt {
                    generation: gen_id,
                    key,
                    path,
                    image,
                },
            );
        });
    }

    pub async fn recv(&mut self) -> Option<DecodedDeckArt> {
        loop {
            let notified = self.notify.notified();
            if let Some(decoded) = self
                .latest
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .take()
            {
                return Some(decoded);
            }
            notified.await;
        }
    }

    pub fn apply_decoded(&mut self, decoded: DecodedDeckArt) -> bool {
        if decoded.generation != self.generation.load(Ordering::Acquire)
            || self.active_key.as_deref() != Some(decoded.key.as_str())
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

pub(super) fn store_if_current(
    latest: &Mutex<Option<DecodedDeckArt>>,
    current_gen: &AtomicU64,
    notify: &Notify,
    decoded: DecodedDeckArt,
) -> bool {
    let mut slot = latest
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    if current_gen.load(Ordering::Acquire) != decoded.generation {
        return false;
    }
    if slot
        .as_ref()
        .is_some_and(|existing| existing.generation >= decoded.generation)
    {
        return false;
    }
    *slot = Some(decoded);
    drop(slot);
    notify.notify_one();
    true
}

fn load_artwork_image(path: &Path) -> Option<DynamicImage> {
    let bytes = crate::util::safe_fs::read_no_symlink_limited(path, MAX_ARTWORK_BYTES).ok()?;
    image::load_from_memory(&bytes).ok()
}
