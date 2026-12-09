use yututui::{
    auth_cli,
    cli_capability::{OneShotCommand, collect_lossy_cli_args, interactive_persistence_capability},
    daemon, deck, doctor, i18n, media, persist, player, remote, second_launch,
    terminal_runtime::{self, StartupTrace},
    tools, transfer, tui, update, zoom,
};

use anyhow::Result;
use std::time::{Duration, Instant};

/// Caps `Runtime::drop` wait if a timed-out `spawn_blocking` task outlives owner shutdown.
const RUNTIME_SHUTDOWN_GRACE: Duration = Duration::from_millis(500);

fn merge_terminal_restore(
    runtime_result: Result<()>,
    restore_result: std::io::Result<()>,
) -> Result<()> {
    match (runtime_result, restore_result) {
        (Ok(()), Ok(())) => Ok(()),
        (Err(runtime_error), Ok(())) => Err(runtime_error),
        (Ok(()), Err(restore_error)) => Err(restore_error.into()),
        (Err(runtime_error), Err(restore_error)) => Err(runtime_error.context(format!(
            "bounded terminal restore also failed: {restore_error}"
        ))),
    }
}

fn initialize_cli_persistence(command: OneShotCommand, args: &[String]) -> bool {
    let capability = command.persistence_capability(args);
    if !capability.requires_persistence() {
        return true;
    }
    let initialized = if capability.allows_writes() {
        persist::initialize_persistence_writer(false)
    } else {
        persist::initialize_persistence_reader()
    };
    match initialized {
        Ok(_) => {
            if capability.allows_writes()
                && let Err(error) = persist::preflight_all_startup_stores()
            {
                eprintln!("ytt {}: {error}", command.label());
                return false;
            }
            true
        }
        Err(error) => {
            eprintln!("ytt {}: {error}", command.label());
            false
        }
    }
}

fn initialize_interactive_persistence(
    read_only: bool,
) -> std::io::Result<persist::PersistenceAccess> {
    let capability = interactive_persistence_capability(read_only);
    debug_assert!(capability.requires_persistence());
    if capability.allows_writes() {
        persist::initialize_persistence_writer(false)
    } else {
        // Read-only secondary must never promote to writer even when no primary is alive.
        persist::initialize_persistence_reader()
    }
}

/// Retrying is safe because a failed acquire leaves the process lease uninitialized.
fn initialize_interactive_persistence_with_retry(
    read_only: bool,
    attempts: u32,
) -> std::io::Result<persist::PersistenceAccess> {
    let mut last = None;
    for attempt in 0..attempts.max(1) {
        match initialize_interactive_persistence(read_only) {
            Ok(access) => return Ok(access),
            Err(error) => {
                last = Some(error);
                if attempt + 1 < attempts {
                    std::thread::sleep(Duration::from_millis(300));
                }
            }
        }
    }
    Err(last.expect("at least one attempt always runs"))
}

mod data_cli;
mod server_cli;
mod sync_cli;

fn cli_identity() -> (&'static str, &'static str) {
    match option_env!("CARGO_BIN_NAME") {
        Some("ytt-dev") => ("ytt-dev", concat!(env!("CARGO_PKG_VERSION"), "-dev")),
        _ => ("ytt", env!("CARGO_PKG_VERSION")),
    }
}

fn main() -> Result<()> {
    #[cfg(windows)]
    let pause_after_exit = explorer_double_click_launch();
    let result = run();
    #[cfg(windows)]
    if pause_after_exit {
        pause_explorer_console(&result);
        if result.is_err() {
            std::process::exit(1);
        }
    }
    result
}

