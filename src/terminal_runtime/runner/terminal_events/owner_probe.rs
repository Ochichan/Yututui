use std::ffi::OsString;
use std::io;
use std::time::{Duration, Instant};

pub(super) use crate::terminal_policy::OWNER_PROBE_TIMEOUT;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum OwnerProbeDomain {
    Environment,
    Tmux,
    Masil,
    Screen,
    Zellij,
}

#[derive(Debug)]
pub(super) enum OwnerProbeCheck {
    /// Not treated as `Alive`; only CPR or input clears transport suspicion.
    Direct,
    Layers(Vec<OwnerLayerCheck>),
}

#[derive(Debug)]
pub(super) struct OwnerLayerCheck {
    pub(super) domain: OwnerProbeDomain,
    pub(super) result: io::Result<()>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TerminalOwnerProbe {
    Direct,
    Layers(Vec<TerminalOwnerLayer>),
    Unsupported { reason: String },
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) enum TerminalOwnerLayer {
    Tmux { pane: OsString },
    Masil { pane: OsString },
    Screen { session: OsString },
    Zellij { session: OsString },
}

pub(super) struct OwnerProbePreflight {
    handle: Option<std::thread::JoinHandle<OwnerProbeCheck>>,
}

impl OwnerProbePreflight {
    pub(super) fn start() -> Self {
        let probe = TerminalOwnerProbe::detect_with(|key| std::env::var_os(key));
        if !matches!(probe, TerminalOwnerProbe::Layers(_)) {
            return Self { handle: None };
        }
        let handle = std::thread::Builder::new()
            .name("ytt-owner-probe-preflight".to_owned())
            .stack_size(256 * 1024)
            .spawn(move || probe.check())
            .ok();
        Self { handle }
    }

    pub(super) fn take_result(&mut self) -> Option<OwnerProbeCheck> {
        self.handle.take().and_then(|handle| handle.join().ok())
    }
}

impl TerminalOwnerProbe {
    pub(super) fn detect_with(mut env: impl FnMut(&str) -> Option<OsString>) -> Self {
        let term = env("TERM")
            .unwrap_or_default()
            .to_string_lossy()
            .to_ascii_lowercase();
        let zellij_marker = env("ZELLIJ");
        let zellij_session = env("ZELLIJ_SESSION_NAME").filter(|value| !value.is_empty());
        let tmux_marker = env("TMUX");
        let tmux_pane = env("TMUX_PANE").filter(|value| !value.is_empty());
        let screen_session = env("STY");

        let mut layers = Vec::with_capacity(3);
        let mut incomplete = Vec::new();
        if zellij_marker.is_some() || zellij_session.is_some() {
            match zellij_session {
                Some(session) => layers.push(TerminalOwnerLayer::Zellij { session }),
                None => incomplete.push(
                    "Zellij was detected without ZELLIJ_SESSION_NAME, so client attachment cannot be verified",
                ),
            }
        }
        if tmux_marker.is_some() || tmux_pane.is_some() {
            let is_masil = tmux_marker
                .as_deref()
                .is_some_and(crate::terminal_policy::is_masil_tmux_os);
            match tmux_pane {
                Some(pane) if is_masil => layers.push(TerminalOwnerLayer::Masil { pane }),
                Some(pane) => layers.push(TerminalOwnerLayer::Tmux { pane }),
                None if is_masil => incomplete.push(
                    "masil was detected without TMUX_PANE, so client attachment cannot be verified",
                ),
                None => incomplete.push(
                    "tmux was detected without TMUX_PANE, so client attachment cannot be verified",
                ),
            }
        }
        match screen_session {
            Some(session) if !session.is_empty() => {
                layers.push(TerminalOwnerLayer::Screen { session });
            }
            Some(_) => incomplete.push(
                "GNU screen was detected without a non-empty STY, so client attachment cannot be verified",
            ),
            None => {}
        }

        if !incomplete.is_empty() {
            return Self::Unsupported {
                reason: incomplete.join("; "),
            };
        }
        if !layers.is_empty() {
            // Check every inherited multiplexer layer because inner tmux/Zellij synthesize CPR even after
            // an outer detach. Ignore `TERM` (tmux sets `screen-*` without a GNU screen layer).
            return Self::Layers(layers);
        }

        if term.starts_with("tmux") {
            Self::Unsupported {
                reason: "a tmux-compatible terminal was detected without TMUX_PANE, so client attachment cannot be verified"
                    .to_owned(),
            }
        } else if term.starts_with("screen") {
            Self::Unsupported {
                reason: "a screen-compatible multiplexer was detected without STY, so client attachment cannot be verified"
                    .to_owned(),
            }
        } else {
            Self::Direct
        }
    }

