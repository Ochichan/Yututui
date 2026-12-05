//! Background post-first-draw startup work polled inside the interactive owner loop.
//!
//! Moving tool probing (`yt-dlp`, `mpv`, JS runtime), download directory scanning, and recorder
//! crash recovery behind the owner loop's `tokio::select!` lets the TUI respond to keypresses
//! immediately after `first_draw` + `terminal_liveness_ready`, even on a cold or fresh profile.

use std::path::PathBuf;

use crate::app::{self, App};
use crate::recorder::job::RecoveryReport;
use crate::{config, deps, library, persist, player, tools};

use super::recorder_status::recorder_capacity_blocked_status;

pub(super) struct AsyncStartupOutcome {
    pub(super) scanned_downloads: Option<library::DownloadScan>,
    pub(super) recorder_supported: bool,
    pub(super) overlap_support: crate::crossfade::OverlapSupport,
    pub(super) missing_tools: Vec<&'static str>,
    pub(super) recorder_report: Option<RecoveryReport>,
}

pub(super) struct AsyncStartup {
    rx: Option<tokio::sync::oneshot::Receiver<AsyncStartupOutcome>>,
    task: Option<tokio::task::JoinHandle<()>>,
}

impl AsyncStartup {
    pub(super) fn spawn(
        tools_cfg: config::ToolsConfig,
        download_dir: PathBuf,
        persistence_read_only: bool,
        shutdown: player::lifetime::ShutdownLatch,
        persist: persist::PersistHandle,
        recorder_rx: Option<tokio::sync::oneshot::Receiver<RecoveryReport>>,
    ) -> Self {
        tools::init_mpv_program(&tools_cfg);
        let (tx, rx) = tokio::sync::oneshot::channel();
        let task = tokio::spawn(async move {
            let tools_and_deps = async {
                tools::refresh_selection(&tools_cfg).await;
                deps::missing()
            };
            let downloads_task =
                tokio::task::spawn_blocking(move || library::scan_downloads(&download_dir));
            let probes_task = tokio::task::spawn_blocking(move || {
                if shutdown.is_triggered() {
                    return (false, crate::crossfade::OverlapSupport::Untried);
                }
                let stream_record = !persistence_read_only
                    && player::mpv::warm_startup_probes(!persistence_read_only);
                let overlap = crate::crossfade::overlap_support();
                let _ = tools::detect_js_runtime();
                persist.warm_process_epoch();
                (stream_record, overlap)
            });
            let recorder_task = async {
                match recorder_rx {
                    Some(rx) => Some(rx.await.unwrap_or_else(|error| RecoveryReport {
                        warnings: vec![format!("recording recovery task stopped: {error}")],
                        admission_uncertain: true,
                        ..Default::default()
                    })),
                    None => None,
                }
            };

            let (missing_tools, scanned_res, probes_res, recorder_report) =
                tokio::join!(tools_and_deps, downloads_task, probes_task, recorder_task);
            let (recorder_supported, overlap_support) =
                probes_res.unwrap_or((false, crate::crossfade::OverlapSupport::Untried));
            let _ = tx.send(AsyncStartupOutcome {
                scanned_downloads: scanned_res.ok(),
                recorder_supported,
                overlap_support,
                missing_tools,
                recorder_report,
            });
        });
        Self {
            rx: Some(rx),
            task: Some(task),
        }
    }

    pub(super) fn is_pending(&self) -> bool {
        self.rx.is_some()
    }

    pub(super) async fn recv(&mut self) -> Option<AsyncStartupOutcome> {
        let rx = self.rx.as_mut()?;
        let outcome = rx.await.ok();
        self.rx = None;
        if let Some(task) = self.task.take() {
            let _ = task.await;
        }
        outcome
    }

    pub(super) async fn cancel_and_join(&mut self) {
        if let Some(mut rx) = self.rx.take() {
            rx.close();
        }
        if let Some(task) = self.task.take() {
            task.abort();
            let _ = task.await;
        }
    }
}

impl Drop for AsyncStartup {
    fn drop(&mut self) {
        if let Some(rx) = self.rx.as_mut() {
            rx.close();
        }
        if let Some(task) = self.task.as_ref() {
            task.abort();
        }
    }
}

