use super::*;
use crate::monitor::{MonitorConfig, MonitorStatus, fetch_tiff, start_monitor_task};
use tokio::{
    sync::watch,
    time::{Duration, timeout},
};

fn options() -> Options {
    Options {
        fps: 0.01,
        buffer: 3,
        synthetic: Synthetic { size: 128, frames: 8, seed: 42, ice_rings: true },
        ..Default::default()
    }
}

fn config(server: &Server) -> MonitorConfig {
    MonitorConfig { dcu_url: server.url.clone(), api_version: "1.8.0".into() }
}

#[tokio::test]
async fn manual_clock_rolls_buffer_and_series_without_polling() {
    let s = start(options()).await.unwrap();
    let mut d = s.detector.lock().unwrap();
    d.advance(0);
    assert!(d.ids(d.snapshot()).is_empty());
    d.advance(7);
    assert_eq!(d.ids(d.snapshot()), [4, 5, 6]);
    assert_eq!(d.position(1, 3), None);
    assert_eq!(d.position(1, 4), Some(4));
    d.clear();
    assert!(d.ids(d.snapshot()).is_empty());
    d.advance(3);
    assert_eq!(d.snapshot().series, 2);
    assert_eq!(d.ids(d.snapshot()), [0, 1]);
    assert_eq!(d.position(1, 1), None);
    d.next_series();
    assert_eq!(d.snapshot().series, 3);
    d.options.same_series = true;
    d.advance(19);
    assert_eq!(d.snapshot().series, 3);
    assert_eq!(d.position(3, 18), Some(2));
    d.options.faults.drop_percent = 100;
    assert!(d.ids(d.snapshot()).is_empty());
}

#[tokio::test]
async fn monitor_client_recovers_from_empty_buffer_http_errors_and_corrupt_tiff() {
    let s = start(options()).await.unwrap();
    let cfg = config(&s);
    s.detector.lock().unwrap().advance(0);
    let (_ctl, period) = watch::channel(20);
    let (tx, mut status) = watch::channel(MonitorStatus::Live);
    let mut frames = start_monitor_task(cfg.clone(), period, tx);
    timeout(Duration::from_secs(10), async {
        status.wait_for(|v| *v == MonitorStatus::Waiting).await.unwrap();
        s.detector.lock().unwrap().advance(4);
        frames.changed().await.unwrap();
        let batch = frames.borrow_and_update().clone().unwrap();
        assert_eq!(batch.series_id, 1);
        assert_eq!(batch.image_ids, [1, 2, 3]);
        assert_eq!(batch.frames[0].metadata.image_number, Some(3));
        assert_eq!(batch.metadata.detector_distance, Some(0.2));
        assert_eq!(batch.frames[0].width, 128);
        let http = reqwest::Client::new();
        assert_eq!(http.get(cfg.image_url(1, 0)).send().await.unwrap().status(), 404);
        let history = fetch_tiff(&http, &cfg.image_url(1, 1)).await.unwrap();
        assert_ne!(history.pixels, batch.frames[0].pixels);
        assert_eq!(history.pixels, fetch_tiff(&http, &cfg.image_url(1, 1)).await.unwrap().pixels);
        s.detector.lock().unwrap().options.faults.offline = true;
        status.wait_for(|v| *v == MonitorStatus::Error).await.unwrap();
        {
            let mut d = s.detector.lock().unwrap();
            d.options.faults = Faults { omit_metadata: true, ..Default::default() };
            d.next_series();
            d.advance(2);
        }
        frames.changed().await.unwrap();
        let batch = frames.borrow_and_update().clone().unwrap();
        assert_eq!(batch.series_id, 2);
        assert!(batch.metadata.wavelength.is_none());
        assert!(matches!(*status.borrow(), MonitorStatus::Live));
        s.detector.lock().unwrap().options.faults.corrupt = true;
        let url = cfg.image_url(2, 0);
        assert!(fetch_tiff(&http, &url).await.is_err());
        assert!(fetch_tiff(&http, &url).await.is_ok());
    })
    .await
    .unwrap();
}

#[tokio::test]
async fn cbf_replay_honours_selected_range_and_end_of_collection() {
    let dir = std::env::temp_dir().join(format!("pumpkin-replay-{}", std::process::id()));
    std::fs::create_dir_all(&dir).unwrap();
    for n in [1, 7, 9] {
        std::fs::write(dir.join(format!("scan_{n}.cbf")), crate::cbf_loader::tests::make_cbf(2, 1, &[n, 8])).unwrap();
    }
    let s = start(Options { file: Some(dir.join("scan_7.cbf")), repeat: false, ..options() }).await.unwrap();
    {
        let mut d = s.detector.lock().unwrap();
        assert_eq!(d.count, 2);
        d.advance(20);
        assert!(d.snapshot().finished);
    }
    let cfg = config(&s);
    for (id, n) in [(0, 7), (1, 9)] {
        let frame = fetch_tiff(&reqwest::Client::new(), &cfg.image_url(1, id)).await.unwrap();
        assert_eq!(frame.pixels, [n, 8]);
    }
    std::fs::remove_dir_all(dir).unwrap();
}

#[tokio::test]
async fn invalid_options_are_rejected() {
    assert!(start(Options { fps: 0., ..options() }).await.is_err());
    assert!(start(Options { first: Some(9), ..options() }).await.is_err());
    assert!(start(Options { buffer: 0, ..options() }).await.is_err());
}
