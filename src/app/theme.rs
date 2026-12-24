use egui::{Color32, Context, FontId, Stroke, TextStyle};

pub(super) const CANVAS: Color32 = Color32::from_rgb(8, 10, 13);
pub(super) const ACCENT: Color32 = Color32::from_rgb(233, 144, 66);
const PANEL: Color32 = Color32::from_rgb(29, 32, 37);
const BORDER: Color32 = Color32::from_rgb(53, 58, 66);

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
