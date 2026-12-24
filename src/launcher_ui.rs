// Adapted from CraftLauncher / ArtCraft Launcher (Eric Vogt and contributors), Apache-2.0.
// Source: https://github.com/EricVogt93/artcraft-launcher
// Nexora-specific dark theme palette and button styling; application cards,
// navigation and workflows are implemented by Nexora in src/ui/.
use eframe::egui::{self, Color32, Context, FontId, Response, Stroke, Ui, Vec2, Visuals};

#[derive(Clone, Copy)]
pub struct Palette {
    pub background: Color32,
    pub panel: Color32,
    pub raised: Color32,
    pub card_hover: Color32,
    pub sunken: Color32,
    pub ink: Color32,
    pub muted: Color32,
    pub faint: Color32,
    pub disabled_text: Color32,
    pub line: Color32,
    pub line_strong: Color32,
    pub accent: Color32,
    pub accent_text: Color32,
    pub selected: Color32,
    pub action: Color32,
    pub action_hover: Color32,
    pub action_pressed: Color32,
    pub outline_bg: Color32,
    pub outline_hover: Color32,
    pub outline_pressed: Color32,
    pub danger: Color32,
    pub danger_bg: Color32,
    pub danger_hover: Color32,
    pub danger_pressed: Color32,
    pub success: Color32,
    pub warning: Color32,
    pub progress_track: Color32,
    pub progress_fill: Color32,
    pub brand_tile_bg: Color32,
    pub brand_cyan: Color32,
    pub brand_green: Color32,
    pub brand_violet: Color32,
    pub brand_amber: Color32,
    title_colors: [Color32; 8],
}

impl Palette {
    pub fn dark() -> Self {
        Self {
            background: Color32::from_rgb(13, 14, 17),
            panel: Color32::from_rgb(18, 19, 23),
            raised: Color32::from_rgb(24, 26, 31),
            card_hover: Color32::from_rgb(32, 35, 42),
            sunken: Color32::from_rgb(10, 11, 14),
            ink: Color32::from_rgb(236, 238, 242),
            muted: Color32::from_rgb(160, 165, 175),
            faint: Color32::from_rgb(112, 118, 128),
            disabled_text: Color32::from_rgb(98, 103, 114),
            line: Color32::from_rgb(44, 47, 55),
            line_strong: Color32::from_rgb(76, 83, 96),
            accent: Color32::from_rgb(86, 151, 255),
            accent_text: Color32::from_rgb(255, 255, 255),
            selected: Color32::from_rgb(31, 48, 79),
            action: Color32::from_rgb(36, 104, 224),
            action_hover: Color32::from_rgb(58, 128, 245),
            action_pressed: Color32::from_rgb(26, 82, 188),
            outline_bg: Color32::from_rgb(25, 28, 34),
            outline_hover: Color32::from_rgb(35, 39, 48),
            outline_pressed: Color32::from_rgb(43, 49, 60),
            danger: Color32::from_rgb(244, 112, 108),
            danger_bg: Color32::from_rgb(178, 48, 48),
            danger_hover: Color32::from_rgb(210, 62, 62),
            danger_pressed: Color32::from_rgb(142, 36, 36),
            success: Color32::from_rgb(86, 200, 132),
            warning: Color32::from_rgb(228, 178, 86),
            progress_track: Color32::from_rgb(22, 25, 31),
            progress_fill: Color32::from_rgb(36, 104, 224),
            brand_tile_bg: Color32::from_rgb(25, 36, 62),
            brand_cyan: Color32::from_rgb(56, 189, 248),
            brand_green: Color32::from_rgb(52, 211, 153),
            brand_violet: Color32::from_rgb(167, 139, 250),
            brand_amber: Color32::from_rgb(251, 191, 36),
            title_colors: [
                Color32::from_rgb(122, 182, 255),
                Color32::from_rgb(126, 216, 172),
                Color32::from_rgb(188, 164, 248),
                Color32::from_rgb(240, 188, 112),
                Color32::from_rgb(236, 152, 184),
                Color32::from_rgb(106, 212, 216),
                Color32::from_rgb(236, 166, 130),
                Color32::from_rgb(156, 176, 255),
            ],
        }
    }

