//! Общая тема, размеры и примитивы интерфейса Nexora.
//! Все цвета приходят из `Palette` (определена в `launcher_ui.rs`); здесь нет `Color32::from_rgb`.
#![allow(dead_code)]

pub(crate) use crate::launcher_ui::Palette;

use eframe::egui::{
    self, Align, Align2, Color32, FontId, Layout, Response, RichText, Stroke, TextWrapMode, Ui,
    UiBuilder,
};

/// Модульная сетка отступов (кратна 8).
pub(crate) const SPACE_XS: f32 = 8.0;
pub(crate) const SPACE_SM: f32 = 16.0;
pub(crate) const SPACE_MD: f32 = 24.0;
pub(crate) const SPACE_LG: f32 = 32.0;
/// Скругление в диапазоне 4–6 px.
pub(crate) const RADIUS: u8 = 4;
/// Стандартная высота кнопок (36–40 px).
pub(crate) const BUTTON_HEIGHT: f32 = 36.0;
/// Размер значка программы на карточке.
pub(crate) const CARD_ICON_SIZE: f32 = 72.0;
/// Целевая высота карточки программы (около 170 px).
pub(crate) const CARD_HEIGHT: f32 = 168.0;

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum ButtonStyle {
    Primary,
    Outline,
    Danger,
    Subtle,
}

pub(crate) fn apply(ctx: &egui::Context) -> Palette {
    let palette = crate::launcher_ui::apply(ctx);
    ctx.style_mut(|style| {
        style.spacing.item_spacing = egui::vec2(SPACE_XS, SPACE_XS);
        style.spacing.interact_size.y = BUTTON_HEIGHT;
        style.spacing.button_padding = egui::vec2(12.0, 6.0);
    });
    palette
}

/// Количество колонок сетки 1–4 по доступной ширине (без `ui.columns` и `set_max_width`).
pub(crate) fn grid_columns(available_width: f32) -> usize {
    if available_width >= 1240.0 {
        4
    } else if available_width >= 880.0 {
        3
    } else if available_width >= 560.0 {
        2
    } else {
        1
    }
}

/// Раскладывает `items` по сетке из `columns` колонок с явным `Layout::top_down(Align::LEFT)` в ячейках.
/// Никогда не использует `top_down_justified`, поэтому текст не растягивается по ширине.
pub(crate) fn left_grid<T>(
    ui: &mut Ui,
    items: &[T],
    columns: usize,
    col_gap: f32,
    row_gap: f32,
    mut add_cell: impl FnMut(&mut Ui, &T),
) {
    if items.is_empty() {
        return;
    }
    ui.scope(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(col_gap, row_gap);
        let cols = columns.max(1);
        let avail = ui.available_width();
        let cell_width =
            ((avail - col_gap * (cols.saturating_sub(1)) as f32) / cols as f32).max(1.0);
        for row in items.chunks(cols) {
            ui.horizontal(|ui| {
                for item in row {
                    ui.allocate_ui_with_layout(
                        egui::vec2(cell_width, 0.0),
                        Layout::top_down(Align::LEFT),
                        |cell_ui| {
                            cell_ui.set_width(cell_width);
                            cell_ui.spacing_mut().item_spacing.y = SPACE_XS;
                            add_cell(cell_ui, item);
                        },
                    );
                }
            });
        }
    });
}

/// Внутренний контейнер с `Layout::top_down(Align::LEFT)` внутри выделенного прямоугольника.
#[allow(dead_code)]
pub(crate) fn top_down_left_in_rect(
    ui: &mut Ui,
    rect: egui::Rect,
    add_contents: impl FnOnce(&mut Ui),
) {
    ui.allocate_new_ui(
        UiBuilder::new()
            .max_rect(rect)
            .layout(Layout::top_down(Align::LEFT)),
        |child| add_contents(child),
    );
}

/// Стилизованная кнопка с видимыми состояниями hover, pressed, keyboard focus и disabled.
/// Текст всегда выровнен по центру. Если `min_width == 0.0`, ширина подбирается по тексту.
pub(crate) fn button(
    ui: &mut Ui,
    label: &str,
    kind: ButtonStyle,
    enabled: bool,
    min_width: f32,
) -> Response {
    button_with_tooltip(ui, label, kind, enabled, min_width, None::<String>)
}

pub(crate) fn button_with_tooltip(
    ui: &mut Ui,
    label: &str,
    kind: ButtonStyle,
    enabled: bool,
    min_width: f32,
    tooltip: Option<String>,
) -> Response {
    button_styled(ui, label, kind, enabled, min_width, BUTTON_HEIGHT, tooltip)
}

