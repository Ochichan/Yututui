use std::collections::{HashMap, HashSet, VecDeque};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use tokio::sync::mpsc;

use crate::util::backpressure::MEDIA_ARTWORK_QUEUE;
use crate::util::delivery::{DeliveryError, DeliveryReceipt, DeliveryResult};
use crate::util::http;

const MAX_DIM: u32 = 512;
const FETCH_TIMEOUT: std::time::Duration = std::time::Duration::from_secs(5);
const FETCH_ATTEMPTS: usize = 2;
const REMOTE_ART_MAX_BYTES: usize = 5 * 1024 * 1024;
const CACHE_MAX_FILES: usize = 500;
const CACHE_MAX_BYTES: u64 = 100 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq)]
pub enum ArtQuery {
    Youtube { id: String },
    LocalFile(PathBuf),
}

#[derive(Debug, Clone, PartialEq)]
pub struct MediaArtworkReady {
    pub key: String,
    pub path: PathBuf,
}

pub fn remote_thumbnail_url(youtube_id: &str) -> String {
    format!("https://i.ytimg.com/vi/{youtube_id}/hqdefault.jpg")
}

pub struct ArtworkCache {
    wake_tx: mpsc::Sender<()>,
    pending: Arc<Mutex<PendingArtwork>>,
}

impl ArtworkCache {
    pub fn spawn<F>(emit: F) -> Self
    where
        F: Fn(MediaArtworkReady) + Send + Sync + 'static,
    {
        let (cache, wake_rx) = actor_channel();
        if crate::persist::persistence_access().is_read_only() {
            // Read-only processes skip starting the actor so they never create or prune cache files.
            drop(wake_rx);
            return cache;
        }
        tokio::spawn(run_actor(wake_rx, Arc::clone(&cache.pending), emit));
        cache
    }

    pub fn request(&self, key: String, query: ArtQuery) -> DeliveryResult {
        if self.wake_tx.is_closed() {
            return Err(DeliveryError::Closed);
        }

        let insert = self
            .pending
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner)
            .insert(key, query);
        match self.wake_tx.try_send(()) {
            Ok(()) | Err(mpsc::error::TrySendError::Full(())) => {
                if insert.replaced_existing || insert.evicted_oldest {
                    Ok(DeliveryReceipt::Coalesced {
                        replaced_existing: insert.replaced_existing,
                        evicted_oldest: insert.evicted_oldest,
                    })
                } else {
                    Ok(DeliveryReceipt::Enqueued)
                }
            }
            Err(mpsc::error::TrySendError::Closed(())) => {
                self.pending
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner)
                    .clear();
                Err(DeliveryError::Closed)
            }
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct PendingInsert {
    replaced_existing: bool,
    evicted_oldest: bool,
}

struct PendingArtwork {
    by_key: HashMap<String, ArtQuery>,
    order: VecDeque<String>,
    capacity: usize,
}

impl PendingArtwork {
    fn new(capacity: usize) -> Self {
        assert!(capacity > 0, "media artwork capacity must be non-zero");
        Self {
            by_key: HashMap::new(),
            order: VecDeque::new(),
            capacity,
        }
    }

    fn insert(&mut self, key: String, query: ArtQuery) -> PendingInsert {
        let replaced_existing = self.by_key.insert(key.clone(), query).is_some();
        if replaced_existing {
            self.order.retain(|existing| existing != &key);
        }
        self.order.push_back(key);

        let mut evicted_oldest = false;
        if self.by_key.len() > self.capacity
            && let Some(oldest) = self.order.pop_front()
        {
            self.by_key.remove(&oldest);
            evicted_oldest = true;
        }
        PendingInsert {
            replaced_existing,
            evicted_oldest,
        }
    }

    fn pop_newest(&mut self) -> Option<(String, ArtQuery)> {
        let key = self.order.pop_back()?;
        self.by_key.remove(&key).map(|query| (key, query))
    }

