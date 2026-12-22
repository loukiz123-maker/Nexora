use super::{theme, AppsFilter, Tab};
use crate::Nexora;
use eframe::egui::{self, Align2, FontId, Stroke};

pub(crate) const TOPBAR_HEIGHT: f32 = 64.0;
const LEFT_GROUP_END: f32 = 552.0; // 108 (бренд) + 16 (зазор) + 120+8+92+8+100+8+92 (вкладки = 428)
const RIGHT_GROUP_WIDTH: f32 = 204.0; // 68 (колокольчик) + 12 (зазор) + 124 («Настройки»)

/// Точные непересекающиеся прямоугольники элементов верхней панели для заданной внутренней области панели.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TopbarZones {
    pub brand: egui::Rect,
    pub tabs: [egui::Rect; 4],
    pub search: egui::Rect,
    pub bell: egui::Rect,
    pub settings: egui::Rect,
}

impl TopbarZones {
    #[cfg(test)]
    pub(crate) fn all_rects(&self) -> [egui::Rect; 8] {
        [
            self.brand,
            self.tabs[0],
            self.tabs[1],
            self.tabs[2],
            self.tabs[3],
            self.search,
            self.bell,
            self.settings,
        ]
    }
}

pub(crate) fn topbar_layout(full: egui::Rect) -> TopbarZones {
    let cy = full.center().y;
    let slot = |left: f32, w: f32, h: f32| {
        egui::Rect::from_min_size(
            egui::pos2(full.left() + left, cy - h * 0.5),
            egui::vec2(w, h),
        )
    };

    let brand = slot(0.0, 108.0, 36.0);
    let tabs = [
        slot(124.0, 120.0, 36.0), // Приложения
        slot(252.0, 92.0, 36.0),  // Проекты
        slot(352.0, 100.0, 36.0), // Загрузки
        slot(460.0, 92.0, 36.0),  // Система
    ];

    let right_start = full.right() - RIGHT_GROUP_WIDTH;
    let left_end = full.left() + LEFT_GROUP_END;
    let mid_w = (right_start - left_end).max(0.0);
    let gap = 10.0_f32.min(mid_w * 0.25);
    let search_w = (mid_w - 2.0 * gap).clamp(0.0, 440.0).min(mid_w);
    let search_x = left_end + (mid_w - search_w).max(0.0) * 0.5;
    let search =
        egui::Rect::from_min_size(egui::pos2(search_x, cy - 17.0), egui::vec2(search_w, 34.0));

    let settings_w = 124.0;
    let bell_w = 68.0;
    let settings = egui::Rect::from_min_size(
        egui::pos2(full.right() - settings_w, cy - 18.0),
        egui::vec2(settings_w, 36.0),
    );
    let bell = egui::Rect::from_min_size(
        egui::pos2(full.right() - settings_w - 12.0 - bell_w, cy - 18.0),
        egui::vec2(bell_w, 36.0),
    );

    TopbarZones {
        brand,
        tabs,
        search,
        bell,
        settings,
    }
}

/// Фирменный знак Nexora: четыре цветных квадратика в палитре Nexora (своя иконка, не ArtCraft).
pub(crate) fn paint_brand_mark(painter: &egui::Painter, rect: egui::Rect, palette: theme::Palette) {
    painter.rect_filled(rect, 6.0, palette.brand_tile_bg);
    let scale = rect.width() / 32.0;
    let cell = 11.0 * scale;
    let gap = 3.0 * scale;
    let x0 = rect.left() + (rect.width() - (2.0 * cell + gap)) / 2.0;
    let y0 = rect.top() + (rect.height() - (2.0 * cell + gap)) / 2.0;
    for (dx, dy, color) in [
        (0.0_f32, 0.0_f32, palette.brand_cyan),
        (cell + gap, 0.0, palette.brand_green),
        (0.0, cell + gap, palette.brand_violet),
        (cell + gap, cell + gap, palette.brand_amber),
    ] {
        painter.rect_filled(
            egui::Rect::from_min_size(egui::pos2(x0 + dx, y0 + dy), egui::vec2(cell, cell)),
            3.0_f32,
            color,
        );
    }
}

fn put_in_slot<R>(
    ui: &mut egui::Ui,
    slot: egui::Rect,
    add: impl FnOnce(&mut egui::Ui) -> R,
) -> egui::InnerResponse<R> {
    ui.allocate_new_ui(
        egui::UiBuilder::new()
            .max_rect(slot)
            .layout(egui::Layout::left_to_right(egui::Align::Center)),
        |child| {
            child.spacing_mut().item_spacing = egui::vec2(0.0, 0.0);
            add(child)
        },
    )
}