    pub(super) fn check(&self) -> OwnerProbeCheck {
        match self {
            Self::Direct => OwnerProbeCheck::Direct,
            Self::Unsupported { reason } => OwnerProbeCheck::Layers(vec![OwnerLayerCheck {
                domain: OwnerProbeDomain::Environment,
                result: Err(io::Error::new(io::ErrorKind::Unsupported, reason.clone())),
            }]),
            Self::Layers(layers) => {
                let results = self.collect_layers_with(
                    OWNER_PROBE_TIMEOUT,
                    TerminalOwnerLayer::check_attached_until,
                );
                OwnerProbeCheck::Layers(
                    layers
                        .iter()
                        .zip(results)
                        .map(|(layer, result)| OwnerLayerCheck {
                            domain: layer.domain(),
                            result,
                        })
                        .collect(),
                )
            }
        }
    }

    #[cfg(test)]
    fn check_layers_with<F>(&self, timeout: Duration, check: F) -> io::Result<()>
    where
        F: Fn(&TerminalOwnerLayer, Instant) -> io::Result<()> + Sync,
    {
        match self {
            Self::Direct => return Ok(()),
            Self::Unsupported { reason } => {
                return Err(io::Error::new(io::ErrorKind::Unsupported, reason.clone()));
            }
            Self::Layers(_) => {}
        }
        for result in self.collect_layers_with(timeout, check) {
            result?;
        }
        Ok(())
    }

    fn collect_layers_with<F>(&self, timeout: Duration, check: F) -> Vec<io::Result<()>>
    where
        F: Fn(&TerminalOwnerLayer, Instant) -> io::Result<()> + Sync,
    {
        let layers = match self {
            Self::Layers(layers) => layers,
            _ => return Vec::new(),
        };
        let deadline = Instant::now() + timeout;
        if let [layer] = layers.as_slice() {
            return vec![check(layer, deadline)];
        }

        // Run nested layer probes concurrently under one 500 ms deadline while preserving layer order.
        std::thread::scope(|scope| {
            let check = &check;
            layers
                .iter()
                .map(|layer| scope.spawn(move || check(layer, deadline)))
                .collect::<Vec<_>>()
                .into_iter()
                .map(|handle| {
                    handle.join().unwrap_or_else(|_| {
                        Err(io::Error::other(
                            "terminal multiplexer attachment query panicked",
                        ))
                    })
                })
                .collect()
        })
    }
}

impl TerminalOwnerLayer {
    fn domain(&self) -> OwnerProbeDomain {
        match self {
            Self::Tmux { .. } => OwnerProbeDomain::Tmux,
            Self::Masil { .. } => OwnerProbeDomain::Masil,
            Self::Screen { .. } => OwnerProbeDomain::Screen,
            Self::Zellij { .. } => OwnerProbeDomain::Zellij,
        }
    }