fn run() -> Result<()> {
    // Must run before any thread spawns (covers both `ytt` and `__mpv-guardian`).
    yututui::util::process::tune_allocator_for_low_dirty_ram();

    // Private mpv guardian must dispatch before process identity, persistence, runtime, or TTY setup.
    if std::env::args_os().nth(1).as_deref() == Some(std::ffi::OsStr::new("__mpv-guardian")) {
        std::process::exit(player::guardian::run_cli());
    }

    // Must precede any window, media session, or daemon spawn on Windows.
    #[cfg(windows)]
    media::identity::adopt_process_identity();

    let mut new_instance = false;
    if let Some(arg) = std::env::args_os().nth(1) {
        match arg.to_string_lossy().as_ref() {
            "--version" | "-V" => {
                let (bin, version) = cli_identity();
                println!("{bin} {version}");
                return Ok(());
            }
            "--help" | "-h" => {
                let (bin, version) = cli_identity();
                println!("{bin} {version}");
                println!();
                println!("Usage: {bin} [OPTIONS]");
                println!("       {bin} -r <command>     Control a running instance");
                println!("       {bin} daemon <command> Manage the headless music daemon");
                println!("       {bin} deck [options]   Open the compact side-pane player deck");
                println!("       {bin} auth <service>   Connect Last.fm / ListenBrainz / Spotify");
                println!(
                    "       {bin} transfer <cmd>   Import/export playlists (Spotify ↔ YTM ↔ files)"
                );
                println!("       {bin} data <cmd>       Export portable personal data");
                println!("       {bin} sync <cmd>       Encrypted personal-state sync");
                println!("       {bin} server <cmd>     Connect an OpenSubsonic music server");
                println!("       {bin} doctor [-v]      Check your environment and exit");
                println!("       {bin} doctor audio [-v]");
                println!("       {bin} doctor privacy [--cleanup]");
                println!("       {bin} doctor terminal --json");
                println!("                             Report terminal capability hints");
                println!(
                    "       {bin} tools <cmd>      Manage the app-managed yt-dlp (status, update)"
                );
                println!();
                println!("Launch the terminal YouTube Music player.");
                println!();
                println!("Options:");
                println!(
                    "  -r, --remote <command>   Send a command to a running instance (see `ytt -r --help`)"
                );
                println!(
                    "      --new-instance       Start a second player even if one is already running"
                );
                println!("  -V, --version            Print version and exit");
                println!("  -h, --help               Print this help and exit");
                return Ok(());
            }
            "-r" | "--remote" => {
                let rest = collect_lossy_cli_args(std::env::args_os().skip(2));
                std::process::exit(remote::client::run(&rest));
            }
            "daemon" => {
                let rest = collect_lossy_cli_args(std::env::args_os().skip(2));
                std::process::exit(daemon::run_cli(&rest));
            }
            "deck" => {
                let rest = collect_lossy_cli_args(std::env::args_os().skip(2));
                std::process::exit(deck::run_cli(&rest));
            }
            "auth" => {
                let rest = collect_lossy_cli_args(std::env::args_os().skip(2));
                if !initialize_cli_persistence(OneShotCommand::Auth, &rest) {
                    std::process::exit(1);
                }
                std::process::exit(auth_cli::run(&rest));
            }
            "transfer" => {
                let rest = collect_lossy_cli_args(std::env::args_os().skip(2));
                if !initialize_cli_persistence(OneShotCommand::Transfer, &rest) {
                    std::process::exit(1);
                }
                std::process::exit(transfer::cli::run(&rest));
            }
            "data" => {
                let rest = collect_lossy_cli_args(std::env::args_os().skip(2));
                std::process::exit(data_cli::run(&rest));
            }
            "sync" => {
                let rest = collect_lossy_cli_args(std::env::args_os().skip(2));
                std::process::exit(sync_cli::run(&rest));
            }
            "server" => {
                let rest = collect_lossy_cli_args(std::env::args_os().skip(2));
                std::process::exit(server_cli::run(&rest));
            }
            "--new-instance" => new_instance = true,
            "doctor" => {
                let rest = collect_lossy_cli_args(std::env::args_os().skip(2));
                if !initialize_cli_persistence(OneShotCommand::Doctor, &rest) {
                    std::process::exit(1);
                }
                std::process::exit(doctor::run_with_args(&rest));
            }
            "tools" => {
                let rest = collect_lossy_cli_args(std::env::args_os().skip(2));
                if !initialize_cli_persistence(OneShotCommand::Tools, &rest) {
                    std::process::exit(1);
                }
                std::process::exit(tools::cli::run(&rest));
            }
            "update" => {
                let rest = collect_lossy_cli_args(std::env::args_os().skip(2));
                if !initialize_cli_persistence(OneShotCommand::Update, &rest) {
                    std::process::exit(1);
                }
                std::process::exit(update::cli::run(&rest));
            }
            // Hidden Windows installer hook (`install.ps1`/Scoop) to register AppUserModelId.
            "register-media-identity" => {
                let rest = collect_lossy_cli_args(std::env::args_os().skip(2));
                std::process::exit(media::identity::register_cli(&rest));
            }
            _ => {}
        }
    }

    let mut startup = StartupTrace::from_env();
    startup.mark("args_parsed");

    // Release uses 512 KiB worker stacks for low RSS; debug keeps 2 MiB because unoptimized
    // yt-dlp search futures overflow 512 KiB.
    let worker_stack = if cfg!(debug_assertions) {
        2 * 1024 * 1024
    } else {
        512 * 1024
    };
    let rt = tokio::runtime::Builder::new_multi_thread()
        .worker_threads(2)
        .thread_stack_size(worker_stack)
        .enable_all()
        .build()?;
    startup.mark("runtime_built");
    let result = rt.block_on(async_main(new_instance, startup));
    rt.shutdown_timeout(RUNTIME_SHUTDOWN_GRACE);
    result
}