pub(crate) fn show_top(nexora: &mut Nexora, ctx: &egui::Context, palette: theme::Palette) {
    egui::TopBottomPanel::top("nexora_topbar")
        .exact_height(TOPBAR_HEIGHT)
        .frame(
            egui::Frame::new()
                .fill(palette.panel)
                .stroke(Stroke::new(1.0_f32, palette.line))
                .inner_margin(egui::Margin::symmetric(16, 0)),
        )
        .show(ctx, |ui| {
            let full = ui.available_rect_before_wrap();
            let zones = topbar_layout(full);

            // Бренд NEXORA (клик возвращает на «Приложения»).
            put_in_slot(ui, zones.brand, |b| {
                let (rect, mut resp) = b.allocate_exact_size(
                    egui::vec2(zones.brand.width(), 36.0),
                    egui::Sense::click(),
                );
                if resp.hovered() {
                    b.painter().rect_filled(rect, 5.0, palette.card_hover);
                    b.painter().rect_stroke(
                        rect,
                        5.0,
                        Stroke::new(1.0_f32, palette.line),
                        egui::StrokeKind::Inside,
                    );
                }
                let tile = egui::Rect::from_center_size(
                    egui::pos2(rect.left() + 2.0 + 15.0, rect.center().y),
                    egui::vec2(30.0, 30.0),
                );
                paint_brand_mark(b.painter(), tile, palette);
                b.painter().text(
                    egui::pos2(tile.right() + 6.0, rect.center().y),
                    Align2::LEFT_CENTER,
                    "NEXORA",
                    FontId::proportional(13.5),
                    palette.ink,
                );
                if resp.clicked() {
                    nexora.page = Tab::Apps;
                }
            });

            // Четыре основные вкладки.
            let tab_defs = [
                (Tab::Apps, "Приложения", zones.tabs[0]),
                (Tab::Projects, "Проекты", zones.tabs[1]),
                (Tab::Downloads, "Загрузки", zones.tabs[2]),
                (Tab::System, "Система", zones.tabs[3]),
            ];
            for (tab, label, rect) in tab_defs {
                put_in_slot(ui, rect, |t| {
                    if theme::tab_button(t, label, nexora.page == tab, rect.width()).clicked() {
                        nexora.page = tab;
                    }
                });
            }

            // Поиск по центру (id "search_apps", фокусируется по Ctrl+K).
            let search_hint = if zones.search.width() >= 290.0 {
                "Поиск программ и проектов…  Ctrl+K"
            } else {
                "Поиск…  Ctrl+K"
            };
            ui.put(
                zones.search,
                egui::TextEdit::singleline(&mut nexora.search)
                    .id(egui::Id::new("search_apps"))
                    .hint_text(
                        egui::RichText::new(search_hint)
                            .size(12.5)
                            .color(palette.faint),
                    )
                    .font(FontId::proportional(13.0))
                    .desired_width((zones.search.width() - 30.0).max(40.0))
                    .margin(egui::Margin::symmetric(12, 6)),
            );

            // Колокольчик с числом доступных обновлений Hub.
            let updates_count = super::apps::updatable_apps(nexora).len();
            let bell_selected =
                nexora.page == Tab::Apps && nexora.apps_filter == AppsFilter::Updates;
            let bell_tip = if updates_count == 0 {
                "Нет доступных обновлений управляемых программ Hub — открыть фильтр «Обновления»"
                    .to_string()
            } else {
                format!("Доступно обновлений Hub: {updates_count} — открыть список")
            };
            let bell_rect = zones.bell;
            put_in_slot(ui, bell_rect, |r| {
                if theme::icon_button_fixed(
                    r,
                    egui_phosphor::regular::BELL,
                    &updates_count.to_string(),
                    bell_selected,
                    bell_rect.width(),
                    Some(bell_tip),
                )
                .clicked()
                {
                    nexora.page = Tab::Apps;
                    nexora.apps_filter = AppsFilter::Updates;
                    nexora.search.clear();
                }
            });

            // Шестерёнка «Настройки» (открывает страницу настроек без вкладки настроек в основном ряду).
            let settings_selected = nexora.page == Tab::Settings;
            let settings_rect = zones.settings;
            put_in_slot(ui, settings_rect, |s| {
                if theme::icon_button_fixed(
                    s,
                    egui_phosphor::regular::GEAR,
                    "Настройки",
                    settings_selected,
                    settings_rect.width(),
                    Some("Настройки Nexora".to_string()),
                )
                .clicked()
                {
                    nexora.page = Tab::Settings;
                }
            });
        });
}

pub(crate) fn show_bottom(nexora: &mut Nexora, ctx: &egui::Context, palette: theme::Palette) {
    egui::TopBottomPanel::bottom("status_bar")
        .exact_height(30.0)
        .frame(
            egui::Frame::new()
                .fill(palette.panel)
                .stroke(Stroke::new(1.0_f32, palette.line))
                .inner_margin(egui::Margin::symmetric(16, 0)),
        )
        .show(ctx, |ui| {
            let row = ui.available_rect_before_wrap();
            let left_rect = egui::Rect::from_min_max(
                egui::pos2(row.left(), row.top()),
                egui::pos2((row.right() - 200.0).max(row.left()), row.bottom()),
            );
            ui.allocate_new_ui(
                egui::UiBuilder::new()
                    .max_rect(left_rect)
                    .layout(egui::Layout::left_to_right(egui::Align::Center)),
                |l| {
                    let text = if nexora.notice.is_empty() {
                        "Статус источника указан в каждой карточке · проекты и медиа хранятся отдельно".to_string()
                    } else {
                        nexora.notice.clone()
                    };
                    let resp = l.add(
                        egui::Label::new(
                            egui::RichText::new(&text)
                                .size(11.5)
                                .color(palette.muted),
                        )
                        .truncate(),
                    );
                    if !nexora.notice.is_empty() {
                        resp.on_hover_text(text);
                    }
                },
            );
            let right_rect = egui::Rect::from_min_max(
                egui::pos2((row.right() - 190.0).max(left_rect.right()), row.top()),
                row.max,
            );
            ui.allocate_new_ui(
                egui::UiBuilder::new()
                    .max_rect(right_rect)
                    .layout(egui::Layout::right_to_left(egui::Align::Center)),
                |r| {
                    r.label(
                        egui::RichText::new(format!("{} приложений", nexora.settings.apps.len()))
                            .size(11.0)
                            .color(palette.faint),
                    );
                },
            );
        });
}
