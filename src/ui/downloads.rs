use super::theme;
use crate::{system_package, Nexora};
use eframe::egui;
use std::sync::atomic::Ordering;

/// Страница «Загрузки»: на этапе 2 показывает реальные текущие задачи установки/обновления и их ошибки.
/// Полная компоновка страницы «Загрузки» доводится до финального вида на этапе 6.
pub(crate) fn show(nexora: &mut Nexora, ui: &mut egui::Ui, palette: theme::Palette) {
    theme::section_title(ui, palette, "Активные задачи", None);
    ui.add_space(8.0);

    let mut active_items: Vec<(crate::AppEntry, crate::AppState, bool)> = Vec::new();
    let mut errors: Vec<crate::AppEntry> = Vec::new();
    for app in &nexora.settings.apps {
        let state = nexora.states.get(&app.name).cloned().unwrap_or_default();
        let pkg_pending =
            system_package(app).is_some_and(|pkg| nexora.pending_packages.contains(pkg));
        if state.busy || state.update_checking || pkg_pending {
            active_items.push((app.clone(), state.clone(), pkg_pending));
        }
        if state.error || state.update_error.is_some() {
            errors.push(app.clone());
        }
    }

    if nexora.update_check.running {
        theme::card_frame(palette).show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::top_down_left(ui, |ui| {
                ui.label(
                    egui::RichText::new("Проверка обновлений источников Hub")
                        .size(13.5)
                        .strong()
                        .color(palette.ink),
                );
                let fraction = if nexora.update_check.total == 0 {
                    0.3
                } else {
                    nexora.update_check.completed as f32 / nexora.update_check.total as f32
                };
                ui.add(
                    egui::ProgressBar::new(fraction)
                        .animate(true)
                        .fill(palette.progress_fill)
                        .text(format!(
                            "{} · {}/{}",
                            nexora.update_check.current,
                            nexora.update_check.completed,
                            nexora.update_check.total
                        )),
                );
            });
        });
        ui.add_space(8.0);
    }

    if active_items.is_empty() {
        theme::card_frame(palette).show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::top_down_left(ui, |ui| {
                ui.label(
                    egui::RichText::new("Сейчас ничего не устанавливается и не обновляется")
                        .size(13.5)
                        .color(palette.muted),
                );
            });
        });
        ui.add_space(8.0);
    } else {
        for (app, state, pkg_pending) in active_items {
            theme::card_frame(palette).show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::top_down_left(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(egui::RichText::new(&app.name).size(14.0).strong().color(palette.ink));
                        if pkg_pending && !state.busy {
                            ui.label(egui::RichText::new("Установка системного пакета…").size(12.0).color(palette.muted));
                        } else if state.update_checking && !state.busy {
                            ui.label(egui::RichText::new("Проверка обновления…").size(12.0).color(palette.muted));
                        }
                        let has_cancel_token = state.busy && nexora.operations.token(&app.name).is_some();
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |r| {
                            if has_cancel_token {
                                let canceling = nexora.operations.token(&app.name).is_some_and(|token| token.load(Ordering::Acquire));
                                if theme::button(r, if canceling { "Отмена…" } else { "Отмена" }, theme::ButtonStyle::Outline, !canceling, 96.0).clicked() {
                                    if nexora.operations.cancel(&app.name) {
                                        nexora.notice = format!("Отмена {} запрошена; уже работающие процессы не закрываются", app.name);
                                    }
                                }
                            }
                        });
                    });
                    if state.busy {
                        ui.add(egui::ProgressBar::new(state.progress).animate(true).fill(palette.progress_fill).text(&state.status));
                    }
                });
            });
            ui.add_space(8.0);
        }
    }

    if !errors.is_empty() {
        ui.add_space(8.0);
        theme::section_title(ui, palette, "Ошибки и журнал", Some(errors.len()));
        ui.add_space(8.0);
        for app in errors {
            let state = nexora.states.get(&app.name).cloned().unwrap_or_default();
            theme::card_frame(palette).show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::top_down_left(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        ui.label(
                            egui::RichText::new(&app.name)
                                .size(14.0)
                                .strong()
                                .color(palette.ink),
                        );
                        if theme::button(ui, "Журнал", theme::ButtonStyle::Outline, true, 100.0)
                            .clicked()
                        {
                            nexora.show_logs = Some(app.name.clone());
                        }
                    });
                    let message = state
                        .update_error
                        .clone()
                        .unwrap_or_else(|| state.status.clone());
                    if !message.is_empty() {
                        ui.label(
                            egui::RichText::new(message)
                                .size(12.0)
                                .color(palette.danger),
                        );
                    }
                });
            });
            ui.add_space(8.0);
        }
    }
}