pub(crate) fn button_styled(
    ui: &mut Ui,
    label: &str,
    kind: ButtonStyle,
    enabled: bool,
    min_width: f32,
    height: f32,
    tooltip: Option<String>,
) -> Response {
    let palette = Palette::dark();
    let font = FontId::proportional(13.0);
    let text_width = ui
        .painter()
        .layout_no_wrap(label.to_string(), font.clone(), palette.ink)
        .size()
        .x;
    let width = if min_width > 0.0 {
        min_width.max(text_width + 24.0)
    } else {
        text_width + 24.0
    };
    let sense = if enabled {
        egui::Sense::click()
    } else {
        egui::Sense::hover()
    };
    let (rect, mut response) = ui.allocate_exact_size(egui::vec2(width, height), sense);

    if ui.is_rect_visible(rect) {
        let (fill, stroke_color, text_color) = if !enabled {
            (palette.sunken, palette.line, palette.disabled_text)
        } else if response.is_pointer_button_down_on() {
            match kind {
                ButtonStyle::Primary => (
                    palette.action_pressed,
                    palette.action_pressed,
                    palette.accent_text,
                ),
                ButtonStyle::Danger => (
                    palette.danger_pressed,
                    palette.danger_pressed,
                    palette.accent_text,
                ),
                ButtonStyle::Outline => (palette.outline_pressed, palette.accent, palette.ink),
                ButtonStyle::Subtle => (palette.selected, palette.accent, palette.ink),
            }
        } else if response.hovered() || response.has_focus() {
            match kind {
                ButtonStyle::Primary => (palette.action_hover, palette.accent, palette.accent_text),
                ButtonStyle::Danger => (palette.danger_hover, palette.danger, palette.accent_text),
                ButtonStyle::Outline => (palette.outline_hover, palette.line_strong, palette.ink),
                ButtonStyle::Subtle => (palette.card_hover, palette.line_strong, palette.ink),
            }
        } else {
            match kind {
                ButtonStyle::Primary => (palette.action, palette.action, palette.accent_text),
                ButtonStyle::Danger => (palette.danger_bg, palette.danger_bg, palette.accent_text),
                ButtonStyle::Outline => (palette.outline_bg, palette.line, palette.ink),
                ButtonStyle::Subtle => (palette.raised, palette.line, palette.muted),
            }
        };

        ui.painter().rect(
            rect,
            f32::from(RADIUS),
            fill,
            Stroke::new(1.0_f32, stroke_color),
            egui::StrokeKind::Inside,
        );
        if response.has_focus() && enabled {
            ui.painter().rect_stroke(
                rect.shrink(1.0),
                f32::from(RADIUS),
                Stroke::new(1.5_f32, palette.accent),
                egui::StrokeKind::Inside,
            );
        }
        ui.painter().text(
            rect.center(),
            Align2::CENTER_CENTER,
            label,
            font,
            text_color,
        );
    }

    if let Some(tip) = tooltip {
        if !tip.is_empty() {
            response = response.on_hover_text(tip);
        }
    }
    response
}

/// Однострочный текст с «…» на конце, строго с левым выравниванием (без justified).
#[allow(dead_code)]
pub(crate) fn trunc_label(ui: &mut Ui, text: impl Into<String>, color: Color32, size: f32) {
    ui.add(
        egui::Label::new(RichText::new(text.into()).size(size).color(color))
            .wrap_mode(TextWrapMode::Truncate)
            .halign(Align::LEFT),
    );
}

/// Единая рамка карточек и панелей содержимого (скругление 5 px, поля 16 px).
pub(crate) fn card_frame(palette: Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(palette.raised)
        .stroke(Stroke::new(1.0_f32, palette.line))
        .corner_radius(5.0)
        .inner_margin(egui::Margin::same(16))
}

pub(crate) fn panel_frame(palette: Palette) -> egui::Frame {
    egui::Frame::new()
        .fill(palette.panel)
        .stroke(Stroke::new(1.0_f32, palette.line))
        .corner_radius(5.0)
        .inner_margin(egui::Margin::same(16))
}

/// Обёртка с `Layout::top_down(Align::LEFT)` (не justified) для содержимого секций и блоков.
pub(crate) fn top_down_left(ui: &mut Ui, add_contents: impl FnOnce(&mut Ui)) {
    ui.scope_builder(
        UiBuilder::new().layout(Layout::top_down(Align::LEFT)),
        add_contents,
    );
}

/// Стандартный сворачиваемый блок в стиле темы; содержимое всегда внутри `top_down(Align::LEFT)`.
pub(crate) fn collapsible(
    ui: &mut Ui,
    palette: Palette,
    id_salt: &str,
    title: &str,
    default_open: bool,
    add_contents: impl FnOnce(&mut Ui),
) {
    ui.push_id(id_salt, |ui| {
        egui::CollapsingHeader::new(RichText::new(title).size(13.5).color(palette.ink))
            .id_salt(id_salt)
            .default_open(default_open)
            .show(ui, |ui| {
                top_down_left(ui, add_contents);
            });
    });
}

