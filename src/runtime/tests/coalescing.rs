use super::*;

#[tokio::test(flavor = "current_thread")]
async fn terminal_work_result_survives_a_full_telemetry_buffer() {
    let (raw_tx, mut rx) = tokio::sync::mpsc::channel(1);
    let tx = RuntimeSender::new(raw_tx);

    assert!(
        emit(
            &tx,
            RuntimeEvent::Download(crate::download::DownloadEvent::Done {
                video_id: "finished".to_owned(),
                path: "finished.m4a".to_owned(),
            }),
        )
        .is_ok()
    );
    for index in 0..256 {
        assert!(
            emit(
                &tx,
                RuntimeEvent::Download(crate::download::DownloadEvent::Progress {
                    video_id: format!("progress-{index}"),
                    percent: index as f64,
                }),
            )
            .is_ok()
        );
    }

    assert!(matches!(
        rx.recv().await,
        Some(RuntimeEvent::Download(
            crate::download::DownloadEvent::Done { video_id, path }
        )) if video_id == "finished" && path == "finished.m4a"
    ));
    assert!(matches!(rx.recv().await, Some(RuntimeEvent::TelemetryWake)));
    let drained = tx.drain_coalesced();
    assert_eq!(drained.len(), 256);
}
