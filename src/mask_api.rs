use anyhow::{Context, Result, bail, ensure};
use base64::Engine;
use base64::engine::general_purpose::STANDARD as BASE64;
use serde_json::{Value, json};
use std::path::{Path, PathBuf};
use std::time::Duration;

use crate::monitor::MonitorConfig;

/// A detector pixel mask. Any non-zero value masks the pixel; the bits classify why.
#[derive(Clone, Debug, PartialEq)]
pub struct DetectorMask {
    /// Row-major mask values.
    pub values: Vec<u32>,
    pub width: u32,
    pub height: u32,
    /// The darray `__darray__` and `shape` fields exactly as the detector sent them,
    /// echoed back on upload. The SIMPLON manual documents `shape` as [width, height]
    /// but detectors are known to send [height, width].
    version: Value,
    shape: Value,
}

impl DetectorMask {
    #[cfg(test)]
    pub fn for_test(values: Vec<u32>, width: u32, height: u32) -> Self {
        Self { values, width, height, version: json!([1, 0, 0]), shape: json!([height, width]) }
    }

    /// Parse a darray, given the detector dimensions (which resolve the `shape` order).
    fn from_darray(darray: &Value, width: u32, height: u32) -> Result<Self> {
        let version = darray.get("__darray__").context("pixel mask is not a darray")?.clone();
        ensure!(darray["type"] == "<u4", "unsupported pixel mask type {} (expected \"<u4\")", darray["type"]);
        ensure!(
            darray["filters"] == json!(["base64"]),
            "unsupported pixel mask filters {} (expected [\"base64\"])",
            darray["filters"]
        );
        let shape = darray["shape"].clone();
        ensure!(
            shape == json!([height, width]) || shape == json!([width, height]),
            "pixel mask shape {shape} does not match the {width}x{height} detector"
        );
        let data = darray["data"].as_str().context("pixel mask has no data")?;
        let bytes = BASE64.decode(data).context("decode pixel mask base64")?;
        let n = width as usize * height as usize;
        ensure!(bytes.len() == n * 4, "pixel mask has {} bytes, expected {}", bytes.len(), n * 4);
        let values = bytes.chunks_exact(4).map(|b| u32::from_le_bytes([b[0], b[1], b[2], b[3]])).collect();
        Ok(Self { values, width, height, version, shape })
    }

    fn to_darray(&self) -> Value {
        let bytes: Vec<u8> = self.values.iter().flat_map(|v| v.to_le_bytes()).collect();
        json!({
            "__darray__": self.version,
            "type": "<u4",
            "shape": self.shape,
            "filters": ["base64"],
            "data": BASE64.encode(bytes),
        })
    }
}

fn build_client() -> Result<reqwest::Client> {
    reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(5))
        .timeout(Duration::from_secs(120))
        .build()
        .context("build HTTP client")
}

async fn get_value(client: &reqwest::Client, url: &str) -> Result<Value> {
    let mut json: Value = async {
        client
            .get(url)
            .header(reqwest::header::ACCEPT, "application/json")
            .send()
            .await?
            .error_for_status()?
            .json()
            .await
    }
    .await
    .with_context(|| format!("GET {url}"))?;
    Ok(json["value"].take())
}

async fn get_mask(client: &reqwest::Client, cfg: &MonitorConfig) -> Result<DetectorMask> {
    let mut dims = [0u32; 2];
    for (dim, param) in dims.iter_mut().zip(["x_pixels_in_detector", "y_pixels_in_detector"]) {
        *dim = get_value(client, &cfg.detector_config_url(param))
            .await?
            .as_u64()
            .and_then(|v| u32::try_from(v).ok())
            .filter(|&v| v > 0)
            .with_context(|| format!("{param} is not a positive integer"))?;
    }
    let darray = get_value(client, &cfg.detector_config_url("pixel_mask")).await?;
    DetectorMask::from_darray(&darray, dims[0], dims[1])
}

/// Download the pixel mask (of threshold 1, on multi-threshold detectors).
pub async fn download(cfg: &MonitorConfig) -> Result<DetectorMask> {
    get_mask(&build_client()?, cfg).await
}

