# <img src="artwork/pumpkin.svg" width="36" alt="" align="absmiddle"> Pumpkin — X-ray Diffraction Viewer

A desktop application for viewing X-ray diffraction images from DECTRIS EIGER detectors, built with Rust and egui.

## Pumpkin in action

These short recordings use `lyso_10deg_s_1_master.h5`, a 3,600-frame lysozyme diffraction series. Expand a clip to watch it loop.

<details>
<summary><strong>Toggle the sidebars and switch to image-only view</strong></summary>

Click **Browser** on the left or **Inspector** on the right of the menu bar to toggle each sidebar independently. Press **Tab** to hide the menu bar, sidebars and timeline together. Press **Tab** again to restore your layout.

![The Browser opens, the Inspector hides and reopens, then the Browser closes. Tab hides and restores the controls.](docs/demos/sidebars.webp)

</details>

<details>
<summary><strong>Measure a row of reflections with Line Profile</strong></summary>

On the first image (frame 0), zoom in on a row of spots. Select **Inspector → Statistics and Tools → Line Profile**, then right-drag along the row. Release to inspect the intensity trace and detected peaks.

![A line drawn across a row of reflections on frame 0 opens an intensity profile with five detected peaks.](docs/demos/profile.webp)

</details>

<details>
<summary><strong>Find a dataset by name and image count</strong></summary>

Press `/` outside a text field to open search. Type `lyso`, select the `images:` suggestion and enter `3600`. The query `lyso images:3600` combines a case-insensitive text match with an exact image count.

![Search tips and autocomplete appear as the query narrows the catalogue to the lysozyme master file.](docs/demos/search.webp)

</details>

<details>
<summary><strong>Adjust contrast to bring out spots</strong></summary>

In **Inspector → Contrast**, clear **On new frame** and drag **Foreground**. Raising the upper display limit darkens the background. Lowering it makes weaker spots easier to see. The detector counts stay unchanged.

![The foreground slider changes the brightness of the diffraction pattern while the histogram marker follows it.](docs/demos/contrast.webp)

</details>

<details>
<summary><strong>Show and hide resolution rings</strong></summary>

Choose **View → Resolution rings** to compare spots with labelled d-spacings in ångströms. Choose it again to hide the rings.

![Cyan resolution rings appear around the beam centre and disappear when the menu option is cleared.](docs/demos/rings.webp)

</details>

<details>
<summary><strong>Step through a scan and jump to 90°</strong></summary>

Use **▶** to advance one frame and **▶▶** to jump by the selected interval. Hover over the timeline to preview a frame number and start angle, click to load it, then use **|◀** to return to the first image.

To jump directly to an angle, press **Ctrl+G**, type `90d` in **Frame** mode and press **Enter**. In this scan, frame 900 starts at 90°.

![The timeline advances to frames 1 and 11, then previews and loads frame 1230. Ctrl+G jumps to frame 900 at 90° before returning to frame 0.](docs/demos/navigation.webp)

</details>

<details>
<summary>Earlier Browser and Dozor screenshots</summary>

<img src="docs/pumpkin-mainwindow.png" alt="Pumpkin Diffraction Viewer" width="400">
<img src="docs/pumpkin-databrowser-dozor.png" alt="Pumpkin databrowser and dozor plots" width="400">
<img src="docs/pumpkin-databrowser-detail.png" alt="Pumpkin databrowser detail">

*Screenshots show the earlier sidebar layout. The current menu bar toggles the left Browser and right Inspector independently.*

</details>

## Features