    fn check_attached_until(&self, deadline: Instant) -> io::Result<()> {
        let timeout = deadline
            .checked_duration_since(Instant::now())
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::TimedOut,
                    "terminal multiplexer attachment queries exceeded their shared deadline",
                )
            })?;
        if timeout.is_zero() {
            return Err(io::Error::new(
                io::ErrorKind::TimedOut,
                "terminal multiplexer attachment queries exceeded their shared deadline",
            ));
        }

        match self {
            Self::Masil { pane } => {
                check_tmux_compatible_attached("masil", "masil attachment query", pane, timeout)
            }
            Self::Tmux { pane } => {
                let args = tmux_list_clients_args(pane);
                match run_command_bounded("tmux", &args, timeout) {
                    Ok(output) if output.status.success() => {
                        parse_tmux_client_listing("tmux", &output.stdout)
                    }
                    Ok(output) => {
                        let primary = command_failure("tmux attachment query", &output);
                        if stderr_has_protocol_mismatch(&output.stderr)
                            && let Some(remaining) = remaining_budget(deadline)
                        {
                            match check_tmux_compatible_attached(
                                "masil",
                                "masil attachment query",
                                pane,
                                remaining,
                            ) {
                                Ok(()) => return Ok(()),
                                Err(err) if err.kind() == io::ErrorKind::BrokenPipe => {
                                    return Err(err);
                                }
                                Err(_) => {}
                            }
                        }
                        Err(primary)
                    }
                    Err(primary) => {
                        if let Some(remaining) = remaining_budget(deadline) {
                            match check_tmux_compatible_attached(
                                "masil",
                                "masil attachment query",
                                pane,
                                remaining,
                            ) {
                                Ok(()) => return Ok(()),
                                Err(err) if err.kind() == io::ErrorKind::BrokenPipe => {
                                    return Err(err);
                                }
                                Err(_) => {}
                            }
                        }
                        Err(primary)
                    }
                }
            }
            Self::Screen { session } => {
                let args = [OsString::from("-ls"), session.clone()];
                let output = run_command_bounded("screen", &args, timeout)?;
                if !output.status.success() {
                    return Err(command_failure("GNU screen attachment query", &output));
                }
                let mut listing = output.stdout;
                listing.extend_from_slice(&output.stderr);
                match screen_session_attached(&listing, session) {
                    Some(true) => Ok(()),
                    Some(false) => Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "the GNU screen session has no attached clients",
                    )),
                    None => Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "GNU screen did not report an attachment state for the current session",
                    )),
                }
            }
            Self::Zellij { session } => {
                let args = [
                    OsString::from("--session"),
                    session.clone(),
                    OsString::from("action"),
                    OsString::from("list-clients"),
                ];
                let output = run_command_bounded("zellij", &args, timeout)?;
                if !output.status.success() {
                    return Err(command_failure(
                        "Zellij client query (requires Zellij 0.40.1 or newer)",
                        &output,
                    ));
                }
                match zellij_has_attached_client(&output.stdout) {
                    Some(true) => Ok(()),
                    Some(false) => Err(io::Error::new(
                        io::ErrorKind::BrokenPipe,
                        "the Zellij session has no attached clients",
                    )),
                    None => Err(io::Error::new(
                        io::ErrorKind::InvalidData,
                        "Zellij returned an invalid client listing",
                    )),
                }
            }
        }
    }
}

struct CommandOutput {
    status: std::process::ExitStatus,
    stdout: Vec<u8>,
    stderr: Vec<u8>,
}

fn tmux_list_clients_args(pane: &OsString) -> [OsString; 5] {
    [
        OsString::from("list-clients"),
        OsString::from("-t"),
        pane.clone(),
        OsString::from("-F"),
        OsString::from("#{client_control_mode}\t#{client_termname}"),
    ]
}

fn remaining_budget(deadline: Instant) -> Option<Duration> {
    deadline
        .checked_duration_since(Instant::now())
        .filter(|remaining| !remaining.is_zero())
}

fn stderr_has_protocol_mismatch(stderr: &[u8]) -> bool {
    String::from_utf8_lossy(stderr)
        .to_ascii_lowercase()
        .contains("protocol version mismatch")
}

fn parse_tmux_client_listing(program: &str, stdout: &[u8]) -> io::Result<()> {
    match tmux_has_attached_client(stdout) {
        Some(true) => Ok(()),
        Some(false) => Err(io::Error::new(
            io::ErrorKind::BrokenPipe,
            format!("the {program} session has no attached terminal clients"),
        )),
        None => Err(io::Error::new(
            io::ErrorKind::InvalidData,
            format!("{program} returned an invalid client listing"),
        )),
    }
}