/// Replace the detector's pixel mask with `edited` and verify it by reading it back.
///
/// `expected` is the mask we believe the detector holds. Nothing is written unless the
/// detector is idle, still holds `expected`, and a backup has been saved in `backup_dir`.
/// Returns the backup path, or `None` if the detector already held `edited`.
pub async fn upload(
    cfg: &MonitorConfig,
    expected: &DetectorMask,
    edited: &DetectorMask,
    backup_dir: &Path,
) -> Result<Option<PathBuf>> {
    let client = build_client()?;
    let current = get_mask(&client, cfg).await.context("nothing was uploaded")?;
    if current == *edited {
        return Ok(None); // e.g. retrying after a PUT whose reply was lost
    }
    if current != *expected {
        bail!("nothing was uploaded: the mask on the detector has changed since it was downloaded");
    }
    let backup = save_backup(&current, backup_dir).context("nothing was uploaded: cannot save a backup")?;

    // Checked last, to keep the window before the PUT short.
    let state = get_value(&client, &cfg.detector_status_url("state")).await.context("nothing was uploaded")?;
    if state != "idle" {
        bail!("nothing was uploaded: the detector state is {state}, it must be \"idle\"");
    }

    let url = cfg.detector_config_url("pixel_mask");
    eprintln!("Mask: uploading via PUT {url} (previous mask saved to {})", backup.display());
    let unverified = || format!("the upload may or may not have taken effect; backup: {}", backup.display());
    client
        .put(&url)
        .json(&json!({ "value": edited.to_darray() }))
        .send()
        .await
        .and_then(|r| r.error_for_status())
        .with_context(unverified)?;

    let readback = get_mask(&client, cfg).await.with_context(unverified)?;
    if readback != *edited {
        bail!("the mask read back differs from the one uploaded; backup: {}", backup.display());
    }
    Ok(Some(backup))
}