#[cfg(windows)]
fn explorer_double_click_launch() -> bool {
    use sysinfo::{Pid, ProcessesToUpdate, System};

    if std::env::args_os().count() != 1 {
        return false;
    }
    let mut system = System::new();
    let current = Pid::from_u32(std::process::id());
    system.refresh_processes(ProcessesToUpdate::Some(&[current]), true);
    let Some(parent) = system.process(current).and_then(sysinfo::Process::parent) else {
        return false;
    };
    system.refresh_processes(ProcessesToUpdate::Some(&[parent]), true);
    let parent_name = system
        .process(parent)
        .map(|process| process.name().to_string_lossy().into_owned());
    should_pause_explorer_launch(1, parent_name.as_deref())
}

#[cfg(any(windows, test))]
fn should_pause_explorer_launch(argument_count: usize, parent_name: Option<&str>) -> bool {
    argument_count == 1 && parent_name.is_some_and(|name| name.eq_ignore_ascii_case("explorer.exe"))
}

#[cfg(windows)]
fn pause_explorer_console(result: &Result<()>) {
    use std::io::Write;

    if let Err(error) = result {
        eprintln!("YuTuTui! could not start / 시작하지 못했습니다: {error:#}");
    } else {
        println!("YuTuTui! closed / YuTuTui!가 종료되었습니다.");
    }
    print!("Press Enter to close this window / 창을 닫으려면 Enter를 누르세요: ");
    let _ = std::io::stdout().flush();
    let mut input = String::new();
    let _ = std::io::stdin().read_line(&mut input);
}