    /// Стабильный цвет названия конкретной программы из палитры.
    pub fn title_color(&self, name: &str) -> Color32 {
        let hash = name.bytes().fold(0usize, |acc, byte| {
            acc.wrapping_mul(31).wrapping_add(usize::from(byte))
        });
        self.title_colors[hash % self.title_colors.len()]
    }
}

pub fn apply(ctx: &Context) -> Palette {
    let palette = Palette::dark();
    let mut visuals = Visuals::dark();
    visuals.override_text_color = Some(palette.ink);
    visuals.panel_fill = palette.background;
    visuals.window_fill = palette.panel;
    visuals.extreme_bg_color = palette.sunken;
    visuals.faint_bg_color = palette.raised;
    visuals.code_bg_color = palette.sunken;
    visuals.selection.bg_fill = palette.selected;
    visuals.selection.stroke = Stroke::new(1.0_f32, palette.accent);
    visuals.widgets.noninteractive.bg_fill = palette.background;
    visuals.widgets.noninteractive.weak_bg_fill = palette.background;
    visuals.widgets.noninteractive.bg_stroke = Stroke::new(1.0_f32, palette.line);
    visuals.widgets.noninteractive.fg_stroke = Stroke::new(1.0_f32, palette.muted);
    visuals.widgets.noninteractive.corner_radius = egui::CornerRadius::same(4);

    visuals.widgets.inactive.bg_fill = palette.outline_bg;
    visuals.widgets.inactive.weak_bg_fill = palette.outline_bg;
    visuals.widgets.inactive.bg_stroke = Stroke::new(1.0_f32, palette.line);
    visuals.widgets.inactive.fg_stroke = Stroke::new(1.0_f32, palette.ink);

    visuals.widgets.hovered.bg_fill = palette.outline_hover;
    visuals.widgets.hovered.weak_bg_fill = palette.outline_hover;
    visuals.widgets.hovered.bg_stroke = Stroke::new(1.0_f32, palette.line_strong);
    visuals.widgets.hovered.fg_stroke = Stroke::new(1.0_f32, palette.ink);

    visuals.widgets.active.bg_fill = palette.outline_pressed;
    visuals.widgets.active.weak_bg_fill = palette.outline_pressed;
    visuals.widgets.active.bg_stroke = Stroke::new(1.0_f32, palette.accent);
    visuals.widgets.active.fg_stroke = Stroke::new(1.0_f32, palette.ink);

    visuals.widgets.open.bg_fill = palette.selected;
    visuals.widgets.open.weak_bg_fill = palette.selected;
    visuals.widgets.open.bg_stroke = Stroke::new(1.0_f32, palette.accent);
    visuals.widgets.open.fg_stroke = Stroke::new(1.0_f32, palette.ink);

    for widget in [
        &mut visuals.widgets.inactive,
        &mut visuals.widgets.hovered,
        &mut visuals.widgets.active,
        &mut visuals.widgets.open,
    ] {
        widget.corner_radius = egui::CornerRadius::same(4);
        widget.expansion = 0.0;
    }
    ctx.set_visuals(visuals);
    palette
}

/// Старая кнопка бокового меню. Оставлена только как внутренний стиль; боковое меню убрано на этапе 2.
#[allow(dead_code)]
pub fn nav_button(
    ui: &mut Ui,
    palette: Palette,
    icon: &str,
    label: &str,
    selected: bool,
) -> Response {
    let (rect, response) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), 40.0), egui::Sense::click());
    let painter = ui.painter();
    if selected {
        painter.rect_filled(rect, 4.0, palette.selected);
    } else if response.hovered() {
        painter.rect_filled(rect, 4.0, palette.raised);
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect,
            4.0,
            Stroke::new(1.5_f32, palette.accent),
            egui::StrokeKind::Inside,
        );
    }
    let color = if selected { palette.ink } else { palette.muted };
    painter.text(
        egui::pos2(rect.left() + 12.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        icon,
        FontId::proportional(16.0),
        if selected { palette.accent } else { color },
    );
    painter.text(
        egui::pos2(rect.left() + 40.0, rect.center().y),
        egui::Align2::LEFT_CENTER,
        label,
        FontId::proportional(13.0),
        color,
    );
    response
}
