# Pumpkin User Manual

Pumpkin displays X-ray diffraction images from DECTRIS EIGER detectors. It can
follow a detector live through the DCU, or open finished datasets from disk.

For installation, building and the full configuration reference see
[README.md](README.md). This manual explains how to *use* the program.

## Contents

1. [Starting Pumpkin](#1-starting-pumpkin)
2. [The window](#2-the-window)
3. [Looking at an image](#3-looking-at-an-image)
4. [Contrast and colour](#4-contrast-and-colour)
5. [Opening data](#5-opening-data)
6. [Live monitoring](#6-live-monitoring)
7. [Browsing a dataset](#7-browsing-a-dataset)
8. [Measuring: hover, loupe and line profile](#8-measuring-hover-loupe-and-line-profile)
9. [Overlays and resolution rings](#9-overlays-and-resolution-rings)
10. [Dozor quality plot](#10-dozor-quality-plot) and [pixel mask editor](#pixel-mask-editor)
11. [Saving a PNG](#11-saving-a-png)
12. [Remote control](#12-remote-control)
13. [Files Pumpkin keeps](#13-files-pumpkin-keeps)
14. [Keyboard and mouse reference](#14-keyboard-and-mouse-reference)
15. [Troubleshooting](#15-troubleshooting)

---

## 1. Starting Pumpkin

```
pumpkin [--dcu-url <URL>] [--poll-period-ms <MS>] [--config <PATH>]
```

| Option | Meaning |
|---|---|
| `--dcu-url <URL>` | Address of the DCU, e.g. `http://192.168.1.100`. Pumpkin connects automatically at start-up. |
| `--poll-period-ms <MS>` | How often to ask the detector for new frames. |
| `--config <PATH>` | Use this config file instead of `~/.config/pumpkin/config.toml`. |

With no options, Pumpkin starts with an empty viewport (or a splash image if
one is configured). You can then open a file or connect to a detector from the File or Detector menu.

Everything described here can be preset in the config file; see the README.

## 2. The window

The diffraction image occupies the center of the window. Use the buttons at
opposite ends of the menu bar to show or hide the side panels. Each panel
title repeats the icon and name of its button. On smaller
windows the buttons show just the left and right panel icons. When space
is tight during monitoring, open **Menu** to reach the usual menus.

* **Browser** opens the archive on the left when configured.
* **Inspector** opens on the right. Expand **Statistics and Tools** for the
  line profile, integral projection, ruler and peak finder.
  Both panels can be open at once. Drag their edges to resize.
* The **timeline** below the image appears for multi-frame datasets and
  detector history.
* **Tab** hides the menu bar, panels and timeline together. Press it again
  to restore the same panel selection.

The **File** status beside Inspector means a saved dataset is open and live
monitoring is off. The **File** menu on the left contains file commands.

The menu bar groups commands by task.

* **File** opens files, saves PNGs and copies images.
* **View** controls panels, the Dozor chart, beam center, resolution rings, zoom and fullscreen.
* **Image** provides frame selection, contrast, measurement tools and the pixel tooltip.
* **Detector** connects to the DCU and controls live monitoring.
* **Tools** contains the optional pixel mask editor, right-drag actions and Preferences.
  Preferences has five tabs — **General**, **Overlays**, **Analysis**, **Export** and
  **Remote**. It remembers the last tab during the session.
* **Help → Usage and controls** (**?** or **F10**) opens **General usage** with a quick
  guide to viewing images. Select **Keybindings** for keyboard shortcuts or
  **Mouse bindings** for pointer gestures. All three tabs show the version and uptime.

Press **F11** to toggle fullscreen. **Esc** also leaves fullscreen. If a dialog,
menu or text edit is active, **Esc** dismisses or cancels it first. Press **Esc**
again to leave fullscreen.

### App tour

Choose **Help → App tour** to walk through the menus and Inspector. The
orange outline marks the control described on the card. If the archive
browser is configured, the tour also points out its button.

* Use **Next** and **Back** or the right and left arrow keys to move between steps.
* **Play tour** advances every seven seconds. **Space** toggles automatic
  advancement. **Exit** or **Esc** ends the tour at any time.

Start with an image open to see additional demonstrations. An orange pointer
shows where to scroll to zoom, left-drag to pan and hold **Z** for the loupe.
The card names the gesture being demonstrated. Watch the preview without
performing the gesture yourself. The tour temporarily rearranges the panels
and uses a separate view of the image. Your zoom, pan, tool and measurements
are preserved. Playback and live monitoring can continue during the tour.

### Dataset metadata

Open **Inspector → Metadata** to see Acquisition, Beam, Geometry and Detector.
Only available fields are shown. Hover over a shortened value to read it in
full. The image overlay and **Collected** field show local collection times
as **Today at 13:23**, **yesterday at 22:45** or **2025-12-30 08:15**.
Timestamps without a time zone are treated as local. Hover over **Collected**
to see the original timestamp. Both copy formats preserve it.

The two copy icons beside **Metadata** work even when collapsed.
The overlapping sheets copy all sections as plain text. The sheets marked
`{}` copy formatted JSON with numeric values, units in field names and
`null` for unavailable fields. A check mark confirms the copy.

Pumpkin uses the incident energy when reported. Otherwise it calculates
energy in keV as `12.39842 / wavelength in Å`. Hover over Energy to see
when the value was calculated. The status bar and PNG metadata use the same
energy, with PNG values stored in eV.

## 3. Looking at an image

| Action | Effect |
|---|---|
| Scroll wheel | Zoom in and out around the mouse pointer. |
| Left-button drag | Pan. |
| **Ctrl+0** | Fit the whole image into the viewport. |
| **Ctrl+1** | Zoom to 1:1 (one screen pixel per detector pixel). |

Click the zoom percentage at the bottom right to choose **Fit image** or
**Actual size**. Both commands are also in **View**.

In **Tools → Preferences → General**, adjust **Wheel zoom speed** under
**Viewport**. The **Touchpad** section has separate swipe sensitivity and
direction controls, plus **Pinch to zoom** (on by default).

### Touchpad gestures

Double-tap and hold the second tap, then drag to pan. This uses the system's
tap-and-drag setting. Swipe vertically with two fingers to zoom around the
pointer. Pinch works when the system sends a pinch gesture to Pumpkin.
Scrolling over panels and dialogs leaves the image zoom unchanged.

Hold **F**, **R** or **L** before starting a drag to adjust Foreground, measure
a distance or draw a Line Profile. Once the drag starts, you can release
the key. The measurement stays visible after you lift your finger. The next
right-drag uses the action you chose in **Tools → Right-drag**.

If the system does not identify the device, Pumpkin uses touchpad settings
for pixel or fractional-line scroll events. Whole-line events use the wheel
setting. On laptops that report both devices the same way, the same speed
control applies to both.

When you zoom in far enough (about 15 screen pixels per detector pixel), the
raw value of each pixel is printed on top of it.

**Black pixels** are either masked detector pixels (gaps, dead pixels) or
saturated pixels.

## 4. Contrast and colour

The **Contrast** section (in the *Inspector*) controls how raw counts map to
colours. The image is mapped linearly between two values:

* **Background**: counts at or below this are shown as the lowest colour.
* **Foreground**: counts at or above this are shown as the highest colour.

Both sliders are logarithmic, so small values are easy to reach. You can also
click the number next to a slider and type an exact value.

### Auto contrast

* **On new frame**: when ticked, the contrast is recomputed for every new frame. The
  sliders are greyed out while it is on. Ticking is the default.
* **Full image**: compute the auto contrast once for the current frame.
* **Visible area**: compute it from only the part of the image currently visible.
  Useful after zooming in on a weak feature.
* **On pan or zoom**: recompute the region contrast after every pan or zoom.

Auto contrast looks only at valid pixels (not masked, not saturated, not zero)
and uses percentiles rather than the maximum, so a few hot pixels don't wash
out the image.

### Adjusting by hand

* Adjust **Foreground** in the main contrast panel. Expand **Advanced contrast**
  to adjust **Background** and **Gamma**.
* **Right-drag horizontally** (default) or **hold F and left-drag** to change
  Foreground without touching the side panel. Dragging right brightens the
  image, dragging left darkens it. This switches off automatic adjustment on new frames. The image does not
  pan while F is held.
* **Gamma**: raises the normalised value to a power. 1.0 is linear; larger
  values darken the background and keep bright peaks visible.

### Histogram

The histogram uses a logarithmic intensity axis so weak signals have more
room. Hover to read the intensity. Drag the green lower handle to change
**Background** or the red upper handle to change **Foreground**. Clicking
the plot moves the nearer handle. Either action switches off both automatic
contrast options. The sliders and numeric inputs show the same values.

Under **Advanced contrast**, **Log bins** changes the vertical frequency
scale and **Bins** sets the number of intensity bins.

### Downsampling

Under **Advanced contrast → Downsampling**, choose how Pumpkin displays
a frame when several detector pixels share one screen pixel.

- **Preserve peaks** (default) keeps the strongest valid signal in each
  block. Small reflections stay visible, but noise can also appear brighter.
- **Balanced** blends 75% of the peak with 25% of the block average.
- **Average** smooths the background and can dim small reflections.
- **Nearest** samples a single detector pixel and can skip small reflections.

Block sizes change in powers of two, so brightness can shift as you zoom.
At 1:1 and above, all modes show the original resolution. Downsampling
only affects the viewport. Measurements, the magnifier and exports
continue to use the original frame.

### Colormap

Choose from *Inferno, Viridis, Plasma, Standard, Grayscale, Rocket, Heat*.
"Standard" runs black to white; "Grayscale" is the reverse (white for low
counts). A preview bar shows the current map. The default map can be set in
the config file (`[contrast] colormap`, which accepts Standard, Grayscale,
Inferno, Rocket and Heat).

### Force saturation

Open **Advanced contrast**, tick **Force saturation** and enter a value to treat pixels at or above that
value as saturated (drawn black), instead of the saturation value stored in the
file or reported by the detector.

## 5. Opening data

There are four ways to load images.

### Open an HDF5 file

Press **Ctrl+O** (or **Open…**) and pick the `*_master.h5` file
of a dataset. The data files must be in the same directory. Opening a file
disconnects from the live monitor.

You can also pick a numbered data file directly. For example, opening
`sample_data_0000010.h5` opens `sample_master.h5` in the same directory and
jumps to the first frame of the selected file. Any number of leading zeros
is accepted. The master must link to that file, and the preceding linked
datasets must be readable. Frame numbers remain relative to the full series,
so you can step backward into the previous file.

Pumpkin remembers the folder of the last file you opened.

### Open a CBF sequence

Select any CBF file with **Open…**. Pumpkin starts on that image. It scans
the same directory for the identical prefix followed by digits and a
case-insensitive `.cbf` extension. For example, opening `run2_007.cbf` also
finds `run2_2.cbf` and `run2_010.cbf`, skipping gaps and excluding `run3_007.cbf`.
The timeline shows the filename number and its position in the sequence.
**Ctrl+G** uses the filename number. Reopen a file to refresh the list.
Files without trailing digits open individually.

### The data browser

Numbered CBF files with the same prefix in one folder appear as a single
scan, for example `run2_*.cbf`. The image count excludes gaps. Hover to see
the starting file path. Clicking or bookmarking the row uses the lowest
available image number. Single files keep their original names.

If your beamline configures `[browser]` or legacy `[data_browser]`, **Browser**
lists proposals you belong to (found from your OS group memberships). Expand a
proposal, then its date and sample folders, and click a dataset to open it. Use
the filter box to narrow long lists.

At the top of the data browser is **Recent scans**: the datasets that
appeared while Pumpkin was connected to the detector. Newest first, up to 20
by default, with a note of how long ago each was seen. Click one to open it. Pumpkin hides
missing files and excludes them from the displayed count. The list is
remembered between sessions. The limit can be changed with
`recent_monitored_max` in the `[data_browser]` section of the config file, or
with **Tools → Preferences → General → Recent scans kept** (lowering it drops
the oldest entries; the dialog setting is not written back to the config file).

### Searching datasets

Press **/** outside a text field, press **Ctrl+Shift+F**, choose **File → Search datasets**, or use **Search
datasets…** in the Browser. **Search tips** opens alongside the search window
with examples. On narrow screens the tips appear below the filename field.
Use **Tips** to hide or show them. They reopen the next time you open Search.

Search works without a configured Browser. Opening
an HDF5 or CBF file adds its dataset to the catalogue. Live detector frames
stay separate. A linked HDF5 data file is listed under its master filename.
A numbered CBF series is listed under the lowest available filename.

Start with a few words in **Search**. Each word must match somewhere in
the dataset path, detector, sample, proposal, beamline, notes or labels.
Text matching ignores case. Use double quotes for a phrase or a literal
word such as `"yesterday"`. Prefix a word or label with `-` to exclude it.
Choose a suggestion with the arrow keys and Tab or Enter. Escape dismisses
suggestions. Click a condition below the bar to remove it.

| Example | Matches |
|---|---|
| `lysozyme jungfrau` | Both words, even in different fields |
| `filename:lyso exposure:<5ms images:>1000` | Short exposures with more than 1,000 images |
| `energy:12.67keV distance:150..200mm` | Approximate energy and an inclusive distance range |
| `kappa:0 phi:>45 beamx:2100..2200` | First-frame angles and horizontal beam centre |
| `tag:"good diffraction" -tag:processed` | A specific label without another label |
| `note:"ice ring" is:starred` | Bookmarked datasets with matching notes |
| `has:notes since 10 weeks` | Datasets with notes from acquisitions in the past ten weeks |
| `has:labels` | Datasets with at least one label |
| `has:labels -has:notes` | Labelled datasets without notes |
| `after:10monthsago before:2monthsago` | A moving date interval |
| `on:2026` | All of 2026. A bare number such as `2026` searches text. |

Use **Filters** to choose fields, comparison operators and units. The bar
updates as you change the controls. Other filters include `path:`, `detector:`,
`sample:`, `proposal:`, `beamline:`, `format:cbf`, `is:opened`, `pertrigger:`,
`triggers:`, `written:`, `photon:`, `beamy:`, `omega:` and `step:`.
Without units, use milliseconds, keV, mm, pixels or degrees. You can also
enter seconds, microseconds, eV, cm or metres in the appropriate fields.

- **Acquired** uses the collection time. **Modified** uses file timestamps.
  Pick a date using **Calendar**, type a date such as `19 Sep 2026`, or try
  `10 months ago`, `last week`, `since 10 weeks` or `September 2026`.
  Check the resolved local dates below the search bar. **Between** includes
  both days. **Before** excludes its boundary. **Last week** is the previous
  Monday through Sunday. **Last 7 days** is a rolling 168 hours.
  Months and years follow the calendar. Unknown dates do not match a date filter.
- **Saved** stores a named search. Relative dates are reevaluated when used.
  The Browser also lists saved searches and labels when available.
- **+ Add condition** combines numeric filters. **Between** includes both
  limits. **Within** takes a value and tolerance. For example, 10 ± 0.01 ms
  includes 9.9999 ms. Press Enter or move focus to apply a number.
- **Total images** uses the declared HDF5 count (images per trigger times
  triggers when available) or the number of CBF files excluding gaps.
  **Written** uses the separate written count when supplied. Exposure uses
  count time. CBF metadata represents the first available image.
- **Energy** can come from the incident energy, wavelength or detector setting.
  **Detector setting** requires a reported photon energy. Beam centres use
  detector pixels, distance uses mm and angles use the first frame in degrees
  without wrapping. Missing values do not match numeric filters.

Results appear in pages of 50. Hover for the full path and geometry, click a
star to bookmark, or click a result to open the original file. Cached results
can include files that are offline or have moved.

Pumpkin discovers configured datasets in the background. The first scan can
take time. Completed records are reused across launches. Discovery revisits
folders about once a minute and can wait 15 minutes between checks of unchanged
dataset folders. Reopen a Browser leaf to see its latest listing.
**Refresh** requests a full background reread of configured folders. It can
be expensive. Reopen a file outside those folders to update its metadata.

### Dataset notes and labels

Right-click a result or a Browser dataset and choose **Notes and labels…**.
The Inspector expands **Notes and labels** automatically when you open a dataset
with a note or label. You can collapse it again while browsing frames. Enter a label
and press Enter, or choose an existing label. After Enter the field stays focused so you can type the next label. The sidebars show labels in orange, separated by commas, with the note below them in the Inspector. Click a label in the editor to remove it from
that dataset. Right-click it to set its colour across the account.

Notes save automatically after a short pause or when the editor closes.
**Revision history** lets you copy an earlier version into the editor.
If two consoles edit the same note, review the other version, edit the text
to keep, then select **Use editor text as merged note**. Both earlier versions
remain in history.

Annotations belong to the master path or CBF series prefix in its folder.
Moving or renaming a dataset can break the association. Reusing the same
path can bring back old notes. Pumpkin leaves the experimental files untouched.
Everyone sharing the same account and home directory can see the annotations,
including their revision history.

### Live from the detector

See [Live monitoring](#6-live-monitoring).

### From another program

External tools can tell Pumpkin which file and frame to show; see
[Remote control](#12-remote-control).

## 6. Live monitoring

In **Detector → Connection…**, enter the **DCU URL** and press **Connect**
(or start Pumpkin with `--dcu-url`, or set `auto_connect` in the config).
Pumpkin polls the DCU and shows the newest frame as it arrives.

* **Pause** holds the image and stops polling. **Go live** resumes updates.
* Use the bottom timeline, arrow buttons or image list to inspect buffered
  frames. **History** stays on your selection until you choose **Go live**
  or a new detector series arrives.
* **Waiting** indicates that no current frame is available. **Monitor error**
  indicates that polling or fetching an image failed.
* **Zooming and panning pause live updates** for a couple of seconds
  (`monitor_pause_ms`), so the image doesn't change under you. It catches up
  once you stop.
* **Slower when not needed:** when the window is not focused Pumpkin polls
  less often, and after 10 minutes without any input it stops polling
  altogether to spare the detector (`pause_if_idle_after`). Any input resumes
  it.
* **Detector → Disconnect** stops monitoring. Opening a file also disconnects.

Each new detector series is added to the **Recent scans** list of the data
browser.

### Testing live monitoring without a detector

Disconnect from any detector and close the mask editor. Choose **Detector →
Simulator…** and click **Start simulator**. Pumpkin connects to a local HTTP
server and marks the viewer **SIMULATED**. The default collection repeats
3,600 synthetic frames at 10 frames per second with a 100-image buffer.
Port 0 picks an available local port. The synthetic spots are for visual
testing and do not model a crystal.

To replay real images, choose **Browse HDF5 or CBF…** before starting.
Select a master, a linked HDF5 data file or a member of a numbered CBF series.
Replay starts at the selected image (the first linked frame for a data file)
and runs to the end. **First** and **Last** override that range using inclusive,
zero-based dataset positions. Each new series starts at image ID 0. Clear
**Increment series ID on repeat** to keep numbering continuously across loops.

* **Pause** in the viewer freezes viewing while acquisition continues. Try
  browsing an older image until it expires, then choose **Go live**.
* **Pause acquisition** stops the source clock. Use **Step** to advance one
  image, **Empty buffer** to test waiting for data, or **Next series** to
  test a collection change.
* **Advanced simulation** can delay requests, add jitter, return HTTP errors,
  drop images, interrupt service or corrupt the next TIFF. To test missing
  metadata, enable that option before starting a new series.
* Closing the window leaves acquisition running. Click **SIMULATED** to reopen
  it. **Stop simulator** disconnects the viewer and leaves the configured
  detector address unchanged. Embedded simulation skips Recent scans.

For separate server and viewer processes, run these in two terminals.

```sh
pumpkin simulate --file scan_master.h5 --fps 20 --buffer 100 --loop
pumpkin --dcu-url http://127.0.0.1:8081
```

Omit `--file` for synthetic images. Without `--loop` the server retains the
last buffer after one pass. See `pumpkin simulate --help` for all options.
If automatic connection is disabled, open **Detector → Connection…** in the viewer and click **Connect**.

The server listens only on IPv4 localhost and implements the SIMPLON monitor
and metadata requests Pumpkin uses. Local clients can read replayed images
without credentials. Frames are encoded on demand as 16-bit TIFFs. Acquisition
speed controls which IDs are available, while polling and decoding determine
how many you see. This mode does not measure detector throughput.

## 7. Browsing a dataset

For a multi-frame HDF5 or CBF series, the bottom timeline shows:

* the number of frames,
* **Grouping** (HDF5 only): sum this many consecutive frames into one displayed image
  (useful for weak data). The frame index always snaps to a multiple of the
  grouping,
* a **slider** to scrub through the series,
* buttons: **|◀** first, **◀** previous, **▶** next, **▶|** last.

**Left / Right arrow keys** step through frames when the mouse is over the
viewport. Hover over the slider to preview the frame and its **start
angle** without loading the image. For grouped images the tooltip shows
the frame range and the first frame’s start angle, for example
**Frames 420–429 · ω 42.00°**.

### Go to a frame or angle

Press **Ctrl+G**, or click the frame number or angle on the timeline. The
dialog previews the destination before you press **Enter** or click **Go**.
**Esc** cancels. In **Frame** mode you can use these shortcuts.

| Input | Destination |
|---|---|
| `423` | HDF5 frame index 423 (zero-based) or CBF filename number 423 |
| `42.3d` or `42.3°` | Image covering 42.3 degrees |
| `+100` or `-10` | Move forward or back by available images |
| `+90d` or `-10d` | Add or subtract degrees from the current start angle |

In **Angle** mode, enter an absolute angle, including negative values.
Angles are not wrapped at 360°. At a boundary the image starting at that
angle wins. For repeated sweeps Pumpkin prefers the closest occurrence
to the current frame. If grouping is active, the destination is the
group containing the matched frame.

### Paging

**▶▶** or **Page Down** jumps forward. **◀◀** or **Page Up** jumps back.
Choose **Frames** or **Degrees** on a rotation timeline, then edit the
jump size. Press **Enter** or click elsewhere to apply it. **Esc** cancels
the edit. The defaults are 10 frames and 90 degrees.

Frame jumps count available images, skipping gaps and rounding up to whole
groups. Degree jumps follow acquisition order, including reverse rotations,
and select the nearest group start by angular travel. They move at least
one group when possible. Both modes stop at the ends of the series.
Detector history and datasets without usable rotation data use frame jumps.

Pumpkin reads HDF5 rotation arrays from the goniometer or transformations
group. For CBF it uses the header start angle and increment. For series
longer than 32 files it checks a sample of headers and estimates angles
from image numbers when the increment is consistent. If those headers
disagree, angle controls become available after background indexing.

Frames are read in the background, so the window stays responsive. The next
frame is read ahead of time, which makes stepping forward feel instant.

### Movie mode

Press **Ctrl+P** (or the **Play** button) to play through the series
automatically; press it again to stop. The speed is set in the **fps** box next
to the button (0.5 to 60 frames per second, default 10).

* Playback stops at the last frame. Starting from the last frame rewinds to
  the first.
* Local playback is available for HDF5 and numbered CBF sequences while disconnected.
* If frames take longer to read than the frame interval, playback runs slower
  than the chosen rate.

## 8. Measuring: hover, loupe and line profile

### Hover read-out

The bottom status bar shows the pixel coordinates and raw counts under the
pointer. Masked pixels are labelled **masked**. With geometry metadata,
the bar also shows the d-spacing in Å. Zoom is always shown for a loaded
image. Wider windows also show image dimensions and any available beam
energy and detector distance.

Turn off **Image → Pixel tooltip** to read the values in the status bar
without covering the image.

### Loupe

**Hold Z** to show a magnified view around the cursor with the pixel values.
Its size is set by `loupe_radius` in the config file (half-width in detector pixels).

### Right-drag controls

Use **Tools → Right-drag** to choose an action.
The choices are **Foreground** (default),
**Ruler**, **Line Profile** or **Off**. Only one action is active at a time.
The Ruler and Line Profile checkboxes in the Inspector also select the tool.
Unchecking the active tool returns to Foreground. **F + left-drag** adjusts
Foreground even when right-drag is off. **R + left-drag** and **L + left-drag**
use the ruler and line profile without changing the right-drag assignment.

### Ruler

Check **Inspector → Statistics and Tools → Ruler**. Hold the **right mouse button** at the first
point and drag to the second. The dimension line shows the distance in the
detector plane. It uses the horizontal and vertical pixel sizes from the
image metadata and displays millimetres (mm) or micrometres (µm). If either
pixel size is missing or invalid, the label shows pixels (px).

Right-drag a circular endpoint to move it, or start elsewhere to add another
measurement. Measurements stay anchored as you pan, zoom or browse frames
of the same size in the series. Distances appear automatically below **Ruler**
in **Statistics and Tools**. Each number in the list matches a label on the
image. Adjust the ruler's appearance and label offset in
**Tools → Preferences → Overlays → Ruler**. Click **×** beside a measurement to remove just that one.
**Clear** to the right of **Ruler** removes them all. Turning **Ruler** off
hides the lines on the image and keeps the distances in the list.
Opening a different dataset clears the measurements.

### Peak Finder

Check **Inspector → Statistics and Tools → Peak Finder** to list the strongest
local maxima in the current frame. The table starts with up to 200 peaks.
Use **+** and **−** or type a limit in **Peaks** and press Enter. Click a row
to highlight its pixel with a pink ring. Double-click to center it at **200%**
zoom, including when the peak is outside the current view.

**X** and **Y** are zero-based detector coordinates. **Counts** is the peak
pixel value before contrast adjustment, without background subtraction or
integration. The search uses the whole frame, regardless of pan and zoom.
Masked pixels are ignored. Saturated pixels and their lower shoulders cannot
be peaks. Each positive maximum must rise above its surrounding pixels,
including diagonals. A connected flat top counts once. Equal counts are
ordered by row and then column.

The list can include noise and hot pixels. It does not identify Bragg reflections.
Changing the frame or saturation threshold clears the selection and refreshes
the open table. Pause a live detector view to inspect a single frame.

### Integral Projection

Open **Statistics and Tools** in the Inspector or the Image menu.
Toggle **Integral Projection** with **Ctrl+I** or its checkbox. The plots
below and to the right of the image sum the visible columns and rows. Open
**Tools → Preferences → Analysis → Integral Projection** to switch to a logarithmic scale
or show the mean instead of the sum.

### Line Profile

Check **Inspector → Statistics and Tools → Line Profile**. Right-drag along a row of reflections.
A small live trace appears in a free corner when space permits. Release to
analyse the row and open the movable Line Profile window.
Open **Tools → Preferences → Analysis → Line Profile** to adjust sampling, lattice analysis,
background subtraction, spot markers and peak detection. Changes update the current profile.
The selection follows frames of the same size. Close the window or press
**Esc** to clear it.

**Width** controls the integration band in detector pixels (1–200). Pumpkin
samples at roughly one-pixel intervals using bilinear interpolation, summing
across the band. Masked, saturated and off-detector pixels are excluded.
Interpolation requires at least half of its weight to be valid. A sample
with an incomplete band appears as a gap, not a zero. **Subtract background**
displays counts above a local median. Detection uses this correction even
when you display the uncorrected sums.

#### Lattice analysis

**Lattice analysis** is on by default. Draw through at least three reflections
and leave a little space at each end. **Refine row direction** fits a line
through nearby spot centres. **Half-width** sets how far to search on each
side of your line (default 10 detector pixels), independently of integration
width. Disable refinement to restore the exact line you drew. Disable
lattice analysis for a manual profile with individual peak markers.

Under **Peak detection**, adjust **Minimum SNR** (default 4) to reject noise
or include weak reflections. **Separation** sets the minimum centre-to-centre
peak distance (default 3 detector pixels). **Show spot markers** toggles
the annotations on the image.

* Gold circles mark detected peaks retained in the profile.
* Red crosses mark rejected candidates.
* Mint circles show unoccupied positions predicted by the fitted period.
  **Allow missing spots** lets the fit span such gaps. A prediction does
  not establish that a reflection is present.

The fit compares candidate spacings using pair distances, autocorrelation
and agreement with integer orders. **Period** is the fitted spacing in
detector pixels. **RMS** measures positional scatter around the fit in
pixels. A small residual alone cannot establish correct indexing.

With beam centre, detector distance, pixel pitch and wavelength (or energy),
Pumpkin also fits a scattering-vector step **Δq** against reflection order.
**Repeat** is its inverse length in Å. Without a fit, labels between peaks
show the inverse vector separation for that pair, or pixel separation when
geometry is unavailable. A pair may span several orders.

Treat the repeat as an estimate from a single image on a flat detector
perpendicular to the beam. Systematic absences can make a longer repeat
indistinguishable from a shorter one. The estimate does not identify a
unit-cell edge. Inspect the markers and try another row to check the fit.

#### Inspecting peaks and fit errors

Hover over the plot to inspect the nearest peak along the horizontal axis.
Click to pin a peak, click it again to release it, or click another peak to
move the pin. A white ring identifies the selected spot on the image when
**Show spot markers** is enabled. Changing the frame or analysis settings
clears the pin.

The readout gives the distance along the profile, detector coordinates,
resolution when available, raw counts, local background, signal-to-noise
ratio and full width at half maximum (**FWHM**) in detector pixels. A white
bracket shows the width. Pumpkin interpolates the two half-height crossings
on the background-corrected trace. A clipped peak, a detector gap or a rise
towards another peak before a crossing can make the width unavailable.
**Mean FWHM** includes only retained peaks with measurable widths.

The ± values are **one standard error** of the fitted period and repeat,
given the selected peaks and their assigned orders. The repeat calculation
propagates scatter along the fitted reciprocal-space direction through the
inverse spacing. Values below 0.005 appear as **SE <0.005**. These errors
exclude detector calibration, order assignment and systematic absences.

#### Exporting a profile

Click **CSV** or **JSON** in the profile window to save the current
measurement in your home directory. Pumpkin shows the saved path and adds
a numerical suffix when a file already exists.

Both formats include raw and background-corrected samples, peak positions,
widths, relative orders, predicted positions and a fit summary with standard
errors. Filter the CSV **type** column by **sample**, **peak**, **predicted**
or **summary**. Invalid counts and unavailable measurements are blank in CSV
and null in JSON. JSON also includes frame metadata, settings, both the
drawn and measured lines, and rejected detector positions. Distances and
widths use detector pixels. Columns ending in **_A** use ångströms and
**delta_q_inv_A** uses inverse ångströms.

## 9. Overlays and resolution rings

Use **View → Beam center** to show the crosshair and **View → Resolution rings**
to show circles at chosen d-spacings. **Ctrl+R** also toggles the rings.

In **Tools → Preferences → Overlays**, expand **Beam center**, **Resolution rings**
or **Ruler** to adjust its colour and line width. Resolution rings and Ruler
also have a font scale for labels. **Offset** sets the distance from the ruler
endpoints to the dimension line in screen points. Changing appearance leaves
overlay visibility and the right-drag action unchanged.

The crosshair needs a beam position. Resolution rings also require detector
distance, pixel size and wavelength or energy.

The rings assume a flat detector perpendicular to the beam. Which d-spacings
are drawn is set in the config file with `[[rings]]` entries; for example, to
mark the typical hexagonal-ice rings:

```toml
[[rings]]
resolution = 3.90
label = "ice 3.9"

[[rings]]
resolution = 3.67

[[rings]]
resolution = 3.44

[[rings]]
resolution = 2.67

[[rings]]
resolution = 2.25
```

Sharp rings at these positions mean crystalline ice in the sample. A broad
diffuse band around 3.7 Å is water or vitreous ice rather than crystalline ice.

## 10. Dozor quality plot

The Dozor chart appears above the timeline when quality data is available.
Drag its top edge to resize. Toggle **Dozor** on the timeline or **View →
Dozor chart** to collapse and restore it at the same height.

Hover for the score, spot count and visible resolution. Click or drag across
the chart to navigate. The chart and slider share the full dataset axis,
including positions without quality data. With grouping enabled, selecting
a frame displays its group.

Pumpkin uses zero-based HDF5 indices. Dozor image 1 corresponds to frame 0
unless the result includes image 0, in which case numbering is already
zero-based. The tooltip displays both numbers.

Pumpkin looks for the result next to the standard MAX IV processing layout:

```
<date>/raw/<protein>/<sample>/<sample>_<run>_master.h5
<date>/process/<protein>/<sample>/xds_<sample>_<run>_*/ControlPyDozor_*/outDataControlPyDozor.json
```

If the file isn't in that layout, no chart is shown.

### Pixel mask editor

With a detector URL configured at startup, choose **Tools →
Pixel mask editor…**. Monitoring pauses and playback stops. Unlock using
the configured Eiger Tools password. The editor banner identifies the detector
and shows unsaved changes.

1. Choose **Download from detector**. A matching image can be displayed under
   the mask. Red pixels belong to the downloaded mask and are protected.
2. Select **Paint** and choose a brush size and classification. Left-drag
   to add green pixels. **Erase** removes only your additions. Middle-drag
   to pan while painting or erasing, or select **Pan** to move with left-drag.
3. Use **Ctrl+Z** to undo a stroke and **Ctrl+Shift+Z** to redo it.
4. To apply changes, choose **Upload to detector…** and review the destination
   and pixel counts before confirming. The upload targets the original detector
   and affects future collections. Pumpkin backs up the prior mask and verifies
   the result by reading it back.

**Exit editor** locks the editor and restores the previous view. Unsaved
edits stay in memory until you discard them or quit Pumpkin. Exiting does
not upload them. The **Tools** menu shows a dot while edits are pending.

## 11. Saving a PNG

Press **Ctrl+S** (or **File → Save PNG**) to save the current image, with
the current contrast, colormap and overlays, as a PNG in your home directory.
The file name comes from the dataset name and frame number. Experiment
metadata (distance, wavelength, pixel size, and so on) is stored in the PNG
text chunks.

In **Tools → Preferences → Export**, set separate scales for **Save PNG**
and **Clipboard**. With an image open, the tab shows the resulting pixel
dimensions for each. **Only visible pixels** crops both outputs to the part
of the detector in view before scaling. Uncheck it to export the full frame.
At 100%, each detector pixel corresponds to one output pixel.

You can keep browsing while Pumpkin saves the frame and settings captured
when you pressed **Ctrl+S**. A message shows progress, the saved path or an
error. One more save can wait while a PNG is being written. If the queue is
full, wait for a save to finish and try again. Pumpkin finishes pending saves
before exiting.

## 12. Remote control

Other programs can make Pumpkin open a file and frame by sending one JSON
object per line to its TCP port (default 8100):

```bash
echo '{"file": "/data/run1_master.h5", "frame": 42}' | nc localhost 8100
```

The same JSON can be appended to a **commands file**. Enable it and set its
path and check interval in **Tools → Preferences → Remote → Commands file**, or in the config
(`commands_file`, `commands_file_enabled`, `commands_file_poll_interval_ms`).
Both mechanisms open the file if it isn't already open and jump to the frame.

While a remote frame is shown, live updates are held so the image doesn't
change; a new detector series ends the hold.

## 13. Files Pumpkin keeps

The following settings and history live in `~/.config/pumpkin/`.

| File | Content |
|---|---|
| `config.toml` | Your settings (you write this). |
| `monitored_files.json` | The **Recent scans** list. |
| `last_location.txt` | Folder of the last file you opened. |
| `proposals_cache.json` | Proposals found for the data browser (refreshed daily). |

You can delete any of these except `config.toml` to reset that item; Pumpkin
recreates them.

### Dataset catalogue

On Linux the working catalogue lives in `/var/tmp/pumpkin-<uid>/`. The
`PUMPKIN_CACHE_DIR` override must point to a private local directory (Unix
permissions 0700). Other platforms use a per-user temporary directory by default.
Instances on one console share a database and elect one background scanner.
The catalogue contains paths, names and metadata. It stores no image pixels.

Pumpkin saves changed catalogues as per-console snapshots under
`~/.local/share/pumpkin/catalogues/` after initial discovery, approximately
every 30 minutes and when the last instance exits normally. With a shared
home directory, a new console can start from the newest valid snapshot and
merge missing records from the others. The shared directory must be writable
for backups. An unavailable archive does not erase previously indexed data.

Notes, labels and saved searches have a separate local `annotations.sqlite3`.
Pumpkin publishes individual revisions under
`~/.local/share/pumpkin/annotations/<console>/` and checks for edits from
other consoles about every 15 seconds. If synchronization is pending, keep
the local database until the edits are published. Preserve the shared
revision files when clearing the catalogue. Earlier revisions remain there
even when notes or labels are cleared.

## 14. Keyboard and mouse reference

### Keyboard

| Key | Action |
|---|---|
| **Ctrl+O** | Open an HDF5 master, data file or CBF file |
| **/** or **Ctrl+Shift+F** | Search indexed datasets. **/** types normally in text fields. |
| **Ctrl+G** | Go to a frame number or angle |
| **Ctrl+S** | Save the current view as PNG |
| **Ctrl+C** | Copy the rendered image to the clipboard |
| **Ctrl+0** | Fit image to the viewport |
| **Ctrl+1** | Zoom to 1:1 |
| **Ctrl+I** | Toggle Integral Projection |
| **Ctrl+P** | Play / stop movie (HDF5 or CBF) |
| **Ctrl+R** | Show / hide resolution rings |
| **Ctrl+Q** | Quit |
| **← / →** | Previous / next frame (mouse over the image) |
| **Page Up / Page Down** | Jump backward / forward by frames or degrees |
| **Tab** | Hide / show controls outside the mask editor |
| **Ctrl+Z / Ctrl+Shift+Z** | Undo / redo a mask stroke |
| **F11** | Fullscreen |
| **?** or **F10** | Toggle Help |
| **Esc** | Dismiss a dialog or leave fullscreen |
| **Hold Z** | Loupe |
| **Hold F + left-drag** | Adjust contrast (Foreground) |

### Mouse (over the image)

| Action | Effect |
|---|---|
| Scroll or two-finger vertical swipe | Zoom around the pointer |
| Pinch | Zoom on supported systems |
| Left-drag or double-tap and hold, then drag | Pan |
| Right-drag | Adjust Foreground by default, or choose Ruler, Line Profile or Off in Tools → Right-drag |
| Hold F + left-drag | Change contrast |
| Hold R + left-drag | Measure a distance or adjust a ruler endpoint |
| Hold L + left-drag | Draw a line profile |
| Hover | Inspect counts and available resolution in the status bar or optional tooltip |

## 15. Troubleshooting

**The image is black or flat.**
Auto contrast may be off. Tick **Auto on each new frame** and press **Full image**, or lower
**Foreground**. If "Force saturation" is set very low, everything counts as
saturated and is drawn black.

**No resolution rings, or no resolution in the hover balloon.**
The beam geometry is missing from the file or the detector. Check the
*Metadata* list in the *Inspector*.

**HDF5 file fails to open, or frames don't load.**
EIGER files use bitshuffle compression, which needs the HDF5 bitshuffle
plugin. Set `hdf5_plugin_path` in the config (or the `HDF5_PLUGIN_PATH`
environment variable) to the folder containing it. Errors are printed on the
terminal Pumpkin was started from.

**Nothing updates in live mode.**
Zooming or panning pauses updates for a moment. After 10 minutes with no input
monitoring pauses; move the mouse or press a key. Check the **DCU URL** in
*Detector → Connection…*.

**Movie mode / Ctrl+P does nothing.**
It needs a multi-frame HDF5 or CBF series and does not work while connected to the live
monitor. Disconnect first.

**A recent scan is missing.**
Pumpkin hides scans whose files are unavailable. Check that the storage is
mounted and the file is at its original path. File checks are cached for
30 seconds. If no files are available, the whole section is hidden.

**The Browser sidebar is missing.**
The Browser toggle requires a `[browser]` or legacy `[data_browser]` section.
