#[cfg(unix)]
use std::io::Write;

use super::*;

#[test]
fn request_frame_is_bounded_and_round_trips() {
    let request = GuardianRequest {
        program: "mpv".to_owned(),
        args: vec!["--version".to_owned()],
        detached: false,
        mode: GuardianMode::Probe {
            timeout_ms: 250,
            stdout_max: 1024,
        },
        // The decoder enforces Windows' fail-closed contract; this token is only serialized.
        windows_inner_job: cfg!(windows).then_some(1),
    };
    let mut frame = Vec::new();
    write_request(&mut frame, &request).unwrap();
    let decoded = read_request(&mut frame.as_slice()).unwrap();
    assert_eq!(decoded.program, "mpv");
    assert_eq!(decoded.args, ["--version"]);
    assert!(matches!(decoded.mode, GuardianMode::Probe { .. }));
}

#[cfg(unix)]
#[test]
fn native_lease_precedes_probe_short_circuit_and_rejects_option_terminator() {
    let mode = GuardianMode::Probe {
        timeout_ms: 250,
        stdout_max: 1024,
    };
    let mut args = vec!["--no-config".to_owned(), "--version".to_owned()];
    install_native_lease_arg(&mut args, &mode, "--input-ipc-client=fd://9".to_owned()).unwrap();
    assert_eq!(
        args,
        ["--no-config", "--input-ipc-client=fd://9", "--version"]
    );

    let mut bypass = vec!["--".to_owned(), "--version".to_owned()];
    assert!(
        install_native_lease_arg(
            &mut bypass,
            &GuardianMode::LongLived,
            "--input-ipc-client=fd://9".to_owned(),
        )
        .is_err()
    );

    let mut long_lived = vec!["--input-ipc-client=fd://999".to_owned()];
    install_native_lease_arg(
        &mut long_lived,
        &GuardianMode::LongLived,
        "--input-ipc-client=fd://9".to_owned(),
    )
    .unwrap();
    assert_eq!(long_lived.last().unwrap(), "--input-ipc-client=fd://9");
}

#[test]
fn guardian_requires_exact_go_heartbeat_before_spawn_phase() {
    assert!(read_startup_heartbeat(&mut [].as_slice()).is_err());
    assert!(read_startup_heartbeat(&mut [0x00].as_slice()).is_err());
    assert!(read_startup_heartbeat(&mut [0xA5].as_slice()).is_ok());
}

