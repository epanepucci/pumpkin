mod app;
mod catalogue;
mod rotation;
mod bookmarks;
mod cbf_loader;
mod config;
mod contrast;
mod browse_pattern;
mod data_browser;
mod dozor;
mod png_export;
mod frame;
mod frame_loader;
mod geometry;
mod hdf5_loader;
mod image_render;
mod line_profile;
mod mask_api;
mod mask_editor;
mod projections;
mod monitor;
mod monitor_prefetch;
mod numeric;
mod recent_files;
mod remote;
mod simulator;
mod text;
mod tiff_loader;
mod tools_lock;
mod viewport;

use std::path::PathBuf;

use app::PumpkinApp;
use contrast::ContrastState;
use clap::Parser;
use viewport::{OverlaySettings, ResolutionRing};

use crate::config::Config;
use crate::image_render::Colormap;

#[derive(Parser)]
#[command(name = "pumpkin", about = "X-ray diffraction viewer")]
struct Args {
    #[command(subcommand)]
    command: Option<Command>,

    /// Base URL of the DCU; if given, connects automatically on startup.
    /// Overrides the config file value.
    #[arg(long)]
    dcu_url: Option<String>,

    /// Monitor poll interval in milliseconds. Overrides the config file value.
    #[arg(long)]
    poll_period_ms: Option<u64>,

    /// Path to a TOML config file.
    /// Defaults to $HOME/.config/pumpkin/config.toml if not given.
    #[arg(long)]
    config: Option<PathBuf>,

    /// Prompt for a numerical "Eiger Tools" password, print the config line holding
    /// its hash, and exit.
    #[arg(long)]
    hash_password: bool,
}

#[derive(clap::Subcommand)]
enum Command {
    /// Serve a simulated EIGER monitor on localhost without opening the GUI.
    Simulate(simulator::Options),
}

/// Ensure HDF5_PLUGIN_PATH points to an existing directory.
///
/// The bundled static HDF5 (hdf5-src) bakes in the Cargo build output dir as
/// its default plugin path.  That directory only exists during `cargo build`
/// and is missing at runtime, causing H5Dread to fail with "can't open
/// directory".  Setting HDF5_PLUGIN_PATH to any real directory suppresses
/// that error.  We prefer a directory that actually contains the bitshuffle
/// plugin (filter 32008, used by DECTRIS EIGER by default) so those files
/// open without extra configuration.
fn setup_hdf5_plugin_path(config_path: Option<&std::path::Path>) {
    if std::env::var("HDF5_PLUGIN_PATH").is_ok() {
        return; // already set by the user — respect it
    }

    let plugin_filenames = [
        "libH5Zbshuf.so",
        "libhdf5_bshuf.so",
        "libh5bshuf.so",
        "libH5Zbshuf.dylib",
        "libhdf5_bshuf.dylib",
        "libh5bshuf.dylib",
        "libH5Zbshuf.bundle",
        "libhdf5_bshuf.bundle",
        "libh5bshuf.bundle",
    ];

    // Config-specified path takes priority over auto-discovery candidates.
    let mut candidates: Vec<String> = Vec::new();
    if let Some(p) = config_path {
        candidates.push(p.to_string_lossy().into_owned());
    }

    if let Ok(prefix) = std::env::var("HOMEBREW_PREFIX") {
        candidates.extend([
            format!("{prefix}/lib/plugin"),
            format!("{prefix}/lib/hdf5/plugin"),
            format!("{prefix}/opt/hdf5/lib/plugin"),
        ]);
    }

    candidates.extend([
        "/opt/homebrew/lib/plugin".to_string(),
        "/opt/homebrew/lib/hdf5/plugin".to_string(),
        "/opt/homebrew/opt/hdf5/lib/plugin".to_string(),
        "/usr/local/lib/plugin".to_string(),
        "/usr/local/lib/hdf5/plugin".to_string(),
        "/usr/local/opt/hdf5/lib/plugin".to_string(),
        "/usr/local/hdf5/lib/plugin".to_string(),
        "/usr/lib/x86_64-linux-gnu/hdf5/serial/plugins".to_string(),
        "/usr/lib/x86_64-linux-gnu/hdf5/plugins".to_string(),
        "/usr/lib64/hdf5/plugins".to_string(),
    ]);
    if let Ok(home) = std::env::var("HOME") {
        candidates.push(format!("{home}/.hdf5/lib/plugin"));
    }

    // Prefer a directory that has the bitshuffle plugin.
    for dir in &candidates {
        let dir_path = std::path::Path::new(dir.as_str());
        if plugin_filenames.iter().any(|name| dir_path.join(name).exists()) {
            // Safety: called before any threads are spawned.
            unsafe { std::env::set_var("HDF5_PLUGIN_PATH", dir) };
            eprintln!("HDF5_PLUGIN_PATH set to: {dir}");
            return;
        }
    }

    // No bitshuffle plugin found.  Still need to point HDF5 at a directory
    // that exists — otherwise the bundled HDF5's baked-in (missing) path
    // causes H5Dread to fail entirely.  Use ~/.hdf5/lib/plugin (HDF5's own
    // standard user plugin dir), creating it if necessary.
    let fallback = std::env::var("HOME")
        .map(|h| format!("{h}/.hdf5/lib/plugin"))
        .unwrap_or_else(|_| "/tmp".to_string());
    std::fs::create_dir_all(&fallback).ok();
    unsafe { std::env::set_var("HDF5_PLUGIN_PATH", &fallback) };
}

