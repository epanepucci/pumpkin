# Pumpkin — X-ray Diffraction Viewer

A desktop application for viewing X-ray diffraction images from DECTRIS EIGER detectors, built with Rust and egui.

<img src="docs/pumpkin-mainwindow.png" alt="Pumpkin Diffraction Viewer" width="400">
<img src="docs/pumpkin-databrowser-dozor.png" alt="Pumpkin databrowser and dozor plots" width="400">
<img src="docs/pumpkin-databrowser-detail.png" alt="Pumpkin databrowser detail">

## Features

- **Live monitoring** — polls a DECTRIS DCU (Data Collection Unit) via the SIMPLON API and displays frames as they arrive
- **File browser** — open HDF5 (NXmx master files) and TIFF images from disk; scrub through frames in a series
- **Data browser** — hierarchical beamline archive browser with configurable folder layouts; discovers proposals via OS group membership
- **Viewport** — zoom/pan with mouse, fit-to-view, export the current frame as PNG
- **Contrast controls** — auto (histogram percentiles of valid non-zero pixels, robust to hot pixels; also available for the visible region only) and manual min/max, gamma correction, multiple colormaps (Inferno, Standard, Grayscale, Rocket, Heat), log-scale histogram
- **Overlays** — configurable resolution rings (d-spacing in Å) and beam-center crosshair drawn on the image
- **Hover tooltip** — balloon near the cursor showing pixel coordinates, raw value, and d-spacing at that position (requires beam geometry metadata)
- **Dozor integration** — display per-frame quality scores (Dozor score, spot count, visible resolution) loaded from a JSON file
- **Remote control** — TCP socket (default port 8100) and optional commands file for external tools to push `{"file": ..., "frame": ...}` commands
- **Idle pause** — automatically slows or pauses monitor polling when the window is idle to avoid hammering the detector

## Requirements

- Linux (X11 or Wayland) or macOS
- Rust stable toolchain
- Linux system packages: `libxkbcommon`, `gtk3`, `zlib`, Vulkan loader (`vulkan-loader` + `mesa-vulkan-drivers` for software fallback)
- macOS build tools: Xcode Command Line Tools plus `cmake` (`brew install cmake` if needed)
- HDF5 bitshuffle plugin if reading DECTRIS EIGER files with bitshuffle compression (`libH5Zbshuf.so` on Linux, `libH5Zbshuf.dylib` or `.bundle` on macOS)

## Building

```bash
cargo build --release
```

### macOS app bundle

Build a double-clickable app bundle and zip archive:

```bash
scripts/build-macos.sh          # outputs builds/Pumpkin.app and builds/Pumpkin-macos-<arch>.zip
open builds/Pumpkin.app
```

The app is ad-hoc signed for local use when `codesign` is available. It is not notarized, so distributing it outside your machine may still require Gatekeeper approval or a Developer ID signing/notarization step.

If DECTRIS EIGER files require bitshuffle, install the HDF5 bitshuffle plugin and either put it in a standard Homebrew/HDF5 plugin directory or set `hdf5_plugin_path` in `config.toml`. Finder-launched apps do not inherit shell environment variables reliably, so config-based plugin paths are preferred on macOS.

### Rocky Linux 8 / RHEL 8 binary

A Docker-based build produces a binary compatible with glibc 2.28:

```bash
scripts/build-rocky8.sh          # output: builds/pumpkin-rocky8
scripts/build-rocky8.sh --no-cache
```

Runtime dependencies on the target host:

```bash
dnf install -y epel-release
dnf install -y hdf5 libxkbcommon gtk3
dnf install -y vulkan-loader
dnf install -y mesa-vulkan-drivers   # software Vulkan fallback (no GPU)
```

## Usage

```
pumpkin [OPTIONS]

Options:
  --dcu-url <URL>          Base URL of the DCU (e.g. http://192.168.1.100)
  --poll-period-ms <MS>    Monitor poll interval in milliseconds
  --config <PATH>          Path to a TOML config file
  --hash-password          Print the config line for an "Eiger Tools" password and exit
```

When `--dcu-url` is given on the command line, pumpkin connects automatically on startup.

The "Eiger Tools" section is only shown when a DCU URL is set, with `--dcu-url` or `dcu_url` in the config file.

