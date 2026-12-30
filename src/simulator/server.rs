use super::{Detector, Source, mix};
use http_body_util::{BodyExt, Full, Limited};
use hyper::{
    Request, Response, StatusCode,
    body::{Bytes, Incoming},
    server::conn::http1,
    service::service_fn,
};
use hyper_util::rt::TokioIo;
use serde_json::json;
use std::{
    sync::{
        Arc, Mutex,
        atomic::{AtomicU64, Ordering},
    },
    time::Duration,
};
use tokio::{
    net::TcpListener,
    sync::Semaphore,
    task::{JoinHandle, JoinSet},
};

type Reply = Response<Full<Bytes>>;
type Shared = Arc<Mutex<Detector>>;
pub struct Server {
    pub url: String,
    pub detector: Shared,
    task: JoinHandle<()>,
}

impl Drop for Server {
    fn drop(&mut self) {
        self.task.abort();
    }
}

struct Replay {
    source: Source,
    cached: Option<(usize, Bytes)>,
}
struct Service {
    detector: Shared,
    replay: Arc<Mutex<Replay>>,
    encoding: Arc<Semaphore>,
    requests: AtomicU64,
}

pub(super) fn serve(listener: TcpListener, detector: Shared, source: Source) -> anyhow::Result<Server> {
    let url = format!("http://{}", listener.local_addr()?);
    let service = Arc::new(Service {
        detector: detector.clone(),
        replay: Arc::new(Mutex::new(Replay { source, cached: None })),
        encoding: Arc::new(Semaphore::new(1)),
        requests: AtomicU64::new(0),
    });
    let task = tokio::spawn(async move {
        let mut clients = JoinSet::new();
        loop {
            tokio::select! {
                Some(_) = clients.join_next(), if !clients.is_empty() => {},
                result = listener.accept(), if clients.len() < 64 => {
                    let Ok((stream, _)) = result else {
                        tokio::time::sleep(Duration::from_millis(100)).await;
                        continue;
                    };
                    let svc = service.clone();
                    clients.spawn(async move {
                        let handler = service_fn(move |req| {
                            let svc = svc.clone();
                            async move {
                                if svc.detector.lock().unwrap().options.faults.offline {
                                    return Err(std::io::Error::from(std::io::ErrorKind::ConnectionAborted));
                                }
                                Ok(svc.handle(req).await)
                            }
                        });
                        let _ = http1::Builder::new().serve_connection(TokioIo::new(stream), handler).await;
                    });
                }
            }
        }
    });
    Ok(Server { url, detector, task })
}

fn reply(status: StatusCode, mime: &str, body: impl Into<Bytes>) -> Reply {
    Response::builder()
        .status(status)
        .header("content-type", mime)
        .header("x-pumpkin-simulator", "1")
        .body(Full::new(body.into()))
        .unwrap()
}
fn json_reply(value: serde_json::Value) -> Reply {
    reply(StatusCode::OK, "application/json", value.to_string())
}
fn error(status: StatusCode) -> Reply {
    reply(status, "text/plain", status.to_string())
}

impl Service {
    async fn handle(&self, req: Request<Incoming>) -> Reply {
        let faults = self.detector.lock().unwrap().options.faults;
        let seq = self.requests.fetch_add(1, Ordering::Relaxed);
        let delay = faults.latency_ms + mix(seq) % (faults.jitter_ms + 1);
        if delay > 0 {
            tokio::time::sleep(Duration::from_millis(delay)).await;
        }
        if mix(seq ^ 123) % 100 < faults.failure_percent as u64 {
            return error(StatusCode::SERVICE_UNAVAILABLE);
        }
        let path = req.uri().path().trim_matches('/');
        if req.method() == hyper::Method::PUT && path == "monitor/api/1.8.0/config/mode" {
            let Ok(body) = Limited::new(req.into_body(), 1024).collect().await else {
                return error(StatusCode::BAD_REQUEST);
            };
            if serde_json::from_slice::<serde_json::Value>(&body.to_bytes()).ok() != Some(json!({"value":"enabled"})) {
                return error(StatusCode::BAD_REQUEST);
            }
            return json_reply(json!([]));
        }
        if req.method() != hyper::Method::GET {
            return error(StatusCode::METHOD_NOT_ALLOWED);
        }
        match path.split('/').collect::<Vec<_>>().as_slice() {
            ["monitor", "api", "1.8.0", "images"] => {
                let (series, ids) = {
                    let d = self.detector.lock().unwrap();
                    let s = d.snapshot();
                    (s.series, d.ids(s))
                };
                json_reply(json!([[series, ids]]))
            }
            ["monitor", "api", "1.8.0", "images", series, id] => {
                let (Ok(series), Ok(id)) = (series.parse(), id.parse()) else { return error(StatusCode::BAD_REQUEST) };
                self.image(series, id).await
            }
            [kind, "api", "1.8.0", "config", key] => {
                let d = self.detector.lock().unwrap();
                let m = &d.metadata;
                let value = match (*kind, *key) {
                    ("monitor", "mode") => json!("enabled"),
                    ("filewriter", "name_pattern") => json!(m.name_pattern),
                    _ if faults.omit_metadata => return error(StatusCode::NOT_FOUND),
                    ("detector", "beam_center_x") => json!(m.beam_center_x),
                    ("detector", "beam_center_y") => json!(m.beam_center_y),
                    ("detector", "detector_distance") => json!(m.detector_distance),
                    ("detector", "wavelength") => json!(m.wavelength),
                    ("detector", "incident_energy") => json!(m.energy_ev()),
                    ("detector", "x_pixel_size") => json!(m.pixel_size_x),
                    ("detector", "y_pixel_size") => json!(m.pixel_size_y),
                    ("detector", "nimages") => json!(m.nimages),
                    ("detector", "ntrigger") => json!(m.ntrigger),
                    ("detector", "count_time") => json!(m.exposure_time.unwrap_or(1. / d.options.fps)),
                    ("detector", "data_collection_date") => json!(m.data_collection_date),
                    _ => return error(StatusCode::NOT_FOUND),
                };
                json_reply(json!({"value":value}))
            }
            _ => error(StatusCode::NOT_FOUND),
        }
    }

    async fn image(&self, series: u64, id: u64) -> Reply {
        let index = {
            let mut d = self.detector.lock().unwrap();
            let Some(i) = d.position(series, id) else { return error(StatusCode::NOT_FOUND) };
            if std::mem::take(&mut d.options.faults.corrupt) {
                return reply(StatusCode::OK, "image/tiff", "invalid TIFF");
            }
            i
        };
        // One blocking decoder and one cached TIFF, independent of buffer capacity.
        let permit = self.encoding.clone().acquire_owned().await.unwrap();
        let replay = self.replay.clone();
        let result = tokio::task::spawn_blocking(move || -> anyhow::Result<Bytes> {
            let _permit = permit;
            let mut r = replay.lock().unwrap();
            if let Some((i, bytes)) = &r.cached
                && *i == index
            {
                return Ok(bytes.clone());
            }
            let bytes = Bytes::from(r.source.encode(index)?);
            r.cached = Some((index, bytes.clone()));
            Ok(bytes)
        })
        .await
        .map_err(anyhow::Error::from)
        .and_then(|v| v);
        match result {
            Ok(bytes) => reply(StatusCode::OK, "image/tiff", bytes),
            Err(e) => {
                let message = format!("{e:#}");
                eprintln!("Simulator frame {index}: {message}");
                self.detector.lock().unwrap().error = Some(message);
                error(StatusCode::INTERNAL_SERVER_ERROR)
            }
        }
    }
}