/// Save `mask` as a new 32-bit TIFF in `dir`, never overwriting an existing file.
fn save_backup(mask: &DetectorMask, dir: &Path) -> Result<PathBuf> {
    std::fs::create_dir_all(dir).with_context(|| format!("create {}", dir.display()))?;
    let millis = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis();
    let path = dir.join(format!("pixel_mask_{millis}.tif"));
    let file = std::fs::File::create_new(&path).with_context(|| format!("create {}", path.display()))?;
    let mut writer = std::io::BufWriter::new(file);
    tiff::encoder::TiffEncoder::new(&mut writer)?
        .write_image::<tiff::encoder::colortype::Gray32>(mask.width, mask.height, &mask.values)?;
    let file = writer.into_inner().map_err(|e| e.into_error())?;
    file.sync_all()?;
    Ok(path)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::{Arc, Mutex};
    use tokio::io::{AsyncReadExt, AsyncWriteExt};

    /// Minimal fake DCU for a 3x2 detector.
    struct Dcu {
        state: &'static str,
        mask: Value,
        puts: usize,
        ignore_puts: bool,
    }

    async fn serve(mask: Value) -> (MonitorConfig, Arc<Mutex<Dcu>>) {
        let dcu = Arc::new(Mutex::new(Dcu { state: "idle", mask, puts: 0, ignore_puts: false }));
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.unwrap();
        let cfg = MonitorConfig {
            dcu_url: format!("http://{}", listener.local_addr().unwrap()),
            api_version: "1.8.0".into(),
        };
        let shared = dcu.clone();
        tokio::spawn(async move {
            while let Ok((mut sock, _)) = listener.accept().await {
                let mut req = Vec::new();
                let mut buf = [0u8; 4096];
                let (head, body) = loop {
                    let n = sock.read(&mut buf).await.unwrap();
                    req.extend_from_slice(&buf[..n]);
                    let text = String::from_utf8_lossy(&req).into_owned();
                    if let Some((head, body)) = text.split_once("\r\n\r\n") {
                        let len = head
                            .lines()
                            .find_map(|l| l.to_lowercase().strip_prefix("content-length:").map(|v| v.trim().parse().unwrap()))
                            .unwrap_or(0usize);
                        if body.len() >= len {
                            break (head.to_string(), body.to_string());
                        }
                    }
                    assert!(n > 0, "connection closed mid-request");
                };
                let reply = {
                    let mut d = shared.lock().unwrap();
                    let request_line = head.lines().next().unwrap();
                    match request_line.trim_end_matches(" HTTP/1.1") {
                        "GET /detector/api/1.8.0/config/x_pixels_in_detector" => json!({"value": 3}),
                        "GET /detector/api/1.8.0/config/y_pixels_in_detector" => json!({"value": 2}),
                        "GET /detector/api/1.8.0/config/pixel_mask" => json!({"value": d.mask}),
                        "GET /detector/api/1.8.0/status/state" => json!({"value": d.state}),
                        "PUT /detector/api/1.8.0/config/pixel_mask" => {
                            d.puts += 1;
                            if !d.ignore_puts {
                                let body: Value = serde_json::from_str(&body).unwrap();
                                d.mask = body["value"].clone();
                            }
                            json!(["pixel_mask"])
                        }
                        other => panic!("unexpected request {other}"),
                    }
                }
                .to_string();
                let resp = format!(
                    "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nConnection: close\r\nContent-Length: {}\r\n\r\n{reply}",
                    reply.len()
                );
                sock.write_all(resp.as_bytes()).await.unwrap();
            }
        });
        (cfg, dcu)
    }

    fn sample() -> DetectorMask {
        DetectorMask::for_test(vec![0, 1, 2, 0, 1 << 31, 0], 3, 2)
    }

    fn temp_dir(name: &str) -> PathBuf {
        let dir = std::env::temp_dir().join(format!("pumpkin-mask-{name}-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn darray_accepts_both_shape_orders_and_echoes_them() {
        for shape in [json!([2, 3]), json!([3, 2])] {
            let mut darray = sample().to_darray();
            darray["shape"] = shape;
            let mask = DetectorMask::from_darray(&darray, 3, 2).unwrap();
            assert_eq!(mask.values, sample().values);
            assert_eq!(mask.to_darray(), darray);
        }
    }

    #[test]
    fn darray_rejects_unexpected_layouts() {
        for (key, value) in [
            ("shape", json!([6, 1])),
            ("type", json!("<f4")),
            ("filters", json!(["base64", "lz4"])),
            ("data", json!("AAAA")),
        ] {
            let mut darray = sample().to_darray();
            darray[key] = value;
            assert!(DetectorMask::from_darray(&darray, 3, 2).is_err(), "{key}");
        }
    }

    #[tokio::test]
    async fn uploads_backs_up_and_verifies() {
        let (cfg, dcu) = serve(sample().to_darray()).await;
        let dir = temp_dir("ok");
        let original = download(&cfg).await.unwrap();
        assert_eq!(original, sample());
        let mut edited = original.clone();
        edited.values[0] = 16;

        let backup = upload(&cfg, &original, &edited, &dir).await.unwrap().unwrap();
        assert_eq!(dcu.lock().unwrap().mask, edited.to_darray());
        let mut tif = tiff::decoder::Decoder::new(std::fs::File::open(backup).unwrap()).unwrap();
        assert_eq!(tif.dimensions().unwrap(), (3, 2));
        let tiff::decoder::DecodingResult::U32(saved) = tif.read_image().unwrap() else { panic!("not u32") };
        assert_eq!(saved, original.values);

        // Already there: succeeds without writing again.
        assert!(upload(&cfg, &original, &edited, &dir).await.unwrap().is_none());
        assert_eq!(dcu.lock().unwrap().puts, 1);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn refuses_to_write_when_unsafe() {
        let (cfg, dcu) = serve(sample().to_darray()).await;
        let dir = temp_dir("refuse");
        let mut edited = sample();
        edited.values[0] = 16;

        for state in ["acquire", "ready", "error"] {
            dcu.lock().unwrap().state = state;
            assert!(upload(&cfg, &sample(), &edited, &dir).await.is_err());
        }
        dcu.lock().unwrap().state = "idle";

        // A backup directory that cannot be created.
        assert!(upload(&cfg, &sample(), &edited, Path::new("/dev/null/x")).await.is_err());

        // Someone else changed the mask.
        let mut other = sample();
        other.values[5] = 4;
        dcu.lock().unwrap().mask = other.to_darray();
        assert!(upload(&cfg, &sample(), &edited, &dir).await.is_err());

        assert_eq!(dcu.lock().unwrap().puts, 0);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[tokio::test]
    async fn reports_a_failed_readback() {
        let (cfg, dcu) = serve(sample().to_darray()).await;
        dcu.lock().unwrap().ignore_puts = true;
        let dir = temp_dir("readback");
        let mut edited = sample();
        edited.values[0] = 16;
        let err = upload(&cfg, &sample(), &edited, &dir).await.unwrap_err();
        assert!(err.to_string().contains("read back differs"), "{err:#}");
        let _ = std::fs::remove_dir_all(&dir);
    }
}