## Configuration

Pumpkin reads `~/.config/pumpkin/config.toml` by default (or the path given by `--config`). All fields are optional.

```toml
dcu_url                        = "http://192.168.1.100"
poll_period_ms                 = 500      # focused-window poll rate
unfocused_poll_period_ms       = 2000     # poll rate when window is not focused
monitor_pause_ms               = 2000     # pause live updates for N ms after zoom/pan
pause_if_idle_after            = 600      # pause monitoring after N seconds idle (0 = never)
auto_connect                   = true     # connect to DCU automatically on startup
ui_scale                       = 1.0      # pixels-per-point; increase for HiDPI
remote_port                    = 8100     # TCP remote-control port
commands_file                  = "/tmp/pumpkin-command.txt"
commands_file_enabled          = true
commands_file_poll_interval_ms = 500
hdf5_plugin_path               = "/usr/lib64/hdf5/plugins"  # override bitshuffle search
eiger_tools_password_hash      = '$argon2id$...'  # from --hash-password; locked if absent
splash_folder                  = "/path/to/splash-images"   # random PNG shown when idle

[contrast]
colormap = "Inferno"   # Standard | Grayscale | Inferno | Rocket | Heat

[projections]          # intensity profiles under and right of the image (Ctrl+I)
enabled = false        # shown at startup
log     = false        # logarithmic scale
mean    = false        # mean of each column/row instead of the sum

[resolution_rings]
enabled      = true
color        = [0, 200, 255, 200]   # [R, G, B, A]  0–255
stroke_width = 1.0
font_scale   = 1.0

[beam_center]
enabled      = true
color        = [0, 200, 255, 200]
stroke_width = 1.5

# Hover tooltip balloon offset from the mouse pointer (screen pixels, default 20):
hover_tooltip_offset_x = 20
hover_tooltip_offset_y = 20

# Override the default ring set (d-spacing in Å):
[[rings]]
resolution = 3.897
label = "ice 3.9"

[[rings]]
resolution = 3.669
```

## Data Browser

The side panel includes a hierarchical file browser for navigating beamline proposal archives. It discovers proposals by running `id -nG` and matching OS group names, then lazily loads the directory tree as the user expands nodes.

The browser layout is set with either a one-line `[browser]` pattern (below) or the older `[data_browser]` section. If both are present, `[browser]` is used.

### Pattern layout (`[browser]`)

```toml
[browser]
pattern = "/data/{visitors,proprietary}/{biomax,micromax}/{group:*-proposal}/{date}/raw/{project}/"
depth                = 2    # folders below the last part searched for scans (default 2)
files                = ["*_master.h5", "*.cbf"]  # scan file names (default)
recent_monitored_max = 20   # "Recent scans" files remembered (default 20; 0 = none)
```

Each part of the pattern between `/` is one of:

| Part | Meaning |
|---|---|
| `data`, `raw` | A fixed folder, entered without showing it in the tree. |
| `{a,b,c}` | Any of these folders (only before the first `{name}` part). The **last** such part gives the top level of the tree, one entry per alternative (`biomax`, `micromax`). Earlier ones are **merged**: each entry searches all of them, and folders with the same name in several of them are one row. |
| `{group:GLOB}` | Optional, and then the first `{...}` part: the proposal folder. Your OS groups (`id -nG`) are matched against GLOB, which has exactly one `*`; the part matched by `*` is the folder name: group `20170251-proposal` → folder `20170251`. Only proposals with a folder are listed. |
| `{name}` / `{name:GLOB}` | A level of the tree listing the folders found there (only those matching GLOB, if given). `{date}` lists only `YYYYMMDD` folders, newest first. |

`depth` (or `search_depth`) is how many folders below the last part are searched for scans. Folder names in the pattern are matched exactly. A pattern that can't be used is reported under "My proposals".

The example above, for a member of group `20170251-proposal`, searches `/data/{visitors,proprietary}/{biomax,micromax}/20170251/` and shows:

```
My proposals
├── biomax              ← visitors/biomax + proprietary/biomax
│   └── 20170251
│       ├── 20240415    ← date
│       │   └── project_n
│       │       └── scans…
│       └── 20240301    ← same date in both locations: one row
│           ├── project_1
│           └── project_2
└── micromax
    └── …
```