pub(super) fn apply_startup_outcome(
    app: &mut App,
    outcome: AsyncStartupOutcome,
    tools_cfg: &config::ToolsConfig,
    persistence_read_only: bool,
) -> Vec<app::Cmd> {
    let mut follow_up_cmds = Vec::new();
    if let Some(scanned) = outcome.scanned_downloads {
        if app.library_ui.downloaded_rev == 0 {
            let scan_truncated = scanned.truncated;
            let scan_limit = scanned.limit;
            app.library_ui.downloaded_rev = app.library_ui.downloaded_rev.wrapping_add(1);
            app.library_ui.downloaded = app.enrich_downloads(scanned.songs);
            if scan_truncated && !persistence_read_only && app.status.text.is_empty() {
                app.status.text = format!(
                    "{} {scan_limit} {}",
                    crate::t!("Showing first", "처음", "先頭"),
                    crate::t!(
                        "download files; more are hidden",
                        "개 다운로드 파일만 표시됨; 일부는 숨김",
                        "件のダウンロードファイルのみ表示; 一部は非表示"
                    )
                );
                app.dirty = true;
            }
        } else {
            // A deletion, completed download, or manual rescan updated `downloaded` while the
            // startup scan was in flight. Preserve those newer edits and schedule a fresh scan.
            follow_up_cmds.push(app::Cmd::Data(app::DataCmd::ScanDownloads(
                app.config.effective_download_dir(),
            )));
        }
    }

    app.recorder.supported = outcome.recorder_supported;
    app.audio.overlap_support = outcome.overlap_support;
    app.enable_runtime_tool_checks();

    let mut missing = outcome.missing_tools;
    if !missing.is_empty() {
        tracing::warn!(missing = ?missing, "required external tools not found on PATH");
        if !persistence_read_only
            && tools_cfg.managed_enabled()
            && tools::ytdlp::asset_name().is_some()
        {
            missing.retain(|bin| *bin != "yt-dlp");
        }
    }
    if !missing.is_empty() {
        app.show_tool_setup(app::ToolSetupContext::Startup, missing);
    }

    if let Some(report) = outcome.recorder_report {
        app.recorder.capacity_blocked = report.capacity_blocked();
        if report.capacity_blocked() {
            app.status.kind = app::StatusKind::Error;
            app.status.text = recorder_capacity_blocked_status(&report);
            app.recorder.health_warning = Some(app.status.text.clone());
            app.recorder.health_sticky = true;
            app.dirty = true;
        } else if !report.warnings.is_empty() {
            tracing::warn!(
                recovered = report.recovered,
                pending = report.pending,
                warnings = ?report.warnings,
                "recording crash recovery completed with warnings"
            );
            app.status.kind = app::StatusKind::Error;
            app.status.text = match crate::i18n::current() {
                crate::i18n::Language::Korean => format!(
                    "녹음 복구: {}개 복구, {}개 대기 — {}",
                    report.recovered, report.pending, report.warnings[0]
                ),
                crate::i18n::Language::Japanese => format!(
                    "録音復旧: {}件復旧, {}件待機 — {}",
                    report.recovered, report.pending, report.warnings[0]
                ),
                _ => format!(
                    "Recording recovery: {} recovered, {} pending — {}",
                    report.recovered, report.pending, report.warnings[0]
                ),
            };
            app.recorder.health_warning = Some(app.status.text.clone());
            app.recorder.health_sticky = true;
            app.dirty = true;
        } else if report.recovered > 0 {
            app.status.kind = app::StatusKind::Info;
            app.status.text = match crate::i18n::current() {
                crate::i18n::Language::Korean => {
                    format!("중단된 녹음 저장 {}개를 복구했어요", report.recovered)
                }
                crate::i18n::Language::Japanese => {
                    format!("中断された録音保存を{}件復旧しました", report.recovered)
                }
                _ => format!("Recovered {} interrupted recording saves", report.recovered),
            };
            app.dirty = true;
        }
    }
    follow_up_cmds
}
