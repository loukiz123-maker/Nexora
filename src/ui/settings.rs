use crate::{save_settings, source_channel_prefs_file, source_channel_word, Job, SourceChannel};

use eframe::egui;

impl crate::Nexora {
    pub(crate) fn settings_page(&mut self, ui: &mut egui::Ui) {
        let palette = crate::launcher_ui::Palette::dark();
        ui.add_space(16.0);
        egui::Frame::group(ui.style()).inner_margin(20.0).show(ui, |ui| {
            ui.set_max_width(720.0);
            ui.heading("Настройки Nexora"); ui.add_space(12.0);
            let auto_changed = ui.checkbox(&mut self.settings.auto_check_updates, "Автоматически проверять обновления установленных программ").changed();
            if auto_changed {
                if self.enqueue_job(Job::SaveSettings(self.settings.clone())) {
                    save_settings(&self.settings, &self.paths);
                    self.notice = if self.settings.auto_check_updates { "Автоматическая проверка обновлений включена".into() } else { "Автоматическая проверка отключена; ручная проверка доступна".into() };
                }
            }
            ui.label("Интервал автоматической проверки GitHub");
            ui.add_enabled(self.settings.auto_check_updates, egui::Slider::new(&mut self.settings.auto_check_seconds, 300..=3600).suffix(" сек"));
            ui.checkbox(&mut self.settings.native_cpu, "Оптимизировать сборки для процессора (target-cpu=native)");
            ui.add_space(14.0);
            if ui.button("Сохранить настройки").clicked() { save_settings(&self.settings, &self.paths); let _ = self.enqueue_job(Job::SaveSettings(self.settings.clone())); self.notice = "Настройки сохранены".into(); }
            ui.add_space(16.0);
            ui.separator();
            ui.label(egui::RichText::new("Канал источников программ").strong());
            ui.label(format!("Сейчас используется канал: {} (preview по умолчанию выключен; включается только при явном выборе пользователем для настроенного источника). Настройки канала хранятся отдельно от карточек и Settings в файле {}.", source_channel_word(SourceChannel::Stable), source_channel_prefs_file(&self.paths.config).display()));
            if ui.button("Сохранить настройку стабильного канала (Stable)").clicked() {
                self.channel_prefs.preview_apps.clear();
                match self.channel_prefs.save(&source_channel_prefs_file(&self.paths.config)) {
                    Ok(()) => self.notice = format!("Настройки канала сохранены в {} (Stable; установки без явного нажатия на карточке не выполняются).", source_channel_prefs_file(&self.paths.config).display()),
                    Err(error) => self.notice = error,
                }
            }
            ui.add_space(16.0);
            ui.separator();
            ui.label(egui::RichText::new("Дополнительно").strong());
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Проверить систему").clicked() { self.page = crate::ui::Tab::System; }
                if ui.button("Папки Nexora").clicked() { self.page = crate::ui::Tab::Projects; self.projects_tab = crate::ui::ProjectsTab::Folders; }
                if ui.button("Добавить программу из GitHub").clicked() { self.page = crate::ui::Tab::Apps; self.add_dialog_open = true; }
                let check_label = if self.self_update_busy { "Идёт обновление…" } else { "Проверить наличие обновления" };
                if ui.add_enabled(!self.self_update_busy, egui::Button::new(check_label)).clicked() {
                    self.start_self_update_check();
                }
                let update_label = if self.self_update_busy { "Обновляю и перезапускаю Nexora…" } else { "Обновить и перезапустить Nexora" };
                if ui.add_enabled(!self.self_update_busy, egui::Button::new(update_label).fill(palette.action)).clicked() {
                    if self.enqueue_job(Job::SelfUpdate) {
                        self.self_update_busy = true;
                        self.notice = "Получаю обновления GitHub, собираю программу и перезапущу её после установки…".into();
                    }
                }
            });
            ui.label(egui::RichText::new("Одно нажатие: безопасно синхронизирует Git-ветку, собирает релиз и заменяет установленный файл. Cargo требуется; локальные отслеживаемые изменения не перезаписываются.").small().color(palette.muted));
        });
    }
}