With `pattern = ".../{group:*-proposal}/{date}/"` and `depth = 5`, the scans are listed directly under each date.

Without `{group:...}` there are no proposals and the pattern's first level is the top level: `pattern = "/home/raw/{folders}"` lists each folder of `/home/raw` with its scans, and `pattern = "/home/raw/"` lists the scans under `/home/raw`.

### Detailed layout (`[data_browser]`)

### How it works

Each proposal maps to a directory under `base_path`. Below proposals, the browser traverses the levels you define — each level lists subdirectories of its parent, optionally descending into a fixed intermediate subdirectory first (`subdir`). At the leaf of the last level, it searches for dataset master files matching `file_suffix`.

### Configuration

```toml
[data_browser]
recent_monitored_max = 20   # "Recent scans" files remembered (default 20; 0 = none)

[data_browser.proposal_source]
base_path          = "/data/visitors/biomax"
# OS group suffix used to identify proposals: "20240001-group" → proposal "20240001"
group_suffix       = "-group"
# Required digit count for the proposal ID (0 = no constraint)
proposal_id_digits = 8

# One [[data_browser.levels]] block per directory level between proposals and datasets.
# Omit all levels to browse datasets directly under each proposal directory.

[[data_browser.levels]]
label        = "dates"    # shown in the filter bar hint
date_only    = true       # hide directories whose names are not YYYYMMDD
date_dir_len = 8
sort_desc    = true       # show most recent dates first

[[data_browser.levels]]
label  = "samples"
subdir = "raw"            # descend into visit/raw/ before listing sample directories

[data_browser.datasets]
file_suffix  = "_master.h5"   # filename suffix that identifies dataset master files
search_depth = 2              # how many subdirectory levels to search for master files
```

The example above produces this layout:
```
/data/visitors/biomax/
└── 20240001/           ← proposal (from OS group "20240001-group")
    └── 20240315/       ← date level (date_only = true)
        └── raw/        ← fixed subdir from levels[1].subdir
            └── lyso/   ← sample level
                └── lyso_1_master.h5
```

### Examples

**Flat layout — proposal → sample → files (no date level):**
```toml
[data_browser.proposal_source]
base_path          = "/data/xrd"
group_suffix       = "-xrd"
proposal_id_digits = 6

[[data_browser.levels]]
label = "samples"

[data_browser.datasets]
file_suffix  = "_master.h5"
search_depth = 1
```

**Datasets directly under proposals (no intermediate levels):**
```toml
[data_browser.proposal_source]
base_path          = "/mnt/detector/runs"
group_suffix       = "-users"
proposal_id_digits = 0   # accept any non-empty prefix

# No [[data_browser.levels]] entries

[data_browser.datasets]
file_suffix  = "_master.h5"
search_depth = 3
```

## Remote Control

External tools can push a file and frame number to display by sending newline-delimited JSON to the TCP socket:

```bash
echo '{"file": "/data/run1_master.h5", "frame": 42}' | nc localhost 8100
```

They can also open a file and start movie playback at a given frame rate:

```bash
echo '{"file": "/data/run1_master.h5", "movie": 10}' | nc localhost 8100
```

An fps of `0` stops playback and reverts the display to the live monitor feed (the `file` field is ignored in this case):

```bash
echo '{"file": "/data/run1_master.h5", "movie": 0}' | nc localhost 8100
```

For each command sent over the TCP socket, the app writes back one line once the command has actually been applied: `ok` on success, or `error: <message>` if the command couldn't be parsed, the file failed to load, or (for `movie`) playback couldn't start. A connection can send multiple newline-delimited commands and will get one reply line per command, in order.

The same JSON formats are accepted in the commands file configured via `commands_file` in `config.toml`, though that path has no client connection to reply to, so failures there are only logged to stderr. The file is watched with inotify (Linux) plus polling, so writes on NFS/GPFS-backed paths are handled reliably.

## Deployment

The `pumpkin.sh` launcher is intended for beamline deployments where multiple beamlines share a single binary with per-beamline config files:

```bash
MAX_BEAMLINE=mx1 ./pumpkin.sh
```

It resolves `config-${MAX_BEAMLINE}.toml` relative to the binary and passes it via `--config`.
