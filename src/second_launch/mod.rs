//! Runs before config load and terminal setup; must not write config or enter alternate screen.

pub mod chooser;
pub mod focus;
#[cfg(windows)]
pub mod focus_windows;
pub mod notify_fallback;
pub mod restart;

use crate::remote;
use crate::remote::proto::InstanceFile;
use crate::t;

pub const ALREADY_RUNNING_NOTICE: &str = "ytt is already running.\n  \
                                          Control it:  ytt -r <command>   (e.g. `ytt -r pp`, `ytt -r next`)\n  \
                                          Stop it:     ytt -r quit";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SecondLaunchUx {
    InteractiveChooser,
    FocusAndNotify,
    NoticeOnly,
}

pub fn classify(stdin_tty: bool, stdout_tty: bool, stderr_tty: bool) -> SecondLaunchUx {
    match (stdin_tty, stdout_tty, stderr_tty) {
        (true, true, _) => SecondLaunchUx::InteractiveChooser,
        (false, false, false) => SecondLaunchUx::FocusAndNotify,
        _ => SecondLaunchUx::NoticeOnly,
    }
}

pub enum Outcome {
    Exit,
    Continue {
        remote: Option<Box<remote::RemoteServer>>,
        read_only: bool,
    },
}

pub async fn handle_already_running(shutdown: &crate::player::lifetime::ShutdownLatch) -> Outcome {
    let instance = remote::endpoint::read_current_instance().ok();
    crate::i18n::set_language(crate::config::peek_saved_language());

    use std::io::IsTerminal;
    let ux = classify(
        std::io::stdin().is_terminal(),
        std::io::stdout().is_terminal(),
        std::io::stderr().is_terminal(),
    );
    match ux {
        SecondLaunchUx::NoticeOnly => {
            eprintln!("{ALREADY_RUNNING_NOTICE}");
            Outcome::Exit
        }
        SecondLaunchUx::FocusAndNotify => {
            // Redirected non-GUI jobs (cron/systemd) also have no ttys; skip focus and toast without a display.
            if has_gui_session() {
                let focused = run_focus(instance.as_ref());
                notify_fallback::notify_already_running(instance.as_ref(), focused);
            }
            eprintln!("{ALREADY_RUNNING_NOTICE}");
            Outcome::Exit
        }
        SecondLaunchUx::InteractiveChooser => run_chooser(instance.as_ref(), shutdown).await,
    }
}

fn has_gui_session() -> bool {
    #[cfg(all(unix, not(target_os = "macos")))]
    {
        let set = |k: &str| std::env::var_os(k).is_some_and(|v| !v.is_empty());
        set("DISPLAY") || set("WAYLAND_DISPLAY")
    }
    #[cfg(any(not(unix), target_os = "macos"))]
    {
        true
    }
}

async fn run_chooser(
    instance: Option<&InstanceFile>,
    shutdown: &crate::player::lifetime::ShutdownLatch,
) -> Outcome {
    let owner = match instance.map(|instance| instance.mode) {
        Some(crate::remote::proto::InstanceMode::Daemon) => chooser::OwnerKind::Daemon,
        _ => chooser::OwnerKind::Tui,
    };
    let prompt_shutdown = shutdown.clone();
    let choice = tokio::task::spawn_blocking(move || {
        chooser::prompt(chooser::CHOOSER_TIMEOUT, owner, &prompt_shutdown)
    })
    .await
    .ok()
    .and_then(Result::ok)
    .unwrap_or(chooser::Choice::Quit);
    if shutdown.is_triggered() {
        return Outcome::Exit;
    }
    match choice {
        chooser::Choice::Focus => {
            if run_focus(instance) {
                let _ = chooser::write_status(
                    t!(
                        "Switched to the running player.",
                        "실행 중인 플레이어로 전환했습니다.",
                        "実行中のプレイヤーに切り替えました。"
                    )
                    .to_owned(),
                    shutdown,
                )
                .await;
            } else {
                let _ = chooser::write_status(
                    format!(
                        "{}\n{ALREADY_RUNNING_NOTICE}",
                        t!(
                            "Could not switch to the running player.",
                            "실행 중인 플레이어로 전환하지 못했습니다.",
                            "実行中のプレイヤーに切り替えられませんでした。"
                        )
                    ),
                    shutdown,
                )
                .await;
            }
            Outcome::Exit
        }
        chooser::Choice::Restart => {
            let _ = chooser::write_status(
                t!(
                    "Asking the running player to quit…",
                    "실행 중인 플레이어에 종료를 요청하는 중…",
                    "実行中のプレイヤーに終了を要求しています…"
                )
                .to_owned(),
                shutdown,
            )
            .await;
            if shutdown.is_triggered() {
                return Outcome::Exit;
            }
            match tokio::select! {
                _ = shutdown.wait() => return Outcome::Exit,
                result = restart::restart_into_primary(instance) => result,
            } {
                restart::RestartResult::TookOver { remote } => Outcome::Continue {
                    remote,
                    read_only: false,
                },
                restart::RestartResult::LostRace => {
                    let _ = chooser::write_status(
                        t!(
                            "Another player took over first; leaving it in control.",
                            "다른 플레이어가 먼저 시작되어 그쪽에 제어를 넘깁니다.",
                            "別のプレイヤーが先に引き継いだため、そちらに制御を任せます。"
                        )
                        .to_owned(),
                        shutdown,
                    )
                    .await;
                    Outcome::Exit
                }
                restart::RestartResult::OldOwnerStuck => {
                    let _ = chooser::write_status(
                        t!(
                            "The running player did not exit. Close it manually and run ytt again.",
                            "실행 중인 플레이어가 종료되지 않았습니다. 직접 종료한 뒤 ytt를 다시 실행하세요.",
                            "実行中のプレイヤーが終了しませんでした。手動で終了してから、yttを再度実行してください。"
                        )
                        .to_owned(),
                        shutdown,
                    )
                    .await;
                    Outcome::Exit
                }
            }
        }
        chooser::Choice::NewInstance => {
            let outcome = tokio::select! {
                _ = shutdown.wait() => return Outcome::Exit,
                outcome = remote::bind_or_detect(true) => outcome,
            };
            let remote = match outcome {
                remote::BindOutcome::Bound(server) => Some(server),
                _ => None,
            };
            Outcome::Continue {
                remote,
                read_only: true,
            }
        }
        chooser::Choice::Quit => Outcome::Exit,
    }
}

fn run_focus(instance: Option<&InstanceFile>) -> bool {
    let Some(instance) = instance else {
        return false;
    };
    let plan = focus::focus_plan(instance.host_terminal.as_ref(), Some(instance.app_pid));
    focus::run_ladder(plan)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classification_covers_every_stdio_shape() {
        assert_eq!(
            classify(true, true, true),
            SecondLaunchUx::InteractiveChooser
        );
        assert_eq!(
            classify(true, true, false),
            SecondLaunchUx::InteractiveChooser
        );
        assert_eq!(
            classify(false, false, false),
            SecondLaunchUx::FocusAndNotify
        );
        assert_eq!(classify(true, false, true), SecondLaunchUx::NoticeOnly);
        assert_eq!(classify(true, false, false), SecondLaunchUx::NoticeOnly);
        assert_eq!(classify(false, true, true), SecondLaunchUx::NoticeOnly);
        assert_eq!(classify(false, true, false), SecondLaunchUx::NoticeOnly);
        assert_eq!(classify(false, false, true), SecondLaunchUx::NoticeOnly);
    }
}