fn tab_paint(ui: &mut Ui, rect: egui::Rect, response: &Response, selected: bool) -> Palette {
    let palette = Palette::dark();
    let painter = ui.painter();
    if selected {
        painter.rect(
            rect,
            f32::from(RADIUS),
            palette.selected,
            Stroke::new(1.0_f32, palette.accent),
            egui::StrokeKind::Inside,
        );
    } else if response.is_pointer_button_down_on() {
        painter.rect_filled(rect, f32::from(RADIUS), palette.outline_pressed);
    } else if response.hovered() {
        painter.rect_filled(rect, f32::from(RADIUS), palette.card_hover);
    }
    if response.has_focus() {
        painter.rect_stroke(
            rect.shrink(1.0),
            f32::from(RADIUS),
            Stroke::new(1.5_f32, palette.accent),
            egui::StrokeKind::Inside,
        );
    }
    palette
}

/// Вкладка фиксированной ширины (36 px высотой), текст строго по центру.
pub(crate) fn tab_button(ui: &mut Ui, label: &str, selected: bool, width: f32) -> Response {
    tab_button_with_tip(ui, label, selected, width, None)
}

pub(crate) fn tab_button_with_tip(
    ui: &mut Ui,
    label: &str,
    selected: bool,
    width: f32,
    tooltip: Option<String>,
) -> Response {
    let (rect, mut response) =
        ui.allocate_exact_size(egui::vec2(width, BUTTON_HEIGHT), egui::Sense::click());
    let palette = tab_paint(ui, rect, &response, selected);
    let color = if selected { palette.ink } else { palette.muted };
    ui.painter().text(
        rect.center(),
        Align2::CENTER_CENTER,
        label,
        FontId::proportional(13.5),
        color,
    );
    if let Some(tip) = tooltip {
        if !tip.is_empty() {
            response = response.on_hover_text(tip);
        }
    }
    response
}

/// Кнопка с иконкой и подписью в одну строку (иконка + текст центрируются вместе), ширина фиксирована.
pub(crate) fn icon_button_fixed(
    ui: &mut Ui,
    icon: &str,
    label: &str,
    selected: bool,
    width: f32,
    tooltip: Option<String>,
) -> Response {
    let (rect, mut response) =
        ui.allocate_exact_size(egui::vec2(width, BUTTON_HEIGHT), egui::Sense::click());
    let palette = tab_paint(ui, rect, &response, selected);
    let icon_font = FontId::proportional(15.0);
    let text_font = FontId::proportional(13.0);
    let color = if selected { palette.ink } else { palette.muted };
    let icon_w = if icon.is_empty() {
        0.0
    } else {
        ui.painter()
            .layout_no_wrap(icon.to_string(), icon_font.clone(), color)
            .size()
            .x
    };
    let text_w = if label.is_empty() {
        0.0
    } else {
        ui.painter()
            .layout_no_wrap(label.to_string(), text_font.clone(), color)
            .size()
            .x
    };
    let gap = if !icon.is_empty() && !label.is_empty() {
        6.0
    } else {
        0.0
    };
    let total = icon_w + gap + text_w;
    let mut x = rect.center().x - total / 2.0;
    if !icon.is_empty() {
        ui.painter().text(
            egui::pos2(x, rect.center().y),
            Align2::LEFT_CENTER,
            icon,
            icon_font,
            if selected { palette.accent } else { color },
        );
        x += icon_w + gap;
    }
    if !label.is_empty() {
        ui.painter().text(
            egui::pos2(x, rect.center().y),
            Align2::LEFT_CENTER,
            label,
            text_font,
            color,
        );
    }
    if let Some(tip) = tooltip {
        if !tip.is_empty() {
            response = response.on_hover_text(tip);
        }
    }
    response
}

/// Чип фильтра: выбранный отмечен цветом `selected` и акцентом, невыбранный нейтральный.
pub(crate) fn filter_chip(ui: &mut Ui, label: &str, selected: bool, width: f32) -> Response {
    tab_button(ui, label, selected, width)
}

/// Заголовок секции в одну строку с необязательным счётчиком.
pub(crate) fn section_title(ui: &mut Ui, palette: Palette, title: &str, count: Option<usize>) {
    ui.horizontal(|ui| {
        ui.add(
            egui::Label::new(RichText::new(title).size(14.0).strong().color(palette.ink))
                .truncate(),
        );
        if let Some(count) = count {
            ui.add(
                egui::Label::new(
                    RichText::new(count.to_string())
                        .size(12.5)
                        .color(palette.faint),
                )
                .truncate(),
            );
        }
    });
}
