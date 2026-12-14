use super::{JobCtx, JobSpec, TransferDest, TransferSource};
use crate::api::ytmusic::YtMusicApi;
use crate::config::Config;
use crate::spotify::client::SpotifyClient;

pub(super) async fn build(
    spec: &JobSpec,
    cfg: &Config,
    missing_cookie: &str,
) -> Result<JobCtx, String> {
    let needs_spotify = matches!(
        spec.source,
        TransferSource::SpotifyPlaylist { .. } | TransferSource::SpotifyLiked
    ) || matches!(
        spec.dest,
        TransferDest::SpotifyNewPlaylist { .. } | TransferDest::SpotifyMirrorPlaylist { .. }
    );
    let spotify = if needs_spotify {
        Some(
            SpotifyClient::from_saved(cfg.spotify.client_id.as_deref())
                .map_err(|e| e.to_string())?,
        )
    } else {
        None
    };
    let account_op = matches!(spec.source, TransferSource::YtmPlaylist { .. })
        || matches!(
            spec.dest,
            TransferDest::YtmNewPlaylist { .. }
                | TransferDest::YtmExistingPlaylist { .. }
                | TransferDest::YtmLikes
        );
    let ytm = if account_op || matches!(spec.dest, TransferDest::LocalPlaylist { .. }) {
        Some(match cfg.effective_cookie() {
            Some(cookie) => YtMusicApi::from_cookie(&cookie).await.map_err(|e| {
                crate::util::sanitize::sanitize_error_text(format!(
                    "YouTube Music auth failed: {e:#}"
                ))
            })?,
            None if account_op => return Err(missing_cookie.to_owned()),
            None => YtMusicApi::Anonymous,
        })
    } else {
        None
    };
    Ok(JobCtx {
        ytm,
        spotify,
        search_config: cfg.effective_search(),
        market: cfg.spotify.market.clone(),
    })
}

#[cfg(test)]
pub(super) fn file_spec(dest: TransferDest) -> JobSpec {
    JobSpec {
        source: TransferSource::File {
            path: "input.csv".into(),
        },
        dest,
        media_kind: crate::transfer::ImportMediaKind::Track,
        dry_run: false,
        min_score: 0.80,
        take_best: false,
        auto_accept_ambiguous_min_score: None,
        match_policy: crate::transfer::MatchPolicy::Strict,
        allow_user_videos: false,
        cache_mode: crate::transfer::TransferCacheMode::Use,
        rematch: false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::transfer::{FileFormat, actor, cli};

    async fn both(spec: &JobSpec, cfg: &Config) -> [Result<JobCtx, String>; 2] {
        [
            actor::build_ctx(spec, cfg).await,
            cli::build_ctx(spec, cfg).await,
        ]
    }

    fn without_cookie() -> Config {
        Config {
            cookie: None,
            cookies_file: Some(crate::paths::test_base().join("missing-transfer-cookie")),
            ..Config::default()
        }
    }

    #[tokio::test]
    async fn file_export_skips_clients_and_local_matching_uses_anonymous_search() {
        let mut cfg = without_cookie();
        cfg.spotify.market = Some("KR".into());
        cfg.search.source = crate::search_source::SearchSource::SoundCloud;
        cfg.search.audius_app_name = Some("  transfer-test  ".into());
        for dest in [
            TransferDest::File {
                path: "out.csv".into(),
                format: FileFormat::Csv,
            },
            TransferDest::LocalPlaylist {
                name: Some("Imported".into()),
            },
        ] {
            let spec = file_spec(dest);
            for result in both(&spec, &cfg).await {
                let ctx = result.unwrap();
                if matches!(spec.dest, TransferDest::File { .. }) {
                    assert!(ctx.ytm.is_none());
                } else {
                    assert!(matches!(ctx.ytm, Some(YtMusicApi::Anonymous)));
                }
                assert!(ctx.spotify.is_none());
                assert_eq!(ctx.search_config, cfg.effective_search());
                assert_eq!(ctx.market, cfg.spotify.market);
            }
        }
    }

    #[tokio::test]
    async fn account_reads_and_writes_require_a_cookie_even_for_local_matching() {
        let cfg = without_cookie();
        let read = JobSpec {
            source: TransferSource::YtmPlaylist {
                id: "source".into(),
            },
            ..file_spec(TransferDest::LocalPlaylist { name: None })
        };
        for spec in [
            read,
            file_spec(TransferDest::YtmNewPlaylist { name: None }),
            file_spec(TransferDest::YtmExistingPlaylist {
                name: "Existing".into(),
            }),
            file_spec(TransferDest::YtmLikes),
        ] {
            let [actor, cli] = both(&spec, &cfg).await;
            assert_eq!(
                actor.err().as_deref(),
                Some("this needs a YouTube Music cookie — set one in Settings › General")
            );
            assert_eq!(
                cli.err().as_deref(),
                Some(
                    "this needs a YouTube Music cookie — add cookies.txt (or `cookie`) in Settings › General"
                )
            );
        }
    }
}