- **App tour** — choose **Help → App tour** for a guided walkthrough. Open an image first to see zoom, pan and loupe demonstrations.
- **Live monitoring** — polls a DECTRIS DCU (Data Collection Unit) via the SIMPLON API and displays frames as they arrive
- **File browser** — open an NXmx master, a linked `*_data_<number>.h5` file or a numbered CBF sequence. Opening a data file jumps to its first frame in the full series. The bottom timeline supports scrubbing and playback
- **Data browser** — hierarchical beamline archive browser with configurable folder layouts; discovers proposals via OS group membership
- **Viewport** — zoom/pan with mouse, fit-to-view, export the current frame as PNG
- **Contrast controls** — auto (histogram percentiles of valid non-zero pixels, robust to hot pixels; also available for the visible region only) and manual min/max, gamma correction, multiple colormaps (Inferno, Standard, Grayscale, Rocket, Heat), interactive histogram with draggable background and foreground handles
- **Overlays** — configurable resolution rings (d-spacing in Å) and beam-center crosshair drawn on the image
- **Status bar and optional tooltip** — inspect pixel coordinates, counts and d-spacing (when geometry is available). The status bar also shows zoom and, on wider windows, dimensions, beam energy and detector distance.
- **Dozor integration** — resize the quality chart and scrub through frames using the shared chart and timeline axis
- **Pixel mask editor** — download a detector mask, paint and erase additions, undo or redo strokes, and review changes before a verified upload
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
cargo build --release --locked
```

### Automated builds

[Build Pumpkin](.github/workflows/build.yml) runs on pull requests, pushes
to `main`, version tags such as `3.1.0`, and manual runs from GitHub Actions.
Open **Actions → Build Pumpkin**, select a run and download the matching
archive under **Artifacts**.

| Platform | Architecture | Archive |
|---|---|---|
| Fedora 45, Ubuntu 24.04 LTS, Rocky Linux 8.10, 9 and 10 | x86_64 | `pumpkin-<distribution>-<version>-x86_64.tar.gz` |
| macOS, Apple Silicon | arm64 | `Pumpkin-macos-arm64.zip` |
| macOS, Intel | x86_64 | `Pumpkin-macos-x86_64.zip` |

Each job runs the locked release tests and checks that the built executable
can print its help. Linux builds run inside their target distribution and
include the executable, manual, README and license. Rocky 9 and 10 track
the current minor release within each major version. On macOS the workflow
verifies the ad-hoc signature and ZIP archive.

### GitHub releases

Pushing a new bare version tag such as `3.2.0` to GitHub automatically
publishes a [release](https://github.com/epanepucci/pumpkin/releases)
after all seven builds pass. The release includes generated notes, the
seven archives and a `SHA256SUMS` file. Branch pushes, pull requests and
manual runs only produce CI artifacts.

The archives do not bundle the HDF5 bitshuffle plugin. See the requirements
above for displaying compressed detector data.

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

The password-protected **Tools → Pixel mask editor** is available when a DCU URL is set, with `--dcu-url` or `dcu_url` in the config file.

### Test live monitoring offline

Open **Detector → Simulator… → Start simulator** for synthetic diffraction
images, or choose an HDF5 or CBF dataset to replay. To run the simulator
separately, start `pumpkin simulate --loop` and connect a viewer with
`pumpkin --dcu-url http://127.0.0.1:8081`. See the [manual](MANUAL.md#testing-live-monitoring-without-a-detector)
for acquisition controls and fault simulation.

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

**File → Search datasets** (`/` outside text fields or Ctrl+Shift+F) searches a local SQLite catalogue of
opened files and configured archives. Try `lysozyme exposure:<5ms since 10 weeks`.
Right-click a result to edit notes and labels. Use **Saved** for frequently used
searches. These features also work without a Browser pattern.
See [dataset search](MANUAL.md#searching-datasets) for filters, discovery and backups.

On Linux the default working directory is `/var/tmp/pumpkin-<uid>/`.
Set `PUMPKIN_CACHE_DIR` to override it with a private, per-user directory on
a **local** filesystem. All instances on the console should use the same
directory. SQLite is bundled. Give consoles distinct hostnames so their
snapshots in `~/.local/share/pumpkin/catalogues/` have distinct names.

The left Browser panel provides a hierarchical file browser for navigating beamline proposal archives. It discovers proposals by running `id -nG` and matching OS group names, then lazily loads the directory tree as the user expands nodes.

The browser layout is set with a one-line `[browser]` pattern. The older `[data_browser]` section is deprecated (see the end of this section); if both are present, `[browser]` is used.

### Pattern layout (`[browser]`)

```toml
[browser]
pattern = "/data/{visitors,proprietary}/{biomax,micromax}/{group:*-proposal}/{date}/raw/{project}/"
depth                = 2    # folders below the last part searched for scans (default 2)
files                = ["*_master.h5", "*.cbf"]  # scan file names (default)
recent_monitored_max = 20   # "Recent scans" files remembered (default 20; 0 = none)
proposal_digits      = 8    # proposal numbers must have exactly 8 digits (default 0 = any)
sort_desc            = ["date"]  # levels listed newest first (default ["date"])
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

### Old layout (`[data_browser]`, deprecated)

The older `[data_browser]` section (`proposal_source`, `[[data_browser.levels]]`, `datasets`) still works but is deprecated and will be removed. When pumpkin starts with it, it prints the equivalent `[browser]` section to paste in its place. For the old default layout that is:

```toml
[browser]
pattern = "/data/visitors/biomax/{group:*-group}/{date}/raw/{samples}/"
files = ["*_master.h5"]
depth = 2
proposal_digits = 8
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
