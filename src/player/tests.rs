use super::*;
#[cfg(unix)]
use crate::util::process::ProcessProfile;
#[cfg(unix)]
use crate::util::process_guard::ChildTreeGuard;

struct TestRouteRevocation(Arc<AtomicBool>);

impl crate::playback_target::PlaybackRouteRevocation for TestRouteRevocation {
    fn revoke(&self) {
        self.0.store(true, Ordering::Release);
    }
}

#[test]
fn admitted_file_boundary_revokes_route_before_actor_receive() {
    let (tx, _rx) = tokio::sync::mpsc::channel(1);
    let handle = PlayerHandle::test_handle(tx);
    let revoked = Arc::new(AtomicBool::new(false));
    let revocation: Arc<dyn crate::playback_target::PlaybackRouteRevocation> =
        Arc::new(TestRouteRevocation(Arc::clone(&revoked)));
    let lease = crate::playback_target::PlaybackRouteLease::new(revocation);
    handle.route_revocations.advance_generation(1);
    assert!(
        handle
            .route_revocations
            .install(1, lease.revocation_handle())
    );

    let _ = handle
        .send(PlayerCmd::load(
            "https://example.invalid/replacement",
            MediaSourceContext::OnDemand,
        ))
        .unwrap();

    assert!(revoked.load(Ordering::Acquire));
    drop(lease);
}

#[test]
fn late_route_install_is_rejected_after_newer_admission() {
    let registry = RouteRevocationRegistry::default();
    registry.advance_generation(2);
    let revoked = Arc::new(AtomicBool::new(false));
    let revocation: Arc<dyn crate::playback_target::PlaybackRouteRevocation> =
        Arc::new(TestRouteRevocation(Arc::clone(&revoked)));
    let lease = crate::playback_target::PlaybackRouteLease::new(revocation);

    assert!(!registry.install(1, lease.revocation_handle()));
    assert!(revoked.load(Ordering::Acquire));
}

#[test]
fn admitted_media_projection_is_fail_closed_without_mutating_physical_runtime() {
    let (tx, _rx) = tokio::sync::mpsc::channel(4);
    let handle = PlayerHandle::test_handle(tx);
    let status = |effective, reason, generation, bytes| long_form_seek::CacheStatus {
        requested: crate::config::LongFormSeekOptimization::On,
        effective,
        reason,
        file_generation: generation,
        policy_revision: 9,
        file_cache_bytes: bytes,
        peak_file_cache_bytes: bytes,
    };

    let _ = handle
        .send(PlayerCmd::load(
            "https://example.invalid/a",
            MediaSourceContext::OnDemand,
        ))
        .unwrap();
    let projected = handle.long_form_seek_status();
    assert_eq!(projected.file_generation, Some(1));
    assert_eq!(
        projected.effective,
        long_form_seek::CacheEffectiveState::Probing
    );
    assert_eq!(
        projected.reason,
        long_form_seek::CacheReason::AwaitingMediaFacts
    );
    assert_eq!(projected.policy_revision, 0);

    handle.test_set_long_form_seek_runtime(
        status(
            long_form_seek::CacheEffectiveState::DiskActive,
            long_form_seek::CacheReason::OnEligibleMedia,
            Some(1),
            4096,
        ),
        Some(long_form_seek::CacheReason::ProbeFailed),
        Some(25),
    );
    assert_eq!(
        handle.long_form_seek_status().effective,
        long_form_seek::CacheEffectiveState::DiskActive
    );

    let _ = handle.send(PlayerCmd::Stop).unwrap();
    let stopped = handle.long_form_seek_status();
    assert_eq!(
        stopped.effective,
        long_form_seek::CacheEffectiveState::NoMedia
    );
    assert_eq!(stopped.reason, long_form_seek::CacheReason::NoMedia);
    assert_eq!(stopped.file_generation, None);
    assert_eq!(stopped.file_cache_bytes, 0);
    assert_eq!(stopped.policy_revision, 9);
    let raw = handle.long_form_seek_runtime_status();
    assert_eq!(
        raw.status.effective,
        long_form_seek::CacheEffectiveState::DiskActive
    );
    assert_eq!(raw.status.file_generation, Some(1));
    assert_eq!(raw.status.file_cache_bytes, 4096);
    assert_eq!(
        raw.last_failure,
        Some(long_form_seek::CacheReason::ProbeFailed)
    );
    assert_eq!(raw.last_cleanup_ms, Some(25));
}

