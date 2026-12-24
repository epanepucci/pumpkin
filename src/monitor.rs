use anyhow::{Context, Result};
use std::sync::Arc;
use std::time::Duration;
use tokio::sync::watch;

use crate::frame::{Frame, FrameMetadata};
use crate::tiff_loader::decode_tiff;

/// Configuration for the monitor polling task.
#[derive(Clone, Debug)]
pub struct MonitorConfig {
    /// Base URL of the DCU, e.g. "http://192.168.1.1".
    pub dcu_url: String,
    /// SIMPLON API version string, e.g. "1.8.0".
    pub api_version: String,
}

impl MonitorConfig {
    /// `GET /images/` — returns the buffer list.
    pub fn images_list_url(&self) -> String {
        format!("{}/monitor/api/{}/images/", self.dcu_url, self.api_version)
    }

    /// `GET /images/<series>/<id>/0` — fetch a specific frame (threshold 0).
    pub fn image_url(&self, series: u64, image_id: u64) -> String {
        format!("{}/monitor/api/{}/images/{}/{}", self.dcu_url, self.api_version, series, image_id)
    }

    pub fn config_url(&self, param: &str) -> String {
        format!("{}/monitor/api/{}/config/{}", self.dcu_url, self.api_version, param)
    }

    pub fn detector_config_url(&self, param: &str) -> String {
        format!("{}/detector/api/{}/config/{}", self.dcu_url, self.api_version, param)
    }

    pub fn detector_status_url(&self, param: &str) -> String {
        format!("{}/detector/api/{}/status/{}", self.dcu_url, self.api_version, param)
    }

    pub fn filewriter_config_url(&self, param: &str) -> String {
        format!("{}/filewriter/api/{}/config/{}", self.dcu_url, self.api_version, param)
    }
}

