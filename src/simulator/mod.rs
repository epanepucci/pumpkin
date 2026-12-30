//! Loopback-only subset of the SIMPLON monitor API used by Pumpkin.
mod server;
mod source;
#[cfg(test)]
mod tests;

use anyhow::{Result, ensure};
pub use server::Server;
use source::Source;
use std::{
    path::PathBuf,
    sync::{Arc, Mutex},
    time::Instant,
};

#[derive(clap::Args, Clone)]
pub struct Options {
    /// HDF5 master, linked data file or numbered CBF. Omit for a synthetic detector.
    #[arg(long)]
    pub file: Option<PathBuf>,
    /// First source position (zero based). Defaults to the selected image.
    #[arg(long)]
    pub first: Option<usize>,
    /// Last source position (inclusive).
    #[arg(long)]
    pub last: Option<usize>,
    #[arg(long, default_value_t = 10.)]
    pub fps: f64,
    /// Number of image IDs retained in the monitor buffer.
    #[arg(long, default_value_t = 100)]
    pub buffer: usize,
    #[arg(long, default_value_t = 1)]
    pub series: u64,
    /// Local HTTP port. Use 0 for automatic selection.
    #[arg(long, default_value_t = 8081)]
    pub port: u16,
    /// Repeat the selected frames as successive series.
    #[arg(long = "loop")]
    pub repeat: bool,
    /// Continue incrementing image IDs in one series across loops.
    #[arg(long)]
    pub same_series: bool,
    #[command(flatten)]
    pub synthetic: Synthetic,
    #[command(flatten)]
    pub faults: Faults,
}

#[derive(clap::Args, Clone, Copy)]
pub struct Synthetic {
    #[arg(long, default_value_t = 1024)]
    pub size: u32,
    #[arg(long, default_value_t = 3600)]
    pub frames: usize,
    #[arg(long, default_value_t = 42)]
    pub seed: u64,
    #[arg(long)]
    pub ice_rings: bool,
}

#[derive(clap::Args, Clone, Copy, Default)]
pub struct Faults {
    #[arg(long, default_value_t = 0)]
    pub latency_ms: u64,
    #[arg(long, default_value_t = 0)]
    pub jitter_ms: u64,
    /// Percentage of HTTP requests returning 503.
    #[arg(long, default_value_t = 0)]
    pub failure_percent: u8,
    /// Percentage of acquisition slots missing from the buffer.
    #[arg(long, default_value_t = 0)]
    pub drop_percent: u8,
    #[arg(long)]
    pub omit_metadata: bool,
    #[arg(skip)]
    pub offline: bool,
    #[arg(skip)]
    pub corrupt: bool,
}

impl Default for Options {
    fn default() -> Self {
        Self {
            file: None,
            first: None,
            last: None,
            fps: 10.,
            buffer: 100,
            series: 1,
            port: 0,
            repeat: true,
            same_series: false,
            synthetic: Synthetic { size: 1024, frames: 3600, seed: 42, ice_rings: false },
            faults: Faults::default(),
        }
    }
}

pub struct Detector {
    pub options: Options,
    pub first: usize,
    pub count: usize,
    pub shape: (u32, u32),
    pub series: u64,
    pub paused: bool,
    // Elapsed acquisition slots are independent of HTTP traffic and TIFF encoding.
    anchor: Instant,
    elapsed: f64,
    cleared: u64,
    pub metadata: crate::frame::FrameMetadata,
    pub error: Option<String>,
}

#[derive(Clone, Copy, Debug)]
pub struct Snapshot {
    pub series: u64,
    pub acquired: u64,
    pub finished: bool,
}

impl Detector {
    fn slots(&self) -> f64 {
        self.elapsed + if self.paused { 0. } else { self.anchor.elapsed().as_secs_f64() * self.options.fps }
    }
    pub fn snapshot(&self) -> Snapshot {
        let n = self.count as u64;
        let total = self.slots().floor() as u64;
        let loops = if self.options.repeat && !self.options.same_series { total.saturating_sub(1) / n } else { 0 };
        let acquired = if self.options.repeat { total - loops * n } else { total.min(n) };
        Snapshot { series: self.series.saturating_add(loops), acquired, finished: !self.options.repeat && total >= n }
    }
    pub fn pause(&mut self, paused: bool) {
        self.elapsed = self.slots();
        self.anchor = Instant::now();
        self.paused = paused;
    }
    pub fn rate(&mut self, fps: f64) {
        self.pause(self.paused);
        self.options.fps = fps;
    }
    pub fn advance(&mut self, n: u64) {
        self.pause(true);
        self.elapsed = self.elapsed.floor() + n as f64;
    }
    pub fn next_series(&mut self) {
        self.series = self.snapshot().series.saturating_add(1);
        self.elapsed = 0.;
        self.anchor = Instant::now();
        self.cleared = 0;
        self.error = None;
    }
    pub fn clear(&mut self) {
        self.cleared = self.slots().floor() as u64;
    }
    fn range(&self, s: Snapshot) -> std::ops::Range<u64> {
        let before = (s.series - self.series).saturating_mul(self.count as u64);
        let start = s.acquired.saturating_sub(self.options.buffer as u64).max(self.cleared.saturating_sub(before));
        start..s.acquired
    }
    fn retained(&self, id: u64) -> bool {
        mix(id) % 100 >= self.options.faults.drop_percent as u64
    }
    fn ids(&self, s: Snapshot) -> Vec<u64> {
        self.range(s).filter(|&id| self.retained(id)).collect()
    }
    fn position(&self, series: u64, id: u64) -> Option<usize> {
        let s = self.snapshot();
        (series == s.series && self.range(s).contains(&id) && self.retained(id))
            .then(|| self.first + (id % self.count as u64) as usize)
    }
}

// Stateless reproducible noise for frames, dropped IDs and fault injection.
fn mix(mut x: u64) -> u64 {
    x = x.wrapping_add(0x9e3779b97f4a7c15);
    x = (x ^ (x >> 30)).wrapping_mul(0xbf58476d1ce4e5b9);
    x = (x ^ (x >> 27)).wrapping_mul(0x94d049bb133111eb);
    x ^ (x >> 31)
}

pub async fn start(options: Options) -> Result<Server> {
    ensure!((0.01..=100000.).contains(&options.fps), "FPS must be between 0.01 and 100000");
    ensure!((1..=100000).contains(&options.buffer), "Buffer must hold 1–100000 images");
    ensure!(
        options.faults.failure_percent <= 100 && options.faults.drop_percent <= 100,
        "Percentages must be between 0 and 100"
    );
    ensure!(
        options.faults.latency_ms <= 60000 && options.faults.jitter_ms <= 60000,
        "Maximum delay per setting is 60000 ms"
    );
    let (source, first, count, shape, metadata) = tokio::task::spawn_blocking({
        let options = options.clone();
        move || Source::open(&options)
    })
    .await??;
    let listener = tokio::net::TcpListener::bind((std::net::Ipv4Addr::LOCALHOST, options.port)).await?;
    let detector = Detector {
        series: options.series,
        options,
        first,
        count,
        shape,
        metadata,
        paused: false,
        anchor: Instant::now(),
        elapsed: 0.,
        cleared: 0,
        error: None,
    };
    server::serve(listener, Arc::new(Mutex::new(detector)), source)
}

pub async fn run(options: Options) -> Result<()> {
    let server = start(options).await?;
    println!("Simulated detector listening on {} (SIMPLON 1.8.0)", server.url);
    println!("Press Ctrl+C to stop");
    tokio::signal::ctrl_c().await?;
    Ok(())
}