#[cfg(unix)]
#[tokio::test(flavor = "current_thread")]
async fn mpv_drop_terminates_media_process_group_descendants() {
    use std::process::Stdio;

    let _pid_guard = lifetime::lock_mpv_pid_for_test().await;
    let root = std::env::temp_dir().join(format!(
        "ytt-mpv-tree-{}-{}",
        std::process::id(),
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .expect("clock after epoch")
            .as_nanos()
    ));
    std::fs::create_dir_all(&root).expect("create mpv tree fixture");
    let pid_file = root.join("helper.pid");
    let script = format!("sleep 10 & echo $! > '{}'; wait", pid_file.display());
    let mut command = crate::util::process::std_command("sh", ProcessProfile::Media);
    command
        .args(["-c", &script])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    let child = command.spawn().expect("spawn fake long-lived mpv tree");
    let child_tree = ChildTreeGuard::for_std(&child, ProcessProfile::Media);
    let mpv = Mpv {
        child_tree,
        child: Some(child),
        guardian_lease: None,
        ipc_path: root.join("mpv.sock").to_string_lossy().into_owned(),
    };

    let helper_pid = tokio::time::timeout(std::time::Duration::from_secs(2), async {
        loop {
            if let Ok(contents) = std::fs::read_to_string(&pid_file)
                && let Ok(pid) = contents.trim().parse::<libc::pid_t>()
            {
                break pid;
            }
            tokio::time::sleep(std::time::Duration::from_millis(10)).await;
        }
    })
    .await
    .expect("helper pid should be published");
    assert!(crate::util::process::process_exists_for_test(helper_pid));

    drop(mpv);

    tokio::time::timeout(std::time::Duration::from_secs(2), async {
        while crate::util::process::process_exists_for_test(helper_pid) {
            tokio::time::sleep(std::time::Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("mpv helper survived Mpv::drop");
    std::fs::remove_dir_all(root).expect("remove mpv tree fixture");
}

#[test]
fn pending_seek_coalescing_preserves_arrival_semantics() {
    let mut pending = PlayerPending::default();
    assert!(!pending.push(PlayerCmd::SeekRelative(2.0, None)).unwrap());
    assert!(pending.push(PlayerCmd::SeekRelative(3.5, None)).unwrap());
    assert!(pending.push(PlayerCmd::interactive_seek(12.0)).unwrap());
    assert!(!pending.push(PlayerCmd::SeekRelative(4.0, None)).unwrap());

    assert!(matches!(
        pending.cmds.pop_front(),
        Some(PlayerCmd::SeekAbsolute {
            seconds: secs,
            precision: SeekPrecision::InteractiveFast, .. }) if (secs - 12.0).abs() < f64::EPSILON
    ));
    assert!(matches!(
        pending.cmds.pop_front(),
        Some(PlayerCmd::SeekRelative(secs, _)) if (secs - 4.0).abs() < f64::EPSILON
    ));
    assert!(pending.cmds.is_empty());
}

#[test]
fn coalesced_seeks_report_only_the_newest_owner_epoch() {
    let mut pending = PlayerPending::default();
    pending.push(PlayerCmd::SeekRelative(1.0, Some(2))).unwrap();
    pending
        .push(PlayerCmd::SeekRelative(0.25, Some(3)))
        .unwrap();
    assert!(matches!(
        pending.cmds.front(),
        Some(PlayerCmd::SeekRelative(1.25, Some(3)))
    ));
    for epoch in [4, 5] {
        let mut command = PlayerCmd::interactive_seek(20.0);
        command.tag_seek(epoch);
        assert!(pending.push(command).unwrap());
        assert!(
            matches!(pending.cmds.front(), Some(PlayerCmd::SeekAbsolute {
            prior_epoch: Some(actual), ..
        }) if *actual == epoch)
        );
    }
    assert_eq!(pending.cmds.len(), 1);
}

#[test]
fn pending_keeps_latest_volume_and_filter_value() {
    let mut pending = PlayerPending::default();
    assert!(!pending.push(PlayerCmd::SetVolume(20)).unwrap());
    assert!(pending.push(PlayerCmd::SetVolume(30)).unwrap());
    assert!(
        !pending
            .push(PlayerCmd::AfCommand {
                label: "eq".to_owned(),
                param: "gain".to_owned(),
                value: "1".to_owned(),
            })
            .unwrap()
    );
    assert!(
        pending
            .push(PlayerCmd::AfCommand {
                label: "eq".to_owned(),
                param: "gain".to_owned(),
                value: "2".to_owned(),
            })
            .unwrap()
    );

    match pending.cmds.pop_front() {
        Some(PlayerCmd::SetVolume(vol)) => assert_eq!(vol, 30),
        _ => panic!("expected latest volume"),
    }
    match pending.cmds.pop_front() {
        Some(PlayerCmd::AfCommand {
            label,
            param,
            value,
        }) => {
            assert_eq!(label, "eq");
            assert_eq!(param, "gain");
            assert_eq!(value, "2");
        }
        _ => panic!("expected latest af command"),
    }
    assert!(pending.cmds.is_empty());
}

#[tokio::test]
async fn full_player_lane_coalesces_latest_value_without_reordering_control() {
    let (tx, mut rx) = mpsc::channel(1);
    assert!(tx.try_send(PlayerCmd::Stop).is_ok());
    let handle = PlayerHandle::test_handle(tx);

    assert_eq!(
        handle.send(PlayerCmd::SetVolume(40)),
        Ok(DeliveryReceipt::Deferred)
    );
    assert!(matches!(
        handle.send(PlayerCmd::SetVolume(80)),
        Ok(DeliveryReceipt::Coalesced {
            replaced_existing: true,
            ..
        })
    ));

    assert!(matches!(rx.recv().await, Some(PlayerCmd::Stop)));
    assert!(matches!(rx.recv().await, Some(PlayerCmd::SetVolume(80))));
}

#[test]
fn closed_player_lane_rejects_the_whole_batch() {
    let (tx, rx) = mpsc::channel(2);
    drop(rx);
    let handle = PlayerHandle::test_handle(tx);

    assert_eq!(
        handle.send_batch(vec![PlayerCmd::Stop, PlayerCmd::SetVolume(20)]),
        Err(DeliveryError::Closed)
    );
    let pending = handle
        .pending
        .lock()
        .unwrap_or_else(std::sync::PoisonError::into_inner);
    assert!(pending.closed);
    assert!(pending.cmds.is_empty());
}

#[test]
fn full_player_lane_outside_runtime_reports_busy() {
    let (tx, _rx) = mpsc::channel(1);
    assert!(tx.try_send(PlayerCmd::Stop).is_ok());
    let handle = PlayerHandle::test_handle(tx);

    assert_eq!(handle.send(PlayerCmd::CyclePause), Err(DeliveryError::Busy));
}

#[tokio::test]
async fn player_pending_backlog_is_bounded() {
    let (tx, _rx) = mpsc::channel(1);
    assert!(tx.try_send(PlayerCmd::Stop).is_ok());
    let handle = PlayerHandle::test_handle(tx);

    for _ in 0..PLAYER_PENDING_MAX {
        assert!(handle.send(PlayerCmd::Stop).is_ok());
    }
    assert_eq!(handle.send(PlayerCmd::Stop), Err(DeliveryError::Busy));
}

#[test]
fn shared_cache_status_retains_last_failure_and_completed_cleanup_without_identity() {
    let status = |effective, reason, generation| long_form_seek::CacheStatus {
        requested: crate::config::LongFormSeekOptimization::On,
        effective,
        reason,
        file_generation: generation,
        policy_revision: 1,
        file_cache_bytes: 0,
        peak_file_cache_bytes: 0,
    };
    let mut shared = SharedLongFormSeekStatus::new(status(
        long_form_seek::CacheEffectiveState::EnablePending,
        long_form_seek::CacheReason::OnEligibleMedia,
        Some(7),
    ));
    shared.update(status(
        long_form_seek::CacheEffectiveState::RamOnly,
        long_form_seek::CacheReason::PropertyRejected,
        Some(7),
    ));
    shared.update(status(
        long_form_seek::CacheEffectiveState::DisablePending,
        long_form_seek::CacheReason::MediaClosed,
        Some(7),
    ));
    shared.update(status(
        long_form_seek::CacheEffectiveState::NoMedia,
        long_form_seek::CacheReason::MediaClosed,
        None,
    ));

    assert_eq!(
        shared.runtime.last_failure,
        Some(long_form_seek::CacheReason::PropertyRejected)
    );
    assert!(shared.runtime.last_cleanup_ms.is_some());
}
