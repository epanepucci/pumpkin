# Working on Pumpkin

Pumpkin is a Rust desktop viewer for X-ray diffraction images, built with eframe and egui. It supports offline datasets and live DECTRIS EIGER monitoring. Preserve quantitative measurements, responsive frame browsing and the distinction between file data and live detector state.

Read `README.md` for setup and `MANUAL.md` for user-facing behaviour. Check the current implementation when they disagree. Some README screenshots predate the current layout.

## Working with the maintainer

- For an evaluation or proposal, inspect the code first. Explain the scientific implications, UI trade-offs and performance costs. Separate measured results from estimates. When asked to implement agreed phases, carry forward subsequent corrections.
- Keep changes focused. Check `git status -sb` and the diff before editing or committing. Preserve unrelated and uncommitted work. An undo request normally refers to the most recent change.
- Keep the manual, in-app help and tooltips consistent with changed controls. Report what was verified and any remaining limitations. For visible changes, a screenshot with representative data is useful. Identify synthetic examples.
- Treat implementation, commit, push, issue closure and release tagging as separate actions. Follow the scope of the request.

## Code map

| Area | Starting points |
| --- | --- |
| App state, input and viewport | `src/app.rs`, `src/viewport.rs` |
| Toolbar, timeline, Inspector and menus | `src/app/{layout,inspector,menus}.rs`, `src/numeric.rs` |
| Opening files and navigating scans | `src/{hdf5_loader,cbf_loader,frame_loader,rotation}.rs`, `src/app/navigation.rs` |
| Browser and scan history | `src/{data_browser,browse_pattern,recent_files,bookmarks,dozor}.rs` |
| Frames, geometry, rendering and export | `src/{frame,geometry,contrast,png_export}.rs`, `src/image_render/` |
| Measurements | `src/app/{ruler,profile}.rs`, `src/line_profile.rs`, `src/line_profile/`, `src/projections.rs` |
| Detector and remote control | `src/{monitor,monitor_prefetch,mask_api,mask_editor,tools_lock,remote}.rs` |
| F4 animations | `src/app/housekeeping.rs`, `src/app/housekeeping/`, `artwork/` |

## Dataset and navigation conventions

- HDF5 presents one logical series through a master file. Opening a linked `*_data_<digits>.h5` should resolve the master and select the first frame in that data file. Use actual link order and frame counts. Padding and chunk lengths vary.
- CBF stores one frame per file. Group siblings by the final run of digits before the extension and sort numerically. Preserve missing numbers. Distinguish zero-based series positions, HDF5 frame indices and CBF filename numbers. Do not assume TIFF follows CBF conventions.
- Keep timeline, Go to, paging, grouping and Dozor navigation aligned. Slider hover previews must not load images or change selection. Show only the start angle of the frame or first frame of the group.
- Preserve negative angles, reverse scans, gaps and multiple turns. Avoid modulo 360°. Degree paging follows acquisition order. Keep frame navigation usable without rotation metadata. Avoid opening every file synchronously in a long CBF series.
- Keep file I/O and detector polling off the interactive path where possible. Invalidate cached data when its frame or settings change. Avoid multiplying per-frame memory across monitor history.

## Scientific correctness

- Use detector coordinates and original counts for measurements. Keep display downsampling, colormaps, overlays and animations separate from the underlying frame. Preserve peaks is the default when zoomed out. The loupe and exports use original resolution.
- Respect masks, saturation and detector gaps. Missing measurements must remain distinguishable from measured zeroes. Use the metadata helpers for wavelength and energy fallback. Check units, both pixel pitches and missing geometry.
- For lattice repeats, use reciprocal-space vector differences in inverse ångströms. Subtracting scalar inverse resolutions fails for tangential rows. A fitted repeat alone cannot identify a unit-cell edge. Distinguish predicted positions from observations and fit errors from calibration uncertainty.
- Keep manual line profiles available. Row refinement is optional and must preserve the original line. Resample on frame changes and clear incompatible selections on resize. CSV and JSON should describe the same measurement shown on screen.
- Preserve detector mask safeguards. Use synthetic data and local mocks for tests. Avoid writing to a real detector during development.

## UI conventions

- Keep the left Browser and right Inspector independently toggleable. Prioritize image area, support narrow windows and preserve repeated Tab toggling between image-only and full UI. Respect text-entry focus and mask editing.
- Use `crate::numeric::entry` and `crate::numeric::slider` for editable numbers. Avoid `DragValue` because accidental drags change values.
- Use compact controls, meaningful tooltips and the existing muted grouping lines. Keep advanced settings out of the primary controls. Overlay settings start collapsed. Keep browser favourites and filenames together on hover, and distinguish the loaded dataset from hover.
- Right-drag selects one action at a time. Foreground is the default, with Ruler, Line Profile and Off available. Keep toolbar and Inspector state synchronized. F + left-drag must adjust foreground in every mode, including slow movements at low values.
- F4 routines are temporary viewport drawings. Preserve Mrs. Pumpkin’s white line-art appearance and use the repository artwork. Animations must leave the detector image intact.

## Verification

Use stable Rust and the checked-in lockfile. Follow `rustfmt.toml` and avoid unrelated formatting churn.

```sh
git diff --check
cargo test --locked
cargo build --locked
```

- Add `--offline` when dependencies are cached. Some tests bind local loopback sockets. Distinguish sandbox restrictions from application failures.
- Add focused regression tests alongside the relevant module. For egui interactions, use `crate::run_test_ui` and the examples in `src/app/layout.rs`. Check repeated key presses, focus, pointer gestures and grouped navigation where relevant. The font test checks new UI glyphs.
- Use synthetic fixtures with known outcomes for geometry and signal analysis. When available, check representative HDF5 and CBF data too. EIGER files may require a bitshuffle plugin. Keep machine-specific paths out of committed tests and report skipped real-data checks.
- For UI previews, isolate temporary configuration and generated files. If a preview uses a modified checkout and shared Cargo target directory, rebuild the normal application afterwards.

## Git and GitHub

- Organize commits by coherent change. Cite the relevant issue as `(#N)` and keep unrelated fixes separate. Check `git diff --cached --check` before committing.
- In this checkout, `main` tracks GitHub `upstream/main` at `epanepucci/pumpkin`. `origin` points to GitLab. Verify remotes and tracking before pushing.
- When updating an issue, describe the user-visible behaviour, limitations, verification and related commits. Close it when requested. Avoid automatic closing keywords if the issue should remain open.
- For requested releases, update the package version in `Cargo.toml` and `Cargo.lock`, verify the build and tests, and use a separate version commit. Existing tags use bare semantic versions such as `3.1.0`. Push the intended branch and release tag together when publishing.
- when the prompt begins with "new feature", create a github issue first, ask questions if necessary and update the issue with the understanding
- all commits for an issue should reference the issue