#[cfg(unix)]
#[test]
fn runtime_heartbeat_writer_closes_when_the_async_runtime_stops_pulsing() {
    let (writer, mut reader) = std::os::unix::net::UnixStream::pair().unwrap();
    reader
        .set_read_timeout(Some(Duration::from_secs(1)))
        .unwrap();
    let (_control_tx, control_rx) = mpsc::channel();
    let worker = std::thread::spawn(move || {
        runtime_heartbeat_writer(writer, vec![1, 2, 3], control_rx, Duration::from_millis(25))
    });

    let mut bytes = Vec::new();
    reader.read_to_end(&mut bytes).unwrap();
    worker.join().unwrap();
    assert_eq!(bytes, [1, 2, 3, 0xA5]);
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn owner_shutdown_prefers_pipe_eof_then_cooperative_sigterm() {
    let _pid_guard = super::super::lifetime::lock_mpv_pid_for_test().await;
    for (script, expect_success) in [("cat >/dev/null", true), ("sleep 30", false)] {
        let mut command = process::std_command("sh", ProcessProfile::Media);
        command
            .args(["-c", script])
            .stdin(Stdio::piped())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let mut child = command.spawn().unwrap();
        let mut tree = ChildTreeGuard::for_std(&child, ProcessProfile::Media);
        let registration =
            super::super::lifetime::register_live_mpv(child.id(), child.id()).unwrap();
        let writer = child.stdin.take().unwrap();
        let mut lease = GuardianLease::new_probe(writer, Vec::new(), registration).unwrap();

        let started = Instant::now();
        let status = shutdown_and_reap_guardian(child, &mut tree, &mut lease);
        assert!(started.elapsed() < Duration::from_secs(2));
        assert_eq!(
            status.is_some_and(|status| status.success()),
            expect_success
        );
    }
}

#[cfg(unix)]
#[test]
fn closed_owner_lease_terminates_the_whole_media_group() {
    let mut command = process::std_command("sh", ProcessProfile::Media);
    command
        .args(["-c", "sleep 30 & wait"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = command.spawn().unwrap();
    let pid = libc::pid_t::try_from(child.id()).unwrap();
    let mut child = ProtectedChild::new(child, ProcessProfile::Media);
    let (tx, rx) = mpsc::channel();
    tx.send(LeaseEvent::Closed).unwrap();
    let result = supervise(&mut child, &rx, None);
    assert_eq!(result.unwrap(), None);
    assert!(child.is_reaped());
    assert!(!process::process_exists_for_test(pid));
}

#[cfg(unix)]
#[test]
fn natural_mpv_exit_is_reaped_before_guardian_completion() {
    let mut command = process::std_command("sh", ProcessProfile::Media);
    command
        .args(["-c", "exit 0"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = command.spawn().unwrap();
    let pid = libc::pid_t::try_from(child.id()).unwrap();
    let mut child = ProtectedChild::new(child, ProcessProfile::Media);
    let (_lease_owner, lease) = mpsc::channel();

    assert_eq!(supervise(&mut child, &lease, None).unwrap(), Some(true));
    assert!(child.is_reaped());
    assert!(
        !process::process_exists_for_test(pid),
        "the guardian must never leave its exited mpv for container PID 1 to reap"
    );
}

#[cfg(unix)]
#[test]
fn cooperative_guardian_termination_kills_and_reaps_mpv() {
    let mut command = process::std_command("sh", ProcessProfile::Media);
    command
        .args(["-c", "sleep 30 & wait"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = command.spawn().unwrap();
    let pid = libc::pid_t::try_from(child.id()).unwrap();
    let mut child = ProtectedChild::new(child, ProcessProfile::Media);
    let (_lease_owner, lease) = mpsc::channel();

    let result = supervise_with_termination(&mut child, &lease, None, || true).unwrap();
    assert_eq!(result, None);
    assert!(child.is_reaped());
    assert!(
        !process::process_exists_for_test(pid),
        "cooperative SIGTERM handling must retain the guardian long enough to reap mpv"
    );
}

#[cfg(unix)]
#[test]
fn broken_ready_response_still_terminates_and_reaps_spawned_mpv() {
    struct BrokenWriter;

    impl Write for BrokenWriter {
        fn write(&mut self, _buf: &[u8]) -> std::io::Result<usize> {
            Err(std::io::Error::new(
                std::io::ErrorKind::BrokenPipe,
                "owner response pipe closed",
            ))
        }

        fn flush(&mut self) -> std::io::Result<()> {
            Ok(())
        }
    }

    let mut pid = 0;
    let result: Result<()> = (|| {
        let mut command = process::std_command("sh", ProcessProfile::Media);
        command
            .args(["-c", "sleep 30 & wait"])
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null());
        let child = command.spawn()?;
        pid = child.id();
        let _child = ProtectedChild::new(child, ProcessProfile::Media);
        write_response_to(&mut BrokenWriter, &GuardianResponse::Ready { mpv_pid: pid })?;
        Ok(())
    })();

    assert!(result.is_err());
    assert_ne!(pid, 0);
    assert!(
        !process::process_exists_for_test(libc::pid_t::try_from(pid).unwrap()),
        "Ready EPIPE cleanup must reap mpv instead of delegating it to PID 1"
    );
}

#[cfg(unix)]
#[test]
fn native_mpv_lease_drains_more_than_a_socket_buffer() {
    let (guardian, mut mpv) = std::os::unix::net::UnixStream::pair().unwrap();
    let mut lease = NativeMpvLease::new(guardian).unwrap();
    let writer = std::thread::spawn(move || {
        let block = [b'x'; 16 * 1024];
        for _ in 0..256 {
            mpv.write_all(&block).unwrap();
        }
    });
    writer.join().expect("IPC drain must prevent writer stall");
    lease.close();
}