async fn async_main(new_instance: bool, mut startup: StartupTrace) -> Result<()> {
    // Install signal handlers before any chooser or probe enters raw mode, and retain this
    // owner through final restore so escalation state is not reset during teardown.
    let terminal_signals = terminal_runtime::InteractiveSignals::install()?;
    let early_shutdown = terminal_signals.shutdown_latch();

    // Run single-instance check before terminal setup and before config loaders can migrate state.
    let (remote, read_only, via_restart) = match remote::bind_or_detect(new_instance).await {
        remote::BindOutcome::AlreadyRunning => {
            match second_launch::handle_already_running(&early_shutdown).await {
                second_launch::Outcome::Exit => {
                    terminal_signals.shutdown().await;
                    return Ok(());
                }
                second_launch::Outcome::Continue { remote, read_only } => {
                    (remote.map(|server| *server), read_only, !read_only)
                }
            }
        }
        remote::BindOutcome::Bound(server) => (Some(*server), new_instance, false),
        remote::BindOutcome::Unavailable => (None, new_instance, false),
    };
    if terminal_signals.shutdown_requested() {
        terminal_signals.shutdown().await;
        return Ok(());
    }
    let remote = remote.map(|server| {
        #[cfg_attr(not(windows), allow(unused_mut))]
        let mut hint = remote::proto::HostTerminalHint::capture_from_env();
        #[cfg(windows)]
        {
            hint.console_hwnd = second_launch::focus_windows::console_hwnd();
            hint.terminal_host_pid = second_launch::focus_windows::terminal_host_pid();
        }
        server.with_host_terminal(hint)
    });
    startup.mark("remote_bound");
    let owner_probe = terminal_runtime::StartupOwnerProbe::start();

    // Acquire the writer lease before `Config::load` can migrate state; restart retries while
    // a previous owner finishes flushing behind its released socket.
    let persistence_access = if via_restart {
        initialize_interactive_persistence_with_retry(read_only, 10)?
    } else {
        initialize_interactive_persistence(read_only)?
    };
    let (cfg, persistent_state) = persist::load_verified_startup_state()?;
    startup.mark("config_loaded");
    i18n::set_language(cfg.effective_language());
    let mouse = cfg.effective_mouse();
    terminal_signals.set_mouse(mouse);
    if terminal_signals.shutdown_requested() {
        terminal_signals.shutdown().await;
        return Ok(());
    }
    // Verify stdin/stdout share a TTY before probes change termios or write queries.
    tui::preflight_interactive_terminal()?;
    // Probe graphics protocol before `tui::init` (avoids polluting alt-screen or racing the
    // event loop); runs unconditionally because About uses native rendering even with art off.
    let terminal_negotiation_deadline = Instant::now() + terminal_runtime::STARTUP_OUTPUT_TIMEOUT;
    let art_picker = match terminal_runtime::build_art_picker_with_access_until_bounded(
        &persistence_access,
        terminal_negotiation_deadline,
        terminal_signals.shutdown_latch(),
        terminal_signals.query_cancellation(),
    )
    .await
    {
        Ok(picker) => Some(picker),
        Err(_) if terminal_signals.shutdown_requested() => {
            terminal_signals.shutdown().await;
            return Ok(());
        }
        Err(error) => return Err(error.into()),
    };
    startup.mark("art_picker_ready");
    if terminal_signals.shutdown_requested() {
        terminal_signals.shutdown().await;
        return Ok(());
    }
    let zoom = zoom::ZoomHandle::default();
    let (mut terminal, keyboard_input_mode) =
        match tui::init_until(mouse, zoom.clone(), terminal_negotiation_deadline) {
            Ok(initialized) => initialized,
            Err(_) if terminal_signals.shutdown_requested() => {
                terminal_signals.shutdown().await;
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
    startup.mark("terminal_ready");
    if terminal_signals.shutdown_requested() {
        drop(terminal);
        let restored = tui::restore(mouse);
        terminal_signals.shutdown().await;
        return restored.map_err(Into::into);
    }
    let runtime_shutdown = terminal_signals.shutdown_latch();
    let result = terminal_runtime::run(
        &mut terminal,
        terminal_runtime::TerminalStartupState::new(
            cfg,
            persistent_state,
            persistence_access,
            keyboard_input_mode,
            runtime_shutdown,
        ),
        art_picker,
        remote,
        startup,
        zoom,
        cli_identity().1,
        owner_probe,
    )
    .await;
    // Drop first so `AppTerminal`'s fence discards Ratatui teardown writes before `tui::restore`.
    drop(terminal);
    let restored = tui::restore(mouse);
    terminal_signals.shutdown().await;
    merge_terminal_restore(result, restored)
}

#[cfg(test)]
mod tests {
    use super::*;
    use yututui::cli_capability::CliPersistenceCapability;

    #[test]
    fn ordinary_interactive_owner_requests_the_writer_capability() {
        assert_eq!(
            interactive_persistence_capability(false),
            CliPersistenceCapability::Writer
        );
    }

    #[test]
    fn terminal_restore_failure_is_returned_without_hiding_a_runtime_failure() {
        let restore_only = merge_terminal_restore(
            Ok(()),
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "normal terminal restore timed out at leave-alt",
            )),
        )
        .unwrap_err();
        assert!(restore_only.to_string().contains("leave-alt"));

        let combined = merge_terminal_restore(
            Err(anyhow::anyhow!("primary terminal liveness failure")),
            Err(std::io::Error::new(
                std::io::ErrorKind::TimedOut,
                "restore phase timed out",
            )),
        )
        .unwrap_err();
        assert_eq!(
            combined.to_string(),
            "bounded terminal restore also failed: restore phase timed out"
        );
        assert!(format!("{combined:#}").contains("primary terminal liveness failure"));
    }

    #[test]
    fn explorer_double_click_pause_policy_is_narrow() {
        assert!(should_pause_explorer_launch(1, Some("explorer.exe")));
        assert!(should_pause_explorer_launch(1, Some("EXPLORER.EXE")));
        assert!(!should_pause_explorer_launch(2, Some("explorer.exe")));
        assert!(!should_pause_explorer_launch(
            1,
            Some("WindowsTerminal.exe")
        ));
        assert!(!should_pause_explorer_launch(1, None));
    }
}
