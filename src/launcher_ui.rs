// Adapted from CraftLauncher / ArtCraft Launcher (Eric Vogt and contributors), Apache-2.0.
// Source: https://github.com/EricVogt93/artcraft-launcher
// This small Nexora-specific port keeps the sidebar control and dark palette only;
// the launcher workflow and application cards are implemented by Nexora.
use eframe::egui::{self, Color32, Context, FontId, Response, Stroke, Ui, Vec2, Visuals};

#[derive(Clone, Copy)]
pub struct Palette {
    pub background: Color32,
    pub raised: Color32,
    pub sunken: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub line: Color32,
    pub accent: Color32,
    pub selected: Color32,
    pub action: Color32,
    pub action_hover: Color32,
    pub danger: Color32,
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            background: Color32::from_rgb(24, 24, 27),
            raised: Color32::from_rgb(32, 32, 36),
            sunken: Color32::from_rgb(20, 20, 23),
            ink: Color32::from_rgb(242, 241, 238),
            muted: Color32::from_rgb(173, 172, 170),
            faint: Color32::from_rgb(135, 135, 137),
            line: Color32::from_rgb(57, 57, 62),
            accent: Color32::from_rgb(86, 151, 255),
            selected: Color32::from_rgb(34, 46, 65),
            action: Color32::from_rgb(38, 111, 224),
            action_hover: Color32::from_rgb(49, 127, 245),
            danger: Color32::from_rgb(245, 128, 118),
        }
    }
}

pub fn apply(ctx: &Context) -> Palette {
    let palette = Palette::dark();
    let mut visuals = Visuals::dark();
    visuals.override_text_color = Some(palette.ink);
    visuals.panel_fill = palette.background;
    visuals.window_fill = palette.raised;
    visuals.extreme_bg_color = palette.sunken;
    visuals.faint_bg_color = palette.raised;
    visuals.selection.bg_fill = palette.action;
    visuals.selection.stroke = Stroke::new(1.0, Color32::WHITE);
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0, palette.line);
    visuals.widgets.inactive.weak_bg_fill = palette.raised;
    visuals.widgets.inactive.bg_fill = palette.sunken;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0, palette.line);
    visuals.widgets.hovered.weak_bg_fill = palette.selected;
    visuals.widgets.hovered.bg_fill = palette.selected;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0, palette.accent);
    visuals.widgets.active.bg_fill = palette.selected;
    visuals.widgets.active.weak_bg_fill = palette.selected;
    visuals.widgets.active.bg_stroke = Stroke::new(1.5, palette.accent);
    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
    ] {
        widget.corner_radius = egui::CornerRadius::same(6);
        widget.expansion = 0.0;
    }
    ctx.set_visuals(visuals);
    palette
}

/// Port of CraftLauncher's full-row sidebar item, tailored to Nexora navigation.
pub fn nav_button(
    ui: &mut Ui,
    palette: Palette,
    icon: &str,
    label: &str,
    selected: bool,
) -> Response {
    let (rect, response) = ui.allocate_exact_size(
        Vec2::new(ui.available_width(), 42.0),
        egui::Sense::click(),
    );
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, 6.0, palette.selected);
        painter.rect_filled(
            egui::Rect::from_min_size(rect.min, Vec2::new(3.0, rect.height())),
            2.0,
            palette.accent,
        );
    } else if response.hovered() {
        painter.rect_filled(rect, 6.0, palette.raised);
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            6.0,
            Stroke::new(1.5, palette.accent),
            egui::StrokeKind::Inside,
        );
    }
    let color = if selected { palette.ink } else { palette.muted };
    painter.text(
        egui::pos2(rect.left() + 14.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        icon,
        FontId::proportional(18.0),
        if selected { palette.accent } else { color },
    );
    painter.text(
        egui::pos2(rect.left() + 46.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        color,
    );
    response
}
