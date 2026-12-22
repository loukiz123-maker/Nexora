use super::theme;
use crate::{save_settings, source_channel_prefs_file, source_channel_word, Job, SourceChannel};
use eframe::egui;

impl crate::Nexora {
    fn persist_settings(&mut self) -> bool {
        if self.enqueue_job(Job::SaveSettings(self.settings.clone())) {
            save_settings(&self.settings, &self.paths);
            true
        } else {
            false
        }
    }

    pub(crate) fn settings_page(&mut self, ui: &mut egui::Ui) {
        let palette = theme::Palette::dark();
        theme::top_down_left(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::section_title(ui, palette, "Настройки", None);
            ui.add_space(10.0);

            // 1. Проверка обновлений программ и параметры сборки.
            theme::card_frame(palette).show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::top_down_left(ui, |ui| {
                    theme::section_title(ui, palette, "Обновления программ и сборка", None);
                    ui.add_space(8.0);

                    let auto_changed = ui
                        .checkbox(
                            &mut self.settings.auto_check_updates,
                            egui::RichText::new(
                                "Автоматически проверять обновления установленных программ",
                            )
                            .size(13.0)
                            .color(palette.ink),
                        )
                        .changed();
                    if auto_changed && self.persist_settings() {
                        self.notice = if self.settings.auto_check_updates {
                            "Автоматическая проверка обновлений включена".into()
                        } else {
                            "Автоматическая проверка отключена; ручная проверка доступна".into()
                        };
                    }

                    ui.add_space(4.0);
                    ui.label(
                        egui::RichText::new("Интервал автоматической проверки GitHub")
                            .size(12.0)
                            .color(palette.muted),
                    );
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(10.0, 8.0);
                        ui.add_enabled(
                            self.settings.auto_check_updates,
                            egui::Slider::new(&mut self.settings.auto_check_seconds, 300..=3600)
                                .suffix(" сек"),
                        );
                        ui.label(
                            egui::RichText::new(format!(
                                "(≈ {} мин)",
                                self.settings.auto_check_seconds / 60
                            ))
                            .size(12.0)
                            .color(palette.faint),
                        );
                    });

                    ui.add_space(4.0);
                    ui.checkbox(
                        &mut self.settings.native_cpu,
                        egui::RichText::new(
                            "Оптимизировать сборки для процессора (target-cpu=native)",
                        )
                        .size(13.0)
                        .color(palette.ink),
                    );
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new("Применяется при сборке программ из исходников на этом компьютере. Интервал и оптимизацию сборки сохраните кнопкой ниже.")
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
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "Последняя проверка обновлений: {last_check}"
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
                        self.notice = "Настройки сохранены".into();
                    }
                });
            });

            ui.add_space(12.0);

            // 2. Канал источников: Stable по умолчанию, Preview только явно и при поддержке политики.
            theme::card_frame(palette).show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::top_down_left(ui, |ui| {
                    theme::section_title(ui, palette, "Канал источников программ", None);
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "Базовый канал — {}. Preview выключен по умолчанию: он включается только для конкретной программы при явном выборе пользователем и только там, где Preview-ветка разрешена проверенной политикой источника.",
                                source_channel_word(SourceChannel::Stable)
                            ))
                            .size(12.0)
                            .color(palette.ink),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "Выбор источника и канала для каждой программы отдельно (и свои URL/ветка для Git-сборок) делается на странице программы в блоке «Источник и канал обновлений» и хранится в файле {}. Для этого тестового обновления для NexoraStudio изначально выбран и сохранён канал Preview. {}",
                                crate::app_sources::preferences_file(&self.paths.config).display(),
                                crate::app_sources::studio_preview_warning()
                            ))
                            .size(12.0)
                            .color(palette.warning),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "Сейчас в списке явно выбранных пользователем для Preview: {} программ.",
                                self.channel_prefs.preview_apps.len()
                            ))
                            .size(12.0)
                            .color(palette.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "Хранится отдельно от общих настроек в файле: {}",
                                source_channel_prefs_file(&self.paths.config).display()
                            ))
                            .size(11.5)
                            .monospace()
                            .color(palette.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0);
                    if theme::button(
                        ui,
                        "Сохранить настройку стабильного канала (Stable)",
                        theme::ButtonStyle::Outline,
                        true,
                        0.0,
                    )
                    .on_hover_text(
                        "Очищает список программ с явно выбранным Preview и сохраняет стабильный канал",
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
                                    "Настройки канала сохранены в {} (Stable; установки без явного нажатия на карточке не выполняются).",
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
