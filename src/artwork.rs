use std::path::PathBuf;

use image::DynamicImage;
use tokio::sync::watch;

use crate::config::AlbumArtQuality;
use crate::util::delivery::{DeliveryError, DeliveryReceipt, DeliveryResult};
use crate::util::http;

const HIGH_MAX_DIM: u32 = 768;
const STANDARD_MAX_DIM: u32 = 640;
const REMOTE_ART_MAX_BYTES: usize = 5 * 1024 * 1024;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ArtSource {
    Remote {
        video_id: String,
        quality: AlbumArtQuality,
    },
    /// Opaque IDs only; credentials and origin stay in the server actor.
    OpenSubsonic {
        item: crate::open_subsonic::OpenSubsonicItemRef,
        cover_art_id: crate::open_subsonic::CoverArtId,
        quality: AlbumArtQuality,
    },
    Local(PathBuf),
}

#[derive(Clone)]
pub enum ArtworkCmd {
    Fetch { video_id: String, source: ArtSource },
}

pub enum ArtworkEvent {
    Result {
        video_id: String,
        quality: Option<AlbumArtQuality>,
        image: Option<DynamicImage>,
    },
}

pub struct ArtworkHandle {
    tx: watch::Sender<Option<ArtworkCmd>>,
}

impl ArtworkHandle {
    pub fn fetch(&self, video_id: String, source: ArtSource) -> DeliveryResult {
        self.tx
            .send(Some(ArtworkCmd::Fetch { video_id, source }))
            .map(|()| DeliveryReceipt::Enqueued)
            .map_err(|_| DeliveryError::Closed)
    }
}

pub fn spawn<F>(emit: F) -> ArtworkHandle
where
    F: Fn(ArtworkEvent) + Send + Sync + 'static,
{
    let (tx, rx) = watch::channel(None);
    tokio::spawn(run_actor(rx, emit));
    ArtworkHandle { tx }
}

async fn run_actor<F>(mut rx: watch::Receiver<Option<ArtworkCmd>>, emit: F)
where
    F: Fn(ArtworkEvent) + Send + Sync + 'static,
{
    // Lazily build the TLS client so disabled or local-only art skips OpenSSL/CA-store init.
    let mut client: Option<Option<reqwest::Client>> = None;

    while rx.changed().await.is_ok() {
        let Some(cmd) = rx.borrow_and_update().clone() else {
            continue;
        };
        let ArtworkCmd::Fetch { video_id, source } = cmd;
        let (bytes, max_dimension, quality) = match source {
            ArtSource::Remote {
                video_id: id,
                quality,
            } => {
                let client = client.get_or_insert_with(|| {
                    match http::build_no_redirect_client(
                        "yututui/1 (https://github.com/Ochichan/Yututui)",
                        std::time::Duration::from_secs(8),
                    ) {
                        Ok(client) => Some(client),
                        Err(error) => {
                            tracing::warn!(%error, "remote artwork disabled: could not build bounded HTTP client");
                            None
                        }
                    }
                });
                (
                    match client.as_ref() {
                        Some(client) => fetch_remote(client, &id, quality).await,
                        None => None,
                    },
                    remote_max_dimension(quality),
                    Some(quality),
                )
            }
            ArtSource::OpenSubsonic {
                item,
                cover_art_id,
                quality,
            } => (
                match crate::open_subsonic::current_handle() {
                    Some(handle) => handle
                        .cover_art(item, cover_art_id)
                        .await
                        .ok()
                        .flatten()
                        .map(|payload| payload.bytes),
                    None => None,
                },
                remote_max_dimension(quality),
                Some(quality),
            ),
            ArtSource::Local(path) => (fetch_local(path).await, Some(HIGH_MAX_DIM), None),
        };
        let image = match bytes {
            Some(b) => decode_scaled(b, max_dimension).await,
            None => None,
        };
        tracing::info!(video_id = %video_id, found = image.is_some(), "artwork");
        emit(ArtworkEvent::Result {
            video_id,
            quality,
            image,
        });
    }
}

fn remote_candidates(quality: AlbumArtQuality) -> &'static [&'static str] {
    match quality {
        AlbumArtQuality::Standard => &["sddefault", "hqdefault"],
        AlbumArtQuality::High | AlbumArtQuality::Original => {
            &["maxresdefault", "sddefault", "hqdefault"]
        }
    }
}

fn remote_max_dimension(quality: AlbumArtQuality) -> Option<u32> {
    match quality {
        AlbumArtQuality::Standard => Some(STANDARD_MAX_DIM),
        AlbumArtQuality::High => Some(HIGH_MAX_DIM),
        AlbumArtQuality::Original => None,
    }
}

