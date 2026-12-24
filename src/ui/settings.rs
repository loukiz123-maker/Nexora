use super::theme;
use crate::{source_channel_prefs_file, Job};
use eframe::egui;

impl crate::Nexora {
    /// Сохраняет настройки РОВНО ОДИН раз: только фоновая задача `Job::SaveSettings` пишет на диск
    /// через `save_settings_checked` (атомарная запись `apps.json` и `settings.json`), а UI не делает
    /// вторую параллельную запись. Worker сразу обновляет свою копию настроек.
    pub(crate) fn persist_settings(&mut self) -> bool {
        self.enqueue_job(Job::SaveSettings(self.settings.clone()))
    }

    pub(crate) fn settings_page(&mut self, ui: &mut egui::Ui) {
        let palette = theme::Palette::dark();
        theme::top_down_left(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section_title(ui, palette, "Настройки", None);
            ui.add_space(10.0);

            // 1. Проверка обновлений программ и параметры сборки — сохраняются сразу при изменении.
            theme::card_frame(palette).show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::top_down_left(ui, |ui| {
                    theme::section_title(ui, palette, "Обновления программ и сборка", None);
                    ui.add_space(8.0);

                    let auto_changed = ui
                        .checkbox(
                            &mut self.settings.auto_check_updates,
                            egui::RichText::new(
                                "Автоматически проверять обновления источников выбранных программ",
                            )
                            .size(13.0)
                            .color(palette.ink),
                        )
                        .changed();
                    if auto_changed && self.persist_settings() {
                        self.notice = if self.settings.auto_check_updates {
                            "Автоматическая проверка обновлений включена (настройка сразу сохранена)".into()
                        } else {
                            "Автоматическая проверка отключена; ручная проверка доступна (настройка сохранена)".into()
                        };
                    }

                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("Интервал автоматической проверки источников (сек)")
                            .size(12.0)
                            .color(palette.muted),
                    );
                    let slider_changed = ui
                        .horizontal_wrapped(|ui| {
                            ui.spacing_mut().item_spacing = egui::vec2(10.0, 8.0);
                            let changed = ui
                                .add_enabled(
                                    self.settings.auto_check_updates,
                                    egui::Slider::new(
                                        &mut self.settings.auto_check_seconds,
                                        300..=3600,
                                    )
                                    .suffix(" сек"),
                                )
                                .changed();
                            ui.label(
                                egui::RichText::new(format!(
                                    "(≈ {} мин)",
                                    self.settings.auto_check_seconds / 60
                                ))
                                .size(12.0)
                                .color(palette.faint),
                            );
                            changed
                        })
                        .inner;
                    if slider_changed {
                        let _ = self.persist_settings();
                    }

                    ui.add_space(4.0);
                    let cpu_changed = ui
                        .checkbox(
                            &mut self.settings.native_cpu,
                            egui::RichText::new(
                                "Оптимизировать сборки для процессора (target-cpu=native)",
                            )
                            .size(13.0)
                            .color(palette.ink),
                        )
                        .changed();
                    if cpu_changed {
                        let enabled = self.settings.native_cpu;
                        if self.persist_settings() {
                            self.notice = if enabled {
                                "Оптимизация сборки под процессор включена и сразу сохранена (применяется при следующей сборке)".into()
                            } else {
                                "Оптимизация сборки под процессор отключена и сразу сохранена (применяется при следующей сборке)".into()
                            };
                        }
                    }
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new("Галочки автоматической проверки и target-cpu=native, а также ползунок интервала сохраняются сразу при изменении (одной атомарной записью через фоновую задачу). В Settings ровно 5 полей — выбор каналов сюда не записывается.")
                                .size(11.5)
                                .color(palette.muted),
                        )
                        .wrap(),
                    );

                    let last_check = self
                        .settings
                        .last_update_check
                        .map(|secs| {
                            let when = std::time::UNIX_EPOCH
                                + std::time::Duration::from_secs(secs);
                            crate::relative_time(Some(when))
                        })
                        .unwrap_or_else(|| "ещё не выполнялась".to_string());
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "Последняя проверка обновлений: {last_check}. Отчёт проверки хранится отдельно от Settings — в файле {}.",
                                crate::update_state::UpdateCheckReport::file_path(&self.paths.config).display()
                            ))
                            .size(11.5)
                            .color(palette.muted),
                        )
                        .wrap(),
                    );

                    ui.add_space(8.0);
                    if theme::button(
                        ui,
                        "Сохранить настройки",
                        theme::ButtonStyle::Primary,
                        true,
                        0.0,
                    )
                    .clicked()
                        && self.persist_settings()
                    {
                        self.notice = "Текущие настройки переданы на сохранение (одна атомарная запись на диск)".into();
                    }
                });
            });

            ui.add_space(12.0);

            // 2. Канал источников: реальные выборы в app-sources.json (по карточкам), а не legacy preview_apps.
            theme::card_frame(palette).show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::top_down_left(ui, |ui| {
                    theme::section_title(ui, palette, "Каналы и источники программ", None);
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(
                                "Реальный канал и источник для программ со сборкой из Git выбираются отдельно для каждой карточки на её странице («Программы» → программа → «Источник и канал обновлений») и хранятся в файле app-sources.json — НЕ в Settings.",
                            )
                            .size(12.5)
                            .color(palette.ink),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0);
                    let studio_def_branch = crate::STUDIO_BRANCH;
                    let studio_preview_branch = crate::app_sources::STUDIO_PREVIEW_BRANCH;
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "По умолчанию сейчас: для NexoraStudio предустановлен стабильный канал Stable (ветка {studio_def_branch}). Нестабильный Preview (ветка {studio_preview_branch}) или источник пользователя ставятся только после вашего явного выбора и подтверждения источника. Для NexoraVoice источник независим (стабильный канал — ветка {}), Voice НЕ наследует Preview или Custom выбор Studio. Остальные программы ставятся из официальных пакетов Flatpak, системных пакетов или файла релиза с закреплённой SHA-256 — пользовательский Git для них запрещён.",
                                crate::STUDIO_BRANCH
                            ))
                            .size(12.0)
                            .color(palette.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);
                    let apps_snapshot: Vec<crate::AppEntry> = self
                        .settings
                        .apps
                        .iter()
                        .filter(|app| crate::app_sources::supports_source_choice(app))
                        .cloned()
                        .collect();
                    for app in &apps_snapshot {
                        let sel = self.app_sources.selection_for(app);
                        let custom_note = if sel.is_custom {
                            " (источник пользователя, не проверен Hub)"
                        } else {
                            ""
                        };
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!(
                                    "• {}: канал «{}» · ветка/ref «{}» · источник {} · метка «{}»{}",
                                    app.name,
                                    sel.channel_name(),
                                    sel.branch,
                                    sel.repo_url,
                                    sel.source_label(),
                                    custom_note
                                ))
                                .size(12.0)
                                .monospace()
                                .color(if sel.is_custom { palette.warning } else { palette.ink }),
                            )
                            .wrap(),
                        );
                        if crate::app_sources::supports_studio_presets(app) {
                            let stable_now = !sel.is_custom && !sel.is_preview_channel();
                            let preview_now = sel.is_preview_channel();
                            let mut studio_choice = None;
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(6.0, 6.0);
                                if theme::tab_button(
                                    ui,
                                    &format!("Stable ({})", crate::STUDIO_BRANCH),
                                    stable_now,
                                    140.0,
                                )
                                .clicked()
                                    && !stable_now
                                {
                                    studio_choice =
                                        Some(crate::app_sources::AppSourceChoice::Stable);
                                }
                                if theme::tab_button(ui, "Preview", preview_now, 100.0)
                                    .clicked()
                                    && !preview_now
                                {
                                    studio_choice =
                                        Some(crate::app_sources::AppSourceChoice::Preview);
                                }
                            });
                            if let Some(choice) = studio_choice {
                                // Пишет только в Config/app-sources.json, сохраняя записи других карточек,
                                // installed SHA и extra, и сразу перечитывает self.app_sources.
                                // 5 полей Settings и channel_prefs при этом не меняются.
                                self.apply_app_source_choice(app, choice);
                            }
                        }
                        ui.add_space(3.0);
                    }
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "Файл реальных выборов: {}. Проекты пользователя (.kadrix v5/v6) Hub сам не открывает и не сохраняет.\nПредупреждение Preview: {}",
                                crate::app_sources::preferences_file(&self.paths.config).display(),
                                crate::app_sources::studio_preview_warning()
                            ))
                            .size(11.5)
                            .color(palette.warning),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0);
                    let mut go_studio = false;
                    if theme::button(
                        ui,
                        "Перейти на страницу NexoraStudio (Stable / Preview / свой Git)",
                        theme::ButtonStyle::Outline,
                        true,
                        360.0,
                    )
                    .clicked()
                    {
                        go_studio = true;
                    }
                    if go_studio {
                        if self
                            .settings
                            .apps
                            .iter()
                            .any(|app| app.name == "NexoraStudio")
                        {
                            self.page = crate::ui::Tab::Apps;
                            self.selected_app = Some("NexoraStudio".to_string());
                        } else {
                            self.notice = "Карточка NexoraStudio не найдена в списке программ".into();
                        }
                    }

                    ui.add_space(10.0);
                    ui.separator();
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "Отдельно — устаревший дополнительный список preview_apps из файла {} (записей: {}). Он используется только старой подсказкой «План источника» для карточек без выбора источника и НЕ задаёт канал обновлений Studio/Voice (их выбор берётся только из app-sources.json).",
                                source_channel_prefs_file(&self.paths.config).display(),
                                self.channel_prefs.preview_apps.len()
                            ))
                            .size(11.5)
                            .color(palette.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);
                    if theme::button(
                        ui,
                        "Очистить только этот старый список preview_apps (не трогая app-sources.json)",
                        theme::ButtonStyle::Subtle,
                        true,
                        520.0,
                    )
                    .on_hover_text(
                        "Очищает исключительно старый список channel_prefs.preview_apps. Выбранные каналы карточек в app-sources.json НЕ переключаются.",
                    )
                    .clicked()
                    {
                        self.channel_prefs.preview_apps.clear();
                        match self
                            .channel_prefs
                            .save(&source_channel_prefs_file(&self.paths.config))
                        {
                            Ok(()) => {
                                self.notice = format!(
                                    "Очищен только старый вспомогательный список preview_apps в {}. Реальные каналы программ в app-sources.json (включая Preview у Studio) НЕ изменялись.",
                                    source_channel_prefs_file(&self.paths.config).display()
                                );
                            }
                            Err(error) => self.notice = error,
                        }
                    }
                });
            });

            ui.add_space(12.0);

            // 3. Обновление самой Nexora (Hub).
            theme::card_frame(palette).show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::top_down_left(ui, |ui| {
                    theme::section_title(ui, palette, "Обновление самой Nexora", None);
                    ui.add_space(6.0);

                    let status_text = if self.self_update_busy {
                        "Проверка или установка обновления Nexora выполняется…".to_string()
                    } else if self.self_update {
                        "По последней проверке на GitHub доступно обновление ветки Nexora.".to_string()
                    } else {
                        "Самообновление выполняется только по явному нажатию из исходников ветки Nexora на GitHub."
                            .to_string()
                    };
                    let status_color = if self.self_update_busy || self.self_update {
                        palette.accent
                    } else {
                        palette.muted
                    };
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(status_text).size(12.5).color(status_color),
                        )
                        .wrap(),
                    );

                    ui.add_space(10.0);
                    let mut run_self_check = false;
                    let mut run_self_update = false;
                    let mut open_nexora_log = false;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                        let check_label = if self.self_update_busy {
                            "Идёт обновление…"
                        } else {
                            "Проверить наличие обновления"
                        };
                        if theme::button(
                            ui,
                            check_label,
                            theme::ButtonStyle::Outline,
                            !self.self_update_busy,
                            0.0,
                        )
                        .clicked()
                        {
                            run_self_check = true;
                        }

                        let update_label = if self.self_update_busy {
                            "Обновляю и перезапускаю Nexora…"
                        } else {
                            "Обновить и перезапустить Nexora"
                        };
                        if theme::button(
                            ui,
                            update_label,
                            theme::ButtonStyle::Primary,
                            !self.self_update_busy,
                            0.0,
                        )
                        .clicked()
                        {
                            run_self_update = true;
                        }

                        if theme::button(
                            ui,
                            "Журнал Nexora",
                            theme::ButtonStyle::Outline,
                            true,
                            0.0,
                        )
                        .clicked()
                        {
                            open_nexora_log = true;
                        }
                    });

                    if run_self_check {
                        self.start_self_update_check();
                    }
                    if run_self_update && self.enqueue_job(Job::SelfUpdate) {
                        self.self_update_busy = true;
                        self.notice = "Получаю обновления GitHub, собираю программу и перезапущу её после установки…".into();
                    }
                    if open_nexora_log {
                        self.show_logs = Some("Nexora".to_string());
                    }

                    ui.add_space(8.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(
                                "Одно нажатие безопасно синхронизирует Git-ветку, собирает релиз и заменяет установленный файл. Cargo требуется; локальные отслеживаемые изменения не перезаписываются.",
                            )
                            .size(11.5)
                            .color(palette.muted),
                        )
                        .wrap(),
                    );
                });
            });

            ui.add_space(12.0);

            // 4. Быстрые переходы к связанным разделам.
            theme::card_frame(palette).show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::top_down_left(ui, |ui| {
                    theme::section_title(ui, palette, "Быстрые переходы", None);
                    ui.add_space(8.0);
                    let mut go_system = false;
                    let mut go_folders = false;
                    let mut go_add_app = false;
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                        if theme::button(
                            ui,
                            "Система и зависимости",
                            theme::ButtonStyle::Outline,
                            true,
                            0.0,
                        )
                        .clicked()
                        {
                            go_system = true;
                        }
                        if theme::button(ui, "Папки Nexora", theme::ButtonStyle::Outline, true, 0.0)
                            .clicked()
                        {
                            go_folders = true;
                        }
                        if theme::button(
                            ui,
                            "Добавить программу из GitHub",
                            theme::ButtonStyle::Outline,
                            true,
                            0.0,
                        )
                        .clicked()
                        {
                            go_add_app = true;
                        }
                    });
                    if go_system || go_folders {
                        self.page = crate::ui::Tab::System;
                    }
                    if go_add_app {
                        self.page = crate::ui::Tab::Apps;
                        self.add_dialog_open = true;
                    }
                });
            });

            ui.add_space(8.0);
        });
    }
}