/// Frames delivered to the app for the current series.
#[derive(Clone)]
pub struct MonitorBatch {
    pub series_id: u64,
    /// The single latest frame fetched this poll.
    pub frames: Vec<Arc<Frame>>,
    /// All image IDs currently available in the series buffer.
    pub image_ids: Vec<u64>,
    /// Detector configuration metadata for this series.
    pub metadata: FrameMetadata,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum MonitorStatus {
    Waiting,
    Live,
    Error,
}

/// Spawn a background task that polls the monitor buffer list and sends decoded
/// frames over a `watch` channel.
///
/// `period_rx` controls the poll interval at runtime (milliseconds). Send 0 to
/// pause polling entirely. A period change wakes any in-progress sleep immediately.
pub fn start_monitor_task(
    cfg: MonitorConfig,
    mut period_rx: watch::Receiver<u64>,
    status: watch::Sender<MonitorStatus>,
) -> watch::Receiver<Option<MonitorBatch>> {
    let (tx, rx) = watch::channel(None);

    tokio::spawn(async move {
        let client = match reqwest::Client::builder()
            .connect_timeout(Duration::from_secs(5))
            .timeout(Duration::from_secs(120))
            .build()
        {
            Ok(c) => c,
            Err(e) => {
                let _ = status.send(MonitorStatus::Error);
                eprintln!("Monitor: failed to build HTTP client");
                eprintln!("Monitor:   Display : {e}");
                eprintln!("Monitor:   Debug   : {e:?}");
                // Walk the source chain.
                let mut src: Option<&dyn std::error::Error> = std::error::Error::source(&e);
                let mut depth = 0usize;
                while let Some(s) = src {
                    eprintln!("Monitor:   cause[{depth}]: {s}");
                    src = s.source();
                    depth += 1;
                }
                return;
            }
        };

        // Enable monitor mode.
        let enable_url = cfg.config_url("mode");
        let enable_body = serde_json::json!({ "value": "enabled" });
        eprintln!("Monitor: enabling monitor mode via PUT {enable_url}");
        match client.put(&enable_url).json(&enable_body).send().await {
            Err(e) => eprintln!("Monitor: could not enable monitor mode: {e}"),
            Ok(r) => eprintln!("Monitor: enable response HTTP {}", r.status()),
        }

        let mut known_series_id: Option<u64> = None;
        let mut known_image_count: usize = 0;
        let mut known_last_image_id: Option<u64> = None;
        let mut known_meta = FrameMetadata::default();

        loop {
            if tx.is_closed() {
                break;
            }

            let period_ms = *period_rx.borrow();
            if period_ms == 0 {
                // Paused — sleep briefly, but wake immediately if the period changes.
                tokio::select! {
                    _ = tokio::time::sleep(Duration::from_millis(200)) => {}
                    _ = period_rx.changed() => {}
                }
                continue;
            }

            let list_url = cfg.images_list_url();
            let buffer_list = match fetch_buffer_list(&client, &list_url).await {
                Ok(list) => list,
                Err(e) => {
                    let _ = status.send(MonitorStatus::Error);
                    eprintln!("Monitor: buffer list error: {e}");
                    tokio::time::sleep(Duration::from_secs(1)).await;
                    continue;
                }
            };

            let Some((series_id, image_ids)) = buffer_list.last().filter(|(_, ids)| !ids.is_empty()).cloned() else {
                let _ = status.send(MonitorStatus::Waiting);
                poll_sleep(period_ms, &mut period_rx).await;
                continue;
            };

            let image_count = image_ids.len();
            let last_image_id = image_ids.last().copied();
            let new_series = Some(series_id) != known_series_id;
            let changed = new_series || image_count != known_image_count || last_image_id != known_last_image_id;
            if !changed {
                let _ = status.send(MonitorStatus::Live);
                poll_sleep(period_ms, &mut period_rx).await;
                continue;
            }

            eprintln!("Monitor: buffer changed — series {series_id}, {image_count} images");

            // Fetch detector/filewriter config on each new series.
            if new_series {
                eprintln!("Monitor: fetching series metadata for series {series_id}");
                known_meta = fetch_series_metadata(&client, &cfg).await;
                known_meta.series_id = Some(series_id as i64);
            }

            let ids_to_fetch: Vec<u64> = vec![*image_ids.last().unwrap()];

            let mut frames = Vec::with_capacity(ids_to_fetch.len());
            for &image_id in &ids_to_fetch {
                let url = cfg.image_url(series_id, image_id);
                eprintln!("Monitor: fetching {series_id}/{image_id}");
                match fetch_tiff(&client, &url).await {
                    Ok(mut frame) => {
                        frame.metadata = known_meta.clone();
                        frame.metadata.image_number = Some(image_id as i64);
                        frames.push(Arc::new(frame));
                    }
                    Err(e) => eprintln!("Monitor: fetch {series_id}/{image_id} failed: {e}"),
                }
            }

            if frames.is_empty() {
                let _ = status.send(MonitorStatus::Error);
            } else {
                let _ = status.send(MonitorStatus::Live);
                known_series_id = Some(series_id);
                known_image_count = image_count;
                known_last_image_id = last_image_id;
                let _ = tx.send(Some(MonitorBatch {
                    series_id,
                    frames,
                    image_ids: image_ids.clone(),
                    metadata: known_meta.clone(),
                }));
            }

            poll_sleep(period_ms, &mut period_rx).await;
        }
    });

    rx
}

/// Sleep for `period_ms`, but cut it short if `period_rx` delivers a new value.
/// This ensures a period change (e.g. focus restored) takes effect immediately
/// rather than at the end of a potentially long unfocused-mode sleep.
async fn poll_sleep(period_ms: u64, period_rx: &mut watch::Receiver<u64>) {
    tokio::select! {
        _ = tokio::time::sleep(Duration::from_millis(period_ms)) => {}
        _ = period_rx.changed() => {}
    }
}

/// Fetch detector and filewriter config parameters for a new series, concurrently.
async fn fetch_series_metadata(client: &reqwest::Client, cfg: &MonitorConfig) -> FrameMetadata {
    let url_bcx = cfg.detector_config_url("beam_center_x");
    let url_bcy = cfg.detector_config_url("beam_center_y");
    let url_dist = cfg.detector_config_url("detector_distance");
    let url_wl = cfg.detector_config_url("wavelength");
    let url_energy = cfg.detector_config_url("incident_energy");
    let url_psx = cfg.detector_config_url("x_pixel_size");
    let url_psy = cfg.detector_config_url("y_pixel_size");
    let url_nimages = cfg.detector_config_url("nimages");
    let url_ntrigger = cfg.detector_config_url("ntrigger");
    let url_count_time = cfg.detector_config_url("count_time");
    let url_name_pattern = cfg.filewriter_config_url("name_pattern");
    let url_data_collection_date = cfg.detector_config_url("data_collection_date");

    let (bcx, bcy, dist, wl, energy, psx, psy, nimages, ntrigger, count_time, name_pattern, data_collection_date) = tokio::join!(
        fetch_config_f64(client, &url_bcx),
        fetch_config_f64(client, &url_bcy),
        fetch_config_f64(client, &url_dist),
        fetch_config_f64(client, &url_wl),
        fetch_config_f64(client, &url_energy),
        fetch_config_f64(client, &url_psx),
        fetch_config_f64(client, &url_psy),
        fetch_config_u64(client, &url_nimages),
        fetch_config_u64(client, &url_ntrigger),
        fetch_config_f64(client, &url_count_time),
        fetch_config_string(client, &url_name_pattern),
        fetch_config_string(client, &url_data_collection_date),
    );
    FrameMetadata {
        beam_center_x: bcx.ok(),
        beam_center_y: bcy.ok(),
        detector_distance: dist.ok(),
        wavelength: wl.ok().filter(|&v| v > 0.0),
        incident_energy: energy.ok(),
        pixel_size_x: psx.ok(),
        pixel_size_y: psy.ok(),
        nimages: nimages.ok(),
        ntrigger: ntrigger.ok(),
        exposure_time: count_time.ok(), // exposure_time is cannonical in the MX community
        name_pattern: name_pattern.ok(),
        data_collection_date: data_collection_date.ok(),
        ..FrameMetadata::default()
    }
}

async fn fetch_config_f64(client: &reqwest::Client, url: &str) -> Result<f64> {
    let json: serde_json::Value =
        client.get(url).send().await?.error_for_status()?.json().await?;
    json["value"].as_f64().context("value not f64")
}

async fn fetch_config_u64(client: &reqwest::Client, url: &str) -> Result<u64> {
    let json: serde_json::Value =
        client.get(url).send().await?.error_for_status()?.json().await?;
    json["value"].as_u64().context("value not uint")
}

async fn fetch_config_string(client: &reqwest::Client, url: &str) -> Result<String> {
    let json: serde_json::Value =
        client.get(url).send().await?.error_for_status()?.json().await?;
    json["value"].as_str().map(str::to_owned).context("value not string")
}

/// Parse `GET /images/` response: `[[series_id, [img_id, ...]], ...]`
async fn fetch_buffer_list(client: &reqwest::Client, url: &str) -> Result<Vec<(u64, Vec<u64>)>> {
    let resp = client.get(url).send().await.context("GET images list")?;
    if !resp.status().is_success() {
        anyhow::bail!("images list HTTP {}", resp.status());
    }
    let json: serde_json::Value = resp.json().await.context("parse images list")?;
    let arr = json.as_array().context("expected JSON array")?;
    let mut result = Vec::with_capacity(arr.len());
    for entry in arr {
        let pair = entry.as_array().context("expected [series, [ids]]")?;
        anyhow::ensure!(pair.len() >= 2, "buffer list entry too short");
        let series_id = pair[0].as_u64().context("series_id not u64")?;
        let ids: Vec<u64> =
            pair[1].as_array().context("image ids not array")?.iter().filter_map(|v| v.as_u64()).collect();
        result.push((series_id, ids));
    }
    Ok(result)
}

pub(crate) async fn fetch_tiff(client: &reqwest::Client, url: &str) -> Result<Frame> {
    let resp = client.get(url).send().await.context("GET image")?;
    if !resp.status().is_success() {
        anyhow::bail!("image HTTP {}", resp.status());
    }
    let bytes = resp.bytes().await.context("read body")?;
    decode_tiff(&bytes)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn test_decode_rejects_garbage() {
        assert!(decode_tiff(b"not a tiff").is_err());
    }
}