async fn fetch_remote(
    client: &reqwest::Client,
    video_id: &str,
    quality: AlbumArtQuality,
) -> Option<Vec<u8>> {
    for candidate in remote_candidates(quality) {
        let url = format!("https://i.ytimg.com/vi/{video_id}/{candidate}.jpg");
        if let Ok(resp) = client.get(&url).send().await
            && !resp.status().is_redirection()
            && let Ok(resp) = resp.error_for_status()
            && let Ok(bytes) = http::read_response_limited(resp, REMOTE_ART_MAX_BYTES).await
            && !bytes.is_empty()
        {
            return Some(bytes);
        }
    }
    None
}

async fn fetch_local(path: PathBuf) -> Option<Vec<u8>> {
    crate::util::blocking::spawn_io(move || local_cover_bytes(&path))
        .await
        .ok()
        .flatten()
}

fn local_cover_bytes(path: &std::path::Path) -> Option<Vec<u8>> {
    crate::util::art::local_cover_bytes(path)
}

async fn decode_scaled(bytes: Vec<u8>, max_dimension: Option<u32>) -> Option<DynamicImage> {
    crate::util::blocking::spawn_cpu(move || {
        let img = crate::util::art::decode_untrusted(&bytes)?;
        Some(match max_dimension {
            Some(max) if img.width() > max || img.height() > max => {
                img.resize(max, max, image::imageops::FilterType::Triangle)
            }
            _ => img,
        })
    })
    .await
    .ok()
    .flatten()
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::time::Duration;

    fn png_bytes(width: u32, height: u32) -> Vec<u8> {
        let img = image::RgbImage::from_pixel(width, height, image::Rgb([12, 34, 56]));
        let mut out = Cursor::new(Vec::new());
        DynamicImage::ImageRgb8(img)
            .write_to(&mut out, image::ImageFormat::Png)
            .unwrap();
        out.into_inner()
    }

    #[tokio::test]
    async fn decode_scaled_sizes_images_by_the_selected_dimension() {
        let cases = [
            (
                "small image keeps its size",
                (64, 32),
                Some(HIGH_MAX_DIM),
                (64, 32),
            ),
            (
                "large image downscales to the selected dimension",
                (1024, 512),
                Some(HIGH_MAX_DIM),
                (HIGH_MAX_DIM, HIGH_MAX_DIM / 2),
            ),
            (
                "standard quality caps the longest side at 640px",
                (960, 480),
                Some(STANDARD_MAX_DIM),
                (640, 320),
            ),
            (
                "original quality preserves source dimensions",
                (1024, 512),
                None,
                (1024, 512),
            ),
        ];
        for (label, (width, height), max_dim, want) in cases {
            let img = decode_scaled(png_bytes(width, height), max_dim)
                .await
                .unwrap();

            assert_eq!((img.width(), img.height()), want, "{label}");
        }
    }

    #[test]
    fn remote_quality_tiers_choose_expected_sources_and_caps() {
        assert_eq!(
            remote_candidates(AlbumArtQuality::Standard),
            ["sddefault", "hqdefault"]
        );
        assert_eq!(
            remote_candidates(AlbumArtQuality::High),
            ["maxresdefault", "sddefault", "hqdefault"]
        );
        assert_eq!(
            remote_candidates(AlbumArtQuality::Original),
            ["maxresdefault", "sddefault", "hqdefault"]
        );
        assert_eq!(remote_max_dimension(AlbumArtQuality::Standard), Some(640));
        assert_eq!(remote_max_dimension(AlbumArtQuality::High), Some(768));
        assert_eq!(remote_max_dimension(AlbumArtQuality::Original), None);
    }

    #[tokio::test]
    async fn actor_emits_none_for_missing_local_artwork() {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        let handle = spawn(move |event| {
            tx.send(event).unwrap();
        });

        assert!(
            handle
                .fetch(
                    "missing-local".to_owned(),
                    ArtSource::Local(
                        std::env::temp_dir()
                            .join(format!("yututui-missing-artwork-{}", std::process::id())),
                    ),
                )
                .is_ok()
        );
        drop(handle);

        let event = tokio::time::timeout(Duration::from_secs(2), rx.recv())
            .await
            .expect("actor should emit a result")
            .expect("result channel should stay open until emit");
        match event {
            ArtworkEvent::Result {
                video_id,
                quality,
                image,
            } => {
                assert_eq!(video_id, "missing-local");
                assert_eq!(quality, None);
                assert!(image.is_none());
            }
        }
    }
}
