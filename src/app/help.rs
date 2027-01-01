use super::PumpkinApp;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Tab {
    General,
    Keys,
    Mouse,
}

impl PumpkinApp {
    pub(super) fn show_help_window(&mut self, ctx: &egui::Context) {
        let Some(tab) = &mut self.help_tab else { return };
        let mut open = true;
        egui::Window::new("Help").collapsible(false).default_size([460.0, 420.0]).open(&mut open).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.selectable_value(tab, Tab::General, "General usage");
                ui.selectable_value(tab, Tab::Keys, "Keybindings");
                ui.selectable_value(tab, Tab::Mouse, "Mouse bindings");
            });
            ui.separator();
            egui::ScrollArea::vertical()
                .id_salt(*tab as u8)
                .auto_shrink([false, false])
                .max_height((ui.available_height() - 32.0).max(60.0))
                .show(ui, |ui| match tab {
                    Tab::General => general(ui),
                    Tab::Keys => bindings(ui, KEYS, self.eiger_tools_enabled),
                    Tab::Mouse => bindings(ui, MOUSE, false),
                });
            ui.separator();
            ui.label(format!(
                "Pumpkin v{}   •   Uptime {}",
                env!("APP_VERSION"),
                Self::format_uptime(self.start_time.elapsed())
            ));
        });
        if !open || ctx.input(|i| i.key_pressed(egui::Key::Escape)) {
            self.help_tab = None;
        }
    }
}

fn general(ui: &mut egui::Ui) {
    for (heading, body) in [
        (
            "Open a dataset",
            "Use Open in the File menu or the Browser to choose an HDF5 master, a linked data file or a numbered CBF image. File > Search datasets finds indexed files. Try lysozyme since 10 weeks. Use Filters for the calendar, Saved to reuse a query, or right-click a result to add notes and labels.",
        ),
        (
            "App tour",
            "Choose App tour in Help. Use the arrow keys to move, Space for automatic steps and Esc to exit. Load an image first for zoom, pan and loupe demonstrations.",
        ),
        (
            "Arrange the view",
            "Toggle the Browser on the left and Inspector on the right of the menu bar. Click the zoom percentage at bottom right to fit the image or view it at 1:1.",
        ),
        (
            "Browse a series",
            "Drag the timeline to scrub through frames. Use Go to for a frame number or, when rotation data is available, an angle.",
        ),
        (
            "Adjust contrast",
            "Choose Full image to set contrast automatically. Lower Foreground to bring out weak spots. Contrast changes leave detector counts unchanged.",
        ),
        (
            "Inspect a spot",
            "Point at the image to read coordinates, counts and available resolution in the status bar. Hold Z for a magnified view.",
        ),
        (
            "Measure",
            "Right-drag with Ruler or Line Profile selected, or hold R or L and left-drag. On a touchpad, double-tap and drag without lifting after the second tap. Adjust sampling in Tools > Preferences > Analysis.",
        ),
        (
            "Overlays",
            "Use View to toggle Beam center and Resolution rings. Adjust their appearance and the ruler style under Tools > Preferences > Overlays.",
        ),
        (
            "Statistics and Tools",
            "Open this section in the Inspector or Image menu for the ruler and intensity profiles. Distances appear below Ruler. Use × to remove one or Clear to remove all. Adjust plot settings in Tools > Preferences > Analysis.",
        ),
        (
            "Peak Finder",
            "Under Statistics and Tools, enable Peak Finder to list the strongest pixels at local maxima. Set the limit with Peaks (default 200). Click a row to highlight it or double-click to center it at 200% zoom.",
        ),
        (
            "Save or copy an image",
            "Use File to save a PNG or copy an image. In Tools > Preferences > Export, choose the image area and set separate PNG and clipboard scales. The dimensions update as you adjust them.",
        ),
        (
            "Watch a live detector",
            "Use Detector > Connection to monitor incoming frames. Pause holds a frame. Go live returns to the latest image.",
        ),
    ] {
        ui.strong(heading);
        ui.label(body);
        ui.add_space(8.0);
    }
}

type Binding = (&'static str, &'static str);

const KEYS: &[Binding] = &[
    ("/ or Ctrl+Shift+F", "Search datasets. / types normally in text fields."),
    ("Ctrl+O", "Open an HDF5 or CBF image"),
    ("Ctrl+G", "Go to a frame or angle"),
    ("Left / Right", "Step back / forward one frame or group with the pointer over the image"),
    ("Page Up / Down", "Jump back / forward by the timeline Jump value"),
    ("Ctrl+P", "Play / stop a file series"),
    ("Ctrl+0", "Fit image to view"),
    ("Ctrl+1", "Zoom to 1:1"),
    ("Hold Z", "Show the loupe over the image"),
    ("F / R / L + drag", "Adjust Foreground, use the Ruler or draw a Line Profile with a left-button or touchpad drag"),
    ("Ctrl+R", "Toggle resolution rings"),
    ("Ctrl+I", "Toggle Integral Projection"),
    ("Ctrl+S", "Save the current frame as a PNG in the background"),
    ("Ctrl+C", "Copy image to the clipboard"),
    ("Tab", "Hide / show controls outside the mask editor"),
    ("F11", "Toggle fullscreen"),
    ("? / F10", "Toggle Help"),
    ("Esc", "Dismiss a dialog or leave fullscreen"),
    ("Ctrl+Q", "Quit"),
];

const MOUSE: &[Binding] = &[
    ("Hover over image", "Read pixel coordinates, counts and available resolution"),
    ("Scroll wheel", "Zoom around the pointer"),
    (
        "Two-finger swipe",
        "Swipe vertically to zoom. Adjust sensitivity and direction under Preferences > General > Touchpad.",
    ),
    ("Pinch", "Zoom around the pointer if supported by the system"),
    ("Left-drag", "Pan the image. On a touchpad, double-tap and hold the second tap while dragging."),
    (
        "Right-drag",
        "Adjust Foreground by default. Choose Ruler, Line Profile or Off under Tools > Right-drag to change this action.",
    ),
    ("F + left-drag", "Adjust Foreground in any right-drag mode"),
    ("R + left-drag", "Measure a distance or move a ruler endpoint"),
    ("L + left-drag", "Draw a Line Profile"),
    ("Hover over timeline", "Preview a position without loading a frame"),
    ("Drag timeline", "Scrub through the file series"),
];

fn bindings(ui: &mut egui::Ui, rows: &[Binding], mask_keys: bool) {
    let width = (ui.available_width() - 145.0).max(100.0);
    egui::Grid::new("bindings").spacing([12.0, 6.0]).max_col_width(width).show(ui, |ui| {
        let mut row = |key: &str, action: &str| {
            ui.strong(key);
            ui.label(action);
            ui.end_row();
        };
        for &(key, action) in rows {
            row(key, action);
        }
        if mask_keys {
            row("Ctrl+Z", "Undo a mask stroke");
            row("Ctrl+Shift+Z", "Redo a mask stroke");
        }
    });
}
