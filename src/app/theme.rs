use egui::{Color32, Context, FontId, Stroke, TextStyle};

pub(super) const CANVAS: Color32 = Color32::from_rgb(8, 10, 13);
pub(super) const ACCENT: Color32 = Color32::from_rgb(233, 144, 66);
const PANEL: Color32 = Color32::from_rgb(29, 32, 37);
const BORDER: Color32 = Color32::from_rgb(53, 58, 66);

pub(super) const NOTICE_INK: Color32 = Color32::from_rgb(145, 58, 9);

pub(super) fn notification(ui: &mut egui::Ui, contents: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::popup(ui.style())
        .fill(Color32::from_gray(226))
        .stroke(Stroke::new(1., ACCENT))
        .corner_radius(6)
        .inner_margin(egui::Margin::symmetric(12, 8))
        .show(ui, |ui| {
            ui.visuals_mut().override_text_color = Some(NOTICE_INK);
            contents(ui);
        });
}

pub(super) fn apply(ctx: &Context) {
    ctx.set_theme(egui::Theme::Dark);
    ctx.style_mut_of(egui::Theme::Dark, |style| {
        style.text_styles.insert(TextStyle::Heading, FontId::proportional(15.0));
        style.text_styles.insert(TextStyle::Body, FontId::proportional(13.5));
        style.text_styles.insert(TextStyle::Small, FontId::proportional(12.0));
        style.text_styles.insert(TextStyle::Button, FontId::proportional(13.5));
        style.text_styles.insert(TextStyle::Monospace, FontId::monospace(13.0));
        style.spacing.item_spacing = egui::vec2(7.0, 5.0);
        style.spacing.button_padding = egui::vec2(7.0, 3.0);
        style.spacing.interact_size.y = 23.0;
        style.interaction.resize_grab_radius_side = 6.0;
        let v = &mut style.visuals;
        v.panel_fill = PANEL;
        v.window_fill = PANEL;
        v.extreme_bg_color = CANVAS;
        v.faint_bg_color = Color32::from_rgb(23, 25, 29);
        v.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, BORDER);
        v.widgets.noninteractive.fg_stroke.color = Color32::from_rgb(200, 206, 215);
        v.widgets.inactive.weak_bg_fill = Color32::from_rgb(41, 45, 52);
        v.widgets.inactive.fg_stroke.color = Color32::from_rgb(229, 231, 235);
        v.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, ACCENT);
        v.widgets.active.bg_stroke = Stroke::new(1.0_f32, ACCENT);
        v.selection.bg_fill = Color32::from_rgb(101, 59, 29);
        v.selection.stroke = Stroke::new(1.0_f32, ACCENT);
        v.hyperlink_color = ACCENT;
    });
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(super) enum Sidebar {
    Browser,
    Inspector,
}

impl Sidebar {
    pub(super) fn name(self) -> &'static str {
        match self {
            Self::Browser => "Browser",
            Self::Inspector => "Inspector",
        }
    }

    pub(super) fn paint_icon(self, ui: &egui::Ui, rect: egui::Rect, color: Color32) {
        let x = if self == Self::Browser { rect.left() + 13.0 } else { rect.right() - 13.0 };
        let icon = egui::Rect::from_center_size(egui::pos2(x, rect.center().y), egui::vec2(16.0, 12.0));
        ui.painter().rect_stroke(icon, 2.0, (1.0, color), egui::StrokeKind::Inside);
        let pane = icon.shrink(2.0);
        let strip = if self == Self::Browser { pane.with_max_x(x - 2.0) } else { pane.with_min_x(x + 2.0) };
        ui.painter().rect_filled(strip, 0.0, color);
    }

    pub(super) fn heading(self, ui: &mut egui::Ui) {
        let color = ui.visuals().selection.stroke.color;
        let fill = ui.visuals().selection.bg_fill.gamma_multiply(0.45);
        egui::Frame::new().fill(fill).corner_radius(4).show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.set_height(26.0);
            let layout = match self {
                Self::Browser => egui::Layout::left_to_right(egui::Align::Center),
                Self::Inspector => egui::Layout::right_to_left(egui::Align::Center),
            };
            ui.with_layout(layout, |ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let (_, rect) = ui.allocate_space(egui::vec2(26.0, 26.0));
                self.paint_icon(ui, rect, color);
                ui.heading(egui::RichText::new(self.name()).strong().color(color));
            });
        });
    }
}