fn check_tmux_compatible_attached(
    program: &str,
    label: &str,
    pane: &OsString,
    timeout: Duration,
) -> io::Result<()> {
    let args = tmux_list_clients_args(pane);
    let output = run_command_bounded(program, &args, timeout)?;
    if !output.status.success() {
        return Err(command_failure(label, &output));
    }
    parse_tmux_client_listing(program, &output.stdout)
}

fn run_command_bounded(
    program: &str,
    args: &[OsString],
    timeout: Duration,
) -> io::Result<CommandOutput> {
    use std::process::{Command, Stdio};

    // Drain concurrently in an isolated process group/Job so child output cannot pin the worker.
    let mut command = Command::new(program);
    command.args(args).stdin(Stdio::null());
    let output = crate::util::process::std_output_limited(
        command,
        crate::util::process::ProcessProfile::YtDlp,
        timeout,
        64 * 1024,
    )
    .map_err(|_error| {
        io::Error::other(format!(
            "{program} attachment query failed or exceeded its bound"
        ))
    })?;
    Ok(CommandOutput {
        status: output.status,
        stdout: output.stdout,
        stderr: output.stderr_tail,
    })
}

fn command_failure(label: &str, output: &CommandOutput) -> io::Error {
    // Expose only the layer label and exit status on failure; never leak raw CLI stdout/stderr.
    io::Error::other(format!("{label} failed with {}", output.status))
}

fn screen_session_attached(listing: &[u8], session: &OsString) -> Option<bool> {
    let session = session.to_string_lossy();
    String::from_utf8_lossy(listing).lines().find_map(|line| {
        // Exact socket token match avoids substring collisions like `9123.music` matching `123.music`.
        if line.split_whitespace().next()? != session.as_ref() {
            return None;
        }
        let status = line
            .rsplit_once('(')
            .and_then(|(_, tail)| tail.split_once(')'))
            .map(|(status, _)| status.trim().to_ascii_lowercase())?;
        if status.contains("detached") {
            Some(false)
        } else if status.contains("attached") || status.contains("multi") {
            Some(true)
        } else {
            None
        }
    })
}

fn tmux_has_attached_client(listing: &[u8]) -> Option<bool> {
    let listing = std::str::from_utf8(listing).ok()?;
    let mut has_attached_client = false;
    for line in listing.lines().filter(|line| !line.trim().is_empty()) {
        let mut fields = line.split('\t');
        let control_mode = fields.next()?;
        let termname = fields.next()?;
        if fields.next().is_some() {
            return None;
        }
        match control_mode.trim() {
            "0" | "1" => {}
            _ => return None,
        }
        // Accept nested tmux/screen clients and control-mode integrations (e.g. iTerm2);
        // tmux does not expose a field separating visible control mode from retained brokers.
        if !termname.trim().is_empty() {
            has_attached_client = true;
        }
    }
    Some(has_attached_client)
}

