use crate::{launcher_ui, Job, PackageManager, ToolStatus};

use eframe::egui;

impl crate::Nexora {
    pub(crate) fn system_page(&mut self, ui: &mut egui::Ui) {
        let palette = crate::launcher_ui::Palette::dark();
        if !self.system_checked && !self.system_check_pending {
            if self.enqueue_job(Job::CheckSystem) {
                self.system_check_pending = true;
            }
        }
        ui.add_space(10.0);
        let mut refresh = false;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("СИСТЕМА LINUX")
                    .strong()
                    .size(13.0)
                    .color(palette.muted),
            );
            refresh = ui
                .button(format!(
                    "{} Проверить систему",
                    egui_phosphor::regular::ARROW_CLOCKWISE
                ))
                .clicked();
        });
        if refresh && !self.system_check_pending {
            if self.enqueue_job(Job::CheckSystem) {
                self.system_check_pending = true;
                self.notice = "Проверка системы выполняется в фоне…".into();
            }
        }
        ui.add_space(9.0);
        if !self.system_checked {
            ui.label(
                egui::RichText::new("Сбор сведений о системе выполняется в фоне…")
                    .small()
                    .color(palette.muted),
            );
        }
        egui::Frame::group(ui.style())
            .fill(palette.sunken)
            .stroke(egui::Stroke::new(1.0_f32, palette.line))
            .corner_radius(10.0)
            .inner_margin(15.0)
            .show(ui, |ui| {
                ui.label(
                    egui::RichText::new(format!("Процессор: {}", self.system_info.cpu)).strong(),
                );
                ui.label(format!("Графика: {}", self.system_info.gpu));
                ui.add_space(4.0);
                ui.label(format!(
                    "{} · Диск: {}",
                    self.system_info.memory, self.system_info.disk
                ));
                ui.label(format!(
                    "{} · {} · {}",
                    self.system_info.vaapi, self.system_info.wayland, self.system_info.pipewire
                ));
            });
        ui.add_space(12.0);
        let query = self.search.to_lowercase();
        let tools: Vec<ToolStatus> = self
            .system_info
            .tools
            .iter()
            .filter(|tool| {
                query.is_empty()
                    || tool.name.contains(query.as_str())
                    || tool.package.contains(query.as_str())
            })
            .cloned()
            .collect();
        crate::ui::theme::section_title(ui, palette, "СИСТЕМНЫЕ ЗАВИСИМОСТИ", Some(tools.len()));
        let columns = if ui.available_width() >= 880.0 { 2 } else { 1 };
        crate::ui::theme::left_grid(ui, &tools, columns, 16.0, 16.0, |cell_ui, tool| {
            let palette = launcher_ui::Palette::dark();
            egui::Frame::group(cell_ui.style())
                .fill(palette.raised)
                .stroke(egui::Stroke::new(1.0_f32, palette.line))
                .corner_radius(5.0)
                .inner_margin(12.0)
                .show(cell_ui, |ui| {
                    ui.set_width(ui.available_width());
                    ui.with_layout(egui::Layout::top_down(egui::Align::LEFT), |ui| {
                        ui.horizontal(|ui| {
                            let (icon, color, status_text) = if tool.available {
                                (
                                    egui_phosphor::regular::CHECK_CIRCLE,
                                    palette.success,
                                    "Установлено",
                                )
                            } else {
                                (
                                    egui_phosphor::regular::WARNING_CIRCLE,
                                    palette.warning,
                                    "Не установлено",
                                )
                            };
                            ui.label(egui::RichText::new(icon).size(20.0).color(color));
                            ui.vertical(|ui| {
                                ui.label(
                                    egui::RichText::new(&tool.name).strong().color(palette.ink),
                                );
                                ui.label(
                                    egui::RichText::new(format!(
                                        "{} · {}",
                                        tool.package, status_text
                                    ))
                                    .small()
                                    .color(palette.muted),
                                );
                            });
                            let pending = self.pending_packages.contains(&tool.package);
                            let manager = self.package_manager;
                            let package_supported = manager.is_some()
                                && (tool.package == "flatpak"
                                    || manager == Some(PackageManager::Pacman));
                            if !tool.available && package_supported {
                                if ui
                                    .add_enabled(
                                        !pending,
                                        egui::Button::new(if pending {
                                            "Устанавливается…"
                                        } else {
                                            "Установить"
                                        }),
                                    )
                                    .clicked()
                                {
                                    self.request_package_confirmation(&tool.package, &tool.name);
                                }
                            }
                        });
                    });
                });
        });
        ui.add_space(8.0);
        ui.label(egui::RichText::new("Flatpak можно установить через доступный пакетный менеджер. Список остальных инструментов содержит пакетные имена Arch/CachyOS; для них Nexora не подставляет неподтверждённые имена в другой дистрибутив.").small().color(palette.muted));
    }
}