    fn clear(&mut self) {
        self.by_key.clear();
        self.order.clear();
    }
}

fn actor_channel() -> (ArtworkCache, mpsc::Receiver<()>) {
    let capacity = MEDIA_ARTWORK_QUEUE
        .capacity()
        .expect("media artwork queue must be bounded");
    let (wake_tx, wake_rx) = mpsc::channel(1);
    (
        ArtworkCache {
            wake_tx,
            pending: Arc::new(Mutex::new(PendingArtwork::new(capacity))),
        },
        wake_rx,
    )
}

async fn run_actor<F>(mut wake_rx: mpsc::Receiver<()>, pending: Arc<Mutex<PendingArtwork>>, emit: F)
where
    F: Fn(MediaArtworkReady) + Send + Sync + 'static,
{
    // Defer cache dir and HTTP/TLS client init until the first artwork request.
    let mut dir: Option<PathBuf> = None;
    let mut client: Option<Option<reqwest::Client>> = None;
    let mut failed: HashSet<String> = HashSet::new();

    while wake_rx.recv().await.is_some() {
        let cache_root = match dir.as_ref() {
            Some(existing) => existing,
            None => {
                let Some(resolved) = cache_dir() else {
                    tracing::warn!("media artwork cache disabled: no cache directory");
                    return;
                };
                if let Err(e) = crate::util::safe_fs::ensure_private_dir(&resolved) {
                    tracing::warn!(error = %e, "media artwork cache disabled: could not create cache dir");
                    return;
                }
                dir.insert(resolved)
            }
        };
        loop {
            let next = pending
                .lock()
                .unwrap_or_else(std::sync::PoisonError::into_inner)
                .pop_newest();
            let Some((key, query)) = next else {
                break;
            };
            let client = client.get_or_insert_with(|| {
                match http::build_no_redirect_client(
                    "yututui/1 (https://github.com/Ochichan/Yututui)",
                    FETCH_TIMEOUT,
                ) {
                    Ok(client) => Some(client),
                    Err(error) => {
                        tracing::warn!(%error, "remote media artwork disabled: could not build bounded HTTP client");
                        None
                    }
                }
            });
            process_request(cache_root, client.as_ref(), &mut failed, key, query, &emit).await;
        }
    }
}

async fn process_request<F>(
    dir: &Path,
    client: Option<&reqwest::Client>,
    failed: &mut HashSet<String>,
    key: String,
    query: ArtQuery,
    emit: &F,
) where
    F: Fn(MediaArtworkReady),
{
    let path = dir.join(cache_file_name(&key));
    if path.is_file() {
        emit(MediaArtworkReady { key, path });
        return;
    }
    if failed.contains(&key) {
        return;
    }
    let bytes = match &query {
        ArtQuery::Youtube { id } => match client {
            Some(client) => fetch_remote(client, id).await,
            None => None,
        },
        ArtQuery::LocalFile(file) => fetch_local(file.clone()).await,
    };
    let stored = match bytes {
        Some(bytes) => store_processed(bytes, &path).await,
        None => false,
    };
    if stored {
        prune_cache(dir);
        tracing::debug!(key = %key, path = %path.display(), "media artwork cached");
        emit(MediaArtworkReady { key, path });
    } else {
        tracing::debug!(key = %key, "media artwork unavailable");
        failed.insert(key);
    }
}

fn cache_dir() -> Option<PathBuf> {
    crate::paths::cache_dir().map(|d| d.join("media-art"))
}

pub fn cached_art_path(key: &str) -> Option<PathBuf> {
    let path = cache_dir()?.join(cache_file_name(key));
    path.is_file().then_some(path)
}

pub(crate) fn cache_file_name(key: &str) -> String {
    let safe = !key.is_empty()
        && key.len() <= 64
        && key
            .bytes()
            .all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_');
    if safe {
        format!("{key}.jpg")
    } else {
        use std::hash::{Hash, Hasher};
        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        key.hash(&mut hasher);
        format!("h{:016x}.jpg", hasher.finish())
    }
}

async fn fetch_remote(client: &reqwest::Client, video_id: &str) -> Option<Vec<u8>> {
    for quality in ["maxresdefault", "hqdefault"] {
        let url = format!("https://i.ytimg.com/vi/{video_id}/{quality}.jpg");
        for _ in 0..FETCH_ATTEMPTS {
            if let Ok(resp) = client.get(&url).send().await
                && !resp.status().is_redirection()
                && let Ok(resp) = resp.error_for_status()
                && let Ok(bytes) = http::read_response_limited(resp, REMOTE_ART_MAX_BYTES).await
                && !bytes.is_empty()
            {
                return Some(bytes);
            }
        }
    }
    None
}

async fn fetch_local(path: PathBuf) -> Option<Vec<u8>> {
    crate::util::blocking::spawn_io(move || crate::util::art::local_cover_bytes(&path))
        .await
        .ok()
        .flatten()
}

async fn store_processed(bytes: Vec<u8>, path: &Path) -> bool {
    let path = path.to_path_buf();
    crate::util::blocking::spawn_cpu(move || {
        let img = crate::util::art::decode_untrusted(&bytes)?;
        let side = img.width().min(img.height());
        if side == 0 {
            return None;
        }
        let x = (img.width() - side) / 2;
        let y = (img.height() - side) / 2;
        let mut img = img.crop_imm(x, y, side, side);
        if side > MAX_DIM {
            img = img.resize(MAX_DIM, MAX_DIM, image::imageops::FilterType::Triangle);
        }
        let rgb = img.to_rgb8();
        let mut out = Vec::new();
        let encoder = image::codecs::jpeg::JpegEncoder::new_with_quality(&mut out, 85);
        rgb.write_with_encoder(encoder).ok()?;
        crate::util::safe_fs::write_private_atomic(&path, &out).ok()?;
        Some(())
    })
    .await
    .ok()
    .flatten()
    .is_some()
}

fn prune_cache(dir: &Path) {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return;
    };
    let mut files: Vec<(PathBuf, std::time::SystemTime, u64)> = entries
        .flatten()
        .filter_map(|entry| {
            let path = entry.path();
            let meta = entry.metadata().ok()?;
            if !meta.is_file() {
                return None;
            }
            let mtime = meta.modified().ok()?;
            Some((path, mtime, meta.len()))
        })
        .collect();
    let total: u64 = files.iter().map(|(_, _, len)| len).sum();
    if files.len() <= CACHE_MAX_FILES && total <= CACHE_MAX_BYTES {
        return;
    }
    files.sort_by_key(|(_, mtime, _)| *mtime);
    let mut count = files.len();
    let mut bytes = total;
    for (path, _, len) in files {
        if count <= CACHE_MAX_FILES && bytes <= CACHE_MAX_BYTES {
            break;
        }
        match crate::util::safe_fs::remove_private_file_durable(&path) {
            Ok(()) => {
                count -= 1;
                bytes = bytes.saturating_sub(len);
            }
            Err(error) => {
                tracing::warn!(
                    error = %error,
                    path = %path.display(),
                    "media artwork cache prune stopped before deleting an entry"
                );
                break;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    fn temp_dir(name: &str) -> PathBuf {
        std::env::temp_dir().join(format!(
            "yututui-media-artwork-{name}-{}",
            std::process::id()
        ))
    }

    fn png_bytes(width: u32, height: u32) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(width, height, image::Rgb([90, 120, 150]));
        let mut out = Cursor::new(Vec::new());
        image::DynamicImage::ImageRgb8(img)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[test]
    fn unsafe_keys_are_hashed() {
        let name = cache_file_name("local:/home/user/음악/track.m4a");
        assert!(name.starts_with('h') && name.ends_with(".jpg"), "{name}");
        assert!(!name.contains('/'));
        assert_eq!(name, cache_file_name("local:/home/user/음악/track.m4a"));

        let empty = cache_file_name("");
        assert!(empty.starts_with('h') && empty.ends_with(".jpg"), "{empty}");
        let too_long = cache_file_name(&"a".repeat(65));
        assert!(
            too_long.starts_with('h') && too_long.ends_with(".jpg"),
            "{too_long}"
        );
    }

    struct RecoveryLatchReset;

    impl Drop for RecoveryLatchReset {
        fn drop(&mut self) {
            crate::persist::clear_startup_recovery_error_for_test();
        }
    }

    #[test]
    fn late_recovery_revoke_preserves_cache_entries_during_prune() {
        let dir = temp_dir("recovery-prune");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("old.jpg");
        let file = std::fs::File::create(&path).unwrap();
        file.set_len(CACHE_MAX_BYTES + 1).unwrap();
        drop(file);

        let reset = RecoveryLatchReset;
        crate::persist::latch_startup_recovery_error_for_test(crate::persist::StoreKind::Downloads);
        prune_cache(&dir);
        assert!(
            path.exists(),
            "recovery-owned cache entry must not be pruned"
        );

        drop(reset);
        let _ = std::fs::remove_dir_all(dir);
    }

    #[test]
    fn pending_artwork_evicts_the_oldest_key_at_capacity() {
        let mut pending = PendingArtwork::new(2);
        pending.insert("a".to_owned(), ArtQuery::Youtube { id: "a".into() });
        pending.insert("b".to_owned(), ArtQuery::Youtube { id: "b".into() });
        assert!(
            pending
                .insert("c".to_owned(), ArtQuery::Youtube { id: "c".into() },)
                .evicted_oldest
        );

        assert_eq!(pending.pop_newest().map(|(key, _)| key), Some("c".into()));
        assert_eq!(pending.pop_newest().map(|(key, _)| key), Some("b".into()));
        assert!(pending.pop_newest().is_none());
    }

    #[test]
    fn artwork_handle_reports_coalescing_and_closed_actor() {
        let (cache, wake_rx) = actor_channel();
        assert_eq!(
            cache.request("a".to_owned(), ArtQuery::Youtube { id: "old".into() },),
            Ok(DeliveryReceipt::Enqueued)
        );
        assert!(matches!(
            cache.request("a".to_owned(), ArtQuery::Youtube { id: "new".into() },),
            Ok(DeliveryReceipt::Coalesced {
                replaced_existing: true,
                evicted_oldest: false,
            })
        ));

        drop(wake_rx);
        assert_eq!(
            cache.request("b".to_owned(), ArtQuery::Youtube { id: "b".into() },),
            Err(DeliveryError::Closed)
        );
    }

    #[tokio::test]
    async fn store_processed_center_crops_and_downscales_to_square_jpeg() {
        let dir = temp_dir("square");
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("cover.jpg");

        assert!(store_processed(png_bytes(1200, 800), &path).await);
        let stored = image::open(&path).unwrap();
        assert_eq!((stored.width(), stored.height()), (MAX_DIM, MAX_DIM));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