fn zellij_has_attached_client(listing: &[u8]) -> Option<bool> {
    let listing = String::from_utf8_lossy(listing);
    let mut lines = listing
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty());
    let header = lines.next()?;
    if !header.to_ascii_uppercase().starts_with("CLIENT_ID") {
        return None;
    }
    Some(lines.next().is_some())
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::{Arc, Condvar, Mutex};

    use super::*;

    #[test]
    fn multiplexer_detection_is_fail_closed_when_identity_is_incomplete() {
        let env = HashMap::from([
            ("TERM", OsString::from("screen-256color")),
            ("TMUX", OsString::from("/tmp/tmux.sock,1,0")),
        ]);
        let detected = TerminalOwnerProbe::detect_with(|key| env.get(key).cloned());
        assert!(matches!(detected, TerminalOwnerProbe::Unsupported { .. }));

        let env = HashMap::from([("ZELLIJ", OsString::from("0"))]);
        let detected = TerminalOwnerProbe::detect_with(|key| env.get(key).cloned());
        assert!(matches!(detected, TerminalOwnerProbe::Unsupported { .. }));

        for env in [
            HashMap::from([
                ("TMUX", OsString::from("/tmp/tmux.sock,1,0")),
                ("TMUX_PANE", OsString::new()),
            ]),
            HashMap::from([
                ("ZELLIJ", OsString::from("0")),
                ("ZELLIJ_SESSION_NAME", OsString::new()),
            ]),
            HashMap::from([("STY", OsString::new())]),
        ] {
            assert!(matches!(
                TerminalOwnerProbe::detect_with(|key| env.get(key).cloned()),
                TerminalOwnerProbe::Unsupported { .. }
            ));
        }
    }

    #[test]
    fn every_explicit_nested_multiplexer_layer_is_retained() {
        let env = HashMap::from([
            ("TERM", OsString::from("screen-256color")),
            ("ZELLIJ", OsString::from("0")),
            ("ZELLIJ_SESSION_NAME", OsString::from("outer-zellij")),
            ("TMUX", OsString::from("/tmp/tmux.sock,1,0")),
            ("TMUX_PANE", OsString::from("%4")),
            ("STY", OsString::from("123.inner-screen")),
        ]);
        assert_eq!(
            TerminalOwnerProbe::detect_with(|key| env.get(key).cloned()),
            TerminalOwnerProbe::Layers(vec![
                TerminalOwnerLayer::Zellij {
                    session: OsString::from("outer-zellij"),
                },
                TerminalOwnerLayer::Tmux {
                    pane: OsString::from("%4"),
                },
                TerminalOwnerLayer::Screen {
                    session: OsString::from("123.inner-screen"),
                },
            ])
        );
    }

    #[test]
    fn term_only_multiplexer_identity_remains_fail_closed() {
        for term in ["tmux-256color", "screen-256color"] {
            let env = HashMap::from([("TERM", OsString::from(term))]);
            assert!(matches!(
                TerminalOwnerProbe::detect_with(|key| env.get(key).cloned()),
                TerminalOwnerProbe::Unsupported { .. }
            ));
        }
    }

    #[test]
    fn nested_multiplexer_queries_run_in_parallel_under_one_deadline() {
        let probe = TerminalOwnerProbe::Layers(vec![
            TerminalOwnerLayer::Zellij {
                session: OsString::from("zellij"),
            },
            TerminalOwnerLayer::Tmux {
                pane: OsString::from("%1"),
            },
            TerminalOwnerLayer::Screen {
                session: OsString::from("123.screen"),
            },
        ]);
        let rendezvous = Arc::new((Mutex::new(0usize), Condvar::new()));
        let rendezvous_check = Arc::clone(&rendezvous);

        probe
            .check_layers_with(Duration::from_millis(250), move |_layer, deadline| {
                let (entered, changed) = &*rendezvous_check;
                let mut count = entered
                    .lock()
                    .unwrap_or_else(std::sync::PoisonError::into_inner);
                *count += 1;
                changed.notify_all();
                while *count < 3 {
                    let remaining = deadline.saturating_duration_since(Instant::now());
                    if remaining.is_zero() {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "nested attachment checks did not overlap",
                        ));
                    }
                    let waited = changed.wait_timeout(count, remaining);
                    let (next, timed) = waited.unwrap_or_else(std::sync::PoisonError::into_inner);
                    count = next;
                    if timed.timed_out() && *count < 3 {
                        return Err(io::Error::new(
                            io::ErrorKind::TimedOut,
                            "nested attachment checks did not overlap",
                        ));
                    }
                }
                Ok(())
            })
            .expect("all explicit multiplexer checks must overlap");
        assert_eq!(*rendezvous.0.lock().unwrap(), 3);
    }

    #[test]
    fn screen_listing_distinguishes_attached_and_detached() {
        let session = OsString::from("123.music");
        assert_eq!(
            screen_session_attached(b"\t123.music\t(Attached)\n", &session),
            Some(true)
        );
        assert_eq!(
            screen_session_attached(b"\t123.music\t(Detached)\n", &session),
            Some(false)
        );
        assert_eq!(
            screen_session_attached(b"\t123.music\t(Multi, attached)\n", &session),
            Some(true)
        );
        assert_eq!(
            screen_session_attached(
                b"\t9123.music\t(Detached)\n\t123.music\t(Attached)\n",
                &session,
            ),
            Some(true),
            "a near-collision session must not be attributed to the current owner",
        );
        assert_eq!(
            screen_session_attached(b"\t9123.music\t(Detached)\n", &session),
            None,
        );
    }

    #[test]
    fn tmux_client_listing_accepts_nested_and_control_mode_terminals() {
        assert_eq!(tmux_has_attached_client(b"0\txterm-256color\n"), Some(true));
        assert_eq!(
            tmux_has_attached_client(b"1\txterm-256color\n0\tlinux\n"),
            Some(true)
        );
        assert_eq!(tmux_has_attached_client(b""), Some(false));
        assert_eq!(tmux_has_attached_client(b"1\txterm-256color\n"), Some(true));
        assert_eq!(tmux_has_attached_client(b"0\ttmux-256color\n"), Some(true));
        assert_eq!(
            tmux_has_attached_client(b"0\tscreen-256color\n"),
            Some(true)
        );
        assert_eq!(tmux_has_attached_client(b"0\t\n"), Some(false));
        assert_eq!(tmux_has_attached_client(b"no-delimiter\n"), None);
        assert_eq!(tmux_has_attached_client(b"yes\txterm\n"), None);
        assert_eq!(
            tmux_has_attached_client(b"0\txterm\n0\txterm\textra\n"),
            None
        );
        assert_eq!(tmux_has_attached_client(b"\xff\n"), None);
    }

    #[test]
    fn zellij_client_listing_requires_header_and_a_client_row() {
        assert_eq!(
            zellij_has_attached_client(b"CLIENT_ID ZELLIJ_PANE_ID RUNNING_COMMAND\n1 2 ytt\n"),
            Some(true)
        );
        assert_eq!(
            zellij_has_attached_client(b"CLIENT_ID ZELLIJ_PANE_ID RUNNING_COMMAND\n"),
            Some(false)
        );
        assert_eq!(zellij_has_attached_client(b"old zellij output\n"), None);
    }

    #[cfg(unix)]
    #[test]
    fn failed_owner_command_does_not_expose_raw_output() {
        use std::os::unix::process::ExitStatusExt;

        let marker = "private-pane-%7 /private/socket/path";
        let output = CommandOutput {
            status: std::process::ExitStatus::from_raw(9 << 8),
            stdout: marker.as_bytes().to_vec(),
            stderr: marker.as_bytes().to_vec(),
        };
        let message = command_failure("tmux attachment query", &output).to_string();
        assert!(message.contains("tmux attachment query"));
        assert!(message.contains('9'));
        assert!(!message.contains(marker));
        assert!(!message.contains("%7"));
        assert!(!message.contains("/private"));
    }

    #[test]
    fn masil_socket_is_classified_as_masil_layer_and_stays_fail_closed_without_pane() {
        let env = HashMap::from([
            ("TERM", OsString::from("tmux-256color")),
            ("TMUX", OsString::from("/tmp/masil-501/default,1234,0")),
            ("TMUX_PANE", OsString::from("%7")),
        ]);
        assert_eq!(
            TerminalOwnerProbe::detect_with(|key| env.get(key).cloned()),
            TerminalOwnerProbe::Layers(vec![TerminalOwnerLayer::Masil {
                pane: OsString::from("%7"),
            }])
        );

        let missing_pane = HashMap::from([
            ("TERM", OsString::from("tmux-256color")),
            ("TMUX", OsString::from("/tmp/masil-501/default,1234,0")),
        ]);
        assert!(matches!(
            TerminalOwnerProbe::detect_with(|key| missing_pane.get(key).cloned()),
            TerminalOwnerProbe::Unsupported { ref reason } if reason.contains("masil")
        ));
    }

    #[test]
    fn protocol_mismatch_stderr_matcher_is_case_insensitive() {
        assert!(stderr_has_protocol_mismatch(
            b"protocol version mismatch (client 8, server 136)\n"
        ));
        assert!(stderr_has_protocol_mismatch(b"Protocol Version Mismatch"));
        assert!(!stderr_has_protocol_mismatch(b"no server running"));
    }
}