fn main() -> anyhow::Result<()> {
    let args = Args::parse();

    if args.hash_password {
        let password = rpassword::prompt_password("Numerical password: ")?;
        let hash = tools_lock::hash_password(&password)?;
        anyhow::ensure!(rpassword::prompt_password("Repeat: ")? == password, "the passwords do not match");
        eprintln!("Add this line to the config file, above the first [section]:");
        println!("eiger_tools_password_hash = '{hash}'");
        return Ok(());
    }

    // Load config: explicit path → error if missing; default path → silent skip.
    let (cfg, cfg_path) = match args.config {
        Some(ref path) => (Config::load(path)?, Some(path.clone())),
        None => Config::load_default(),
    };

    if let Some(path) = &cfg_path {
        eprintln!("Loaded config from: {}", path.display());
    } else {
        eprintln!("No config file found, using defaults.");
    }

    // Must be called before any HDF5 operations and before threads are spawned.
    setup_hdf5_plugin_path(cfg.hdf5_plugin_path.as_deref());

    if let Some(Command::Simulate(options)) = args.command {
        return tokio::runtime::Runtime::new()?.block_on(simulator::run(options));
    }

    // CLI args take precedence over config file values.
    let dcu_url_from_cli = args.dcu_url.is_some();
    // The Eiger Tools section talks to the DCU, so it is only offered when a DCU URL
    // was actually given (not the localhost fallback below).
    let eiger_tools_enabled = args.dcu_url.as_deref().or(cfg.dcu_url.as_deref())
        .is_some_and(|u| !u.trim().is_empty());
    let dcu_url = args.dcu_url
        .or(cfg.dcu_url.clone())
        .unwrap_or_else(|| "http://localhost".to_string());

    let poll_period_ms = args.poll_period_ms
        .or(cfg.poll_period_ms)
        .unwrap_or(500);

    let unfocused_poll_period_ms = cfg.unfocused_poll_period_ms.unwrap_or(2000);
    let monitor_pause_ms = cfg.monitor_pause_ms.unwrap_or(2000);
    let idle_pause_secs = cfg.pause_if_idle_after.unwrap_or(600);

    // auto_connect: CLI flag wins; then config file; then fall back to
    // "only if --dcu-url was given on the CLI".
    let auto_connect = cfg.auto_connect.unwrap_or(dcu_url_from_cli);

    // Build initial contrast state from config.
    let mut contrast = ContrastState::default();
    if let Some(ref name) = cfg.contrast.colormap {
        contrast.colormap = parse_colormap(name);
    }
    if let Some(a) = cfg.contrast.gamma_correction {
        contrast.gamma_correction = a;
    }

    // Build initial overlay settings from config.
    let mut overlays = OverlaySettings::default();
    if let Some(e) = cfg.resolution_rings.enabled {
        overlays.show_resolution_rings = e;
    }
    if let Some(c) = cfg.resolution_rings.color {
        eprintln!("Applying resolution_rings.color: {:?}", c);
        overlays.ring_color = egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]);
    }
    if let Some(w) = cfg.resolution_rings.stroke_width {
        overlays.ring_stroke_width = w;
    }
    if let Some(s) = cfg.resolution_rings.font_scale {
        overlays.ring_font_scale = s;
    }
    if let Some(rings) = cfg.rings {
        overlays.resolution_rings = rings
            .into_iter()
            .map(|r| match r.label {
                Some(label) => ResolutionRing::with_label(r.resolution, label),
                None => ResolutionRing::new(r.resolution),
            })
            .collect();
    }
    if let Some(e) = cfg.beam_center.enabled {
        overlays.show_beam_center = e;
    }
    if let Some(c) = cfg.beam_center.color {
        eprintln!("Applying beam_center.color: {:?}", c);
        overlays.beam_center_color = egui::Color32::from_rgba_unmultiplied(c[0], c[1], c[2], c[3]);
    }
    if let Some(w) = cfg.beam_center.stroke_width {
        overlays.beam_center_stroke_width = w;
    }
    if let Some(x) = cfg.hover_tooltip_offset_x {
        overlays.hover_tooltip_offset.x = x;
    }
    if let Some(y) = cfg.hover_tooltip_offset_y {
        overlays.hover_tooltip_offset.y = y;
    }
    if let Some(r) = cfg.loupe_radius {
        overlays.loupe_radius = r;
    }
    overlays.show_projections = cfg.projections.enabled.unwrap_or(false);
    overlays.projections_log = cfg.projections.log.unwrap_or(false);
    overlays.projections_mean = cfg.projections.mean.unwrap_or(false);

    // Build a tokio runtime and run it in a background thread so that async
    // monitor polling coexists with the egui event loop on the main thread.
    let rt = tokio::runtime::Builder::new_multi_thread().enable_all().build()?;
    let _guard = rt.enter();

    let remote_port = cfg.remote_port.unwrap_or(8100);
    let commands_file = cfg.commands_file.clone();
    let commands_file_enabled = cfg
        .commands_file_enabled
        .unwrap_or(commands_file.is_some());
    let commands_file_poll_interval_ms = cfg.commands_file_poll_interval_ms.unwrap_or(500);

    let native_options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_title("Pumpkin — X-ray diffraction viewer")
            .with_icon(eframe::icon_data::from_png_bytes(include_bytes!("../artwork/pumpkin-256.png"))?)
            .with_inner_size([1280.0, 900.0])
            .with_min_inner_size([640.0, 480.0]),
        renderer: eframe::Renderer::Wgpu,
        ..Default::default()
    };

    let splash_folder = cfg.splash_folder.clone();
    let ui_scale = cfg.ui_scale;
    let tools_password_hash = cfg.eiger_tools_password_hash.clone();
    let data_browser_cfg = match &cfg.browser {
        Some(browser) => {
            if cfg.data_browser.is_some() {
                eprintln!("Warning: config has both [browser] and [data_browser]; using [browser]");
            }
            let c = browser.to_data_browser_config();
            if let Some(e) = &c.error {
                eprintln!("Warning: {e}");
            }
            Some(c)
        }
        None => {
            if let Some(old) = &cfg.data_browser {
                eprintln!(
                    "Warning: [data_browser] is deprecated and will be removed; replace it with:\n\n{}\n",
                    crate::browse_pattern::equivalent_browser_toml(old)
                );
            }
            cfg.data_browser.clone()
        }
    };

    eframe::run_native(
        "pumpkin",
        native_options,
        Box::new(move |cc| {
            if let Some(scale) = ui_scale {
                cc.egui_ctx.set_pixels_per_point(scale);
            }
            let remote_rx = remote::start_remote_listener(remote_port, cc.egui_ctx.clone());
            Ok(Box::new(PumpkinApp::new(cc, dcu_url, poll_period_ms, unfocused_poll_period_ms, monitor_pause_ms, idle_pause_secs, auto_connect, contrast, overlays, splash_folder, remote_rx, commands_file, commands_file_enabled, commands_file_poll_interval_ms, data_browser_cfg, tools_password_hash, eiger_tools_enabled)))
        }),
    )
    .map_err(|e| anyhow::anyhow!("eframe error: {e}"))?;

    Ok(())
}

fn parse_colormap(name: &str) -> Colormap {
    match name.to_lowercase().as_str() {
        "standard" => Colormap::Standard,
        "grayscale" | "greyscale" => Colormap::Grayscale,
        "inferno" => Colormap::Inferno,
        "rocket" => Colormap::Rocket,
        "heat" => Colormap::Heat,
        other => {
            eprintln!("Warning: unknown colormap '{other}', using Inferno");
            Colormap::Inferno
        }
    }
}

#[cfg(test)]
fn run_test_ui(ctx: &egui::Context, input: egui::RawInput, ui: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
    let mut output = ctx.run_ui(input, ui);
    // Headless tests inspect shapes and interactions without a texture renderer.
    output.textures_delta.clear();
    output
}
