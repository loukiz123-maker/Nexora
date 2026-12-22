use super::theme;
use crate::{craft_projects, launcher_ui, Job, PackageManager, ToolStatus};

use eframe::egui;
use std::path::PathBuf;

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
        self.nexora_folders_section(ui);
    }
    /// Содержимое бывшей подвкладки «Папки Nexora», теперь живущее на вкладке «Система».
    pub(crate) fn nexora_folders_section(&mut self, ui: &mut egui::Ui) {
        let palette = theme::Palette::dark();
        ui.add_space(18.0);
        theme::top_down_left(ui, |ui| {
            theme::section_title(ui, palette, "Папки Nexora", None);
            ui.add_space(4.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new("Служебные папки Hub в ~/.local/share/nexora — нажмите «Открыть», чтобы показать папку в файловом менеджере.")
                        .size(12.0)
                        .color(palette.muted),
                )
                .wrap(),
            );
            ui.add_space(10.0);

            let folders = vec![
                (
                    "Apps".to_string(),
                    self.paths.apps.clone(),
                    "Клоны исходников для сборки Hub",
                ),
                (
                    "Bin".to_string(),
                    self.paths.bin.clone(),
                    "Управляемые бинарники Hub",
                ),
                (
                    "Projects".to_string(),
                    self.paths.projects.clone(),
                    "Папки проектов монтажа и медиа",
                ),
                (
                    "Media".to_string(),
                    self.paths.media.clone(),
                    "Записи экрана (Recordings) и звука (Audio)",
                ),
                (
                    "Config".to_string(),
                    self.paths.config.clone(),
                    "Настройки Hub и реестр карточек",
                ),
                (
                    "Logs".to_string(),
                    self.paths.logs.clone(),
                    "Журналы сборок и установок",
                ),
            ];
            let cols = theme::grid_columns(ui.available_width());
            theme::left_grid(ui, &folders, cols, 16.0, 16.0, |cell_ui, entry| {
                let (name, path, purpose) = entry;
                let opened = egui::Frame::new()
                    .fill(palette.raised)
                    .stroke(egui::Stroke::new(1.0_f32, palette.line))
                    .corner_radius(5.0)
                    .inner_margin(egui::Margin::same(12))
                    .show(cell_ui, |ui| {
                        ui.set_width(ui.available_width());
                        let r = ui
                            .allocate_exact_size(
                                egui::vec2(ui.available_width().max(1.0), 82.0),
                                egui::Sense::hover(),
                            )
                            .0;
                        ui.painter().text(
                            egui::pos2(r.left() + 7.0, r.top() + 11.0),
                            egui::Align2::CENTER_CENTER,
                            egui_phosphor::regular::FOLDER_OPEN,
                            egui::FontId::proportional(15.0),
                            palette.accent,
                        );
                        let mut job = egui::text::LayoutJob::simple_singleline(
                            name.clone(),
                            egui::FontId::proportional(13.5),
                            palette.ink,
                        );
                        job.wrap = egui::text::TextWrapping::from_wrap_mode_and_width(
                            egui::TextWrapMode::Truncate,
                            (r.width() - 26.0).max(1.0),
                        );
                        let g = ui.painter().layout_job(job);
                        ui.painter()
                            .galley(egui::pos2(r.left() + 22.0, r.top()), g, palette.ink);
                        let mut job2 = egui::text::LayoutJob::simple_singleline(
                            (*purpose).to_string(),
                            egui::FontId::proportional(11.5),
                            palette.muted,
                        );
                        job2.wrap = egui::text::TextWrapping::from_wrap_mode_and_width(
                            egui::TextWrapMode::Truncate,
                            r.width().max(1.0),
                        );
                        let g2 = ui.painter().layout_job(job2);
                        ui.painter().galley(
                            egui::pos2(r.left(), r.top() + 27.0),
                            g2,
                            palette.muted,
                        );
                        ui.interact(
                            egui::Rect::from_min_max(
                                egui::pos2(r.left(), r.top()),
                                egui::pos2(r.right(), r.top() + 44.0),
                            ),
                            ui.id().with(("folder_tip", path.as_os_str())),
                            egui::Sense::hover(),
                        )
                        .on_hover_text(path.display().to_string());

                        let btn_rect = egui::Rect::from_min_size(
                            egui::pos2(r.left(), r.top() + 46.0),
                            egui::vec2(r.width(), theme::BUTTON_HEIGHT),
                        );
                        let mut btn_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .max_rect(btn_rect)
                                .layout(egui::Layout::top_down(egui::Align::LEFT)),
                        );
                        theme::button(
                            &mut btn_ui,
                            "Открыть",
                            theme::ButtonStyle::Outline,
                            true,
                            btn_rect.width(),
                        )
                        .clicked()
                    })
                    .inner;

                if opened {
                    let _ = self.enqueue_job(Job::OpenPath(path.clone()));
                }
            });

            ui.add_space(8.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new("Старые папки (~/Nexora, ~/NexoraApps, ~/KadrixStudio, ~/NexoraStudio) не перемещаются и не удаляются.")
                        .size(11.5)
                        .color(palette.muted),
                )
                .wrap(),
            );
            ui.add_space(16.0);
            self.render_craft_zone_explainer_card(ui);
            ui.add_space(16.0);
            self.render_obs_original_data_card(ui);
            ui.add_space(8.0);
        });
    }

    pub(crate) fn render_craft_zone_explainer_card(&mut self, ui: &mut egui::Ui) {
        let palette = crate::launcher_ui::Palette::dark();
        let craft_root = craft_projects::craft_projects_root_runtime();
        let is_fallback = dirs::document_dir().is_none();
        let projects_path = self.paths.projects.clone();
        let media_path = self.paths.media.clone();
        egui::Frame::group(ui.style()).fill(palette.sunken).stroke(egui::Stroke::new(1.0_f32, palette.line_strong)).corner_radius(10.0).inner_margin(15.0).show(ui, |ui| {
            ui.label(egui::RichText::new("Craft Projects — третья зона (документы, таблицы, презентации)").size(14.0).strong().color(palette.accent));
            ui.add_space(6.0);
            ui.label(egui::RichText::new("Три разные зоны, которые нельзя путать:").strong().size(12.0));
            ui.add(egui::Label::new(egui::RichText::new(format!("1. «Мои файлы и проекты» (вкладка 1) — только рабочие папки Hub Projects ({}) и записи Media/Recordings и Media/Audio ({}). Здесь лежат видео-/аудио-проекты и записи программ Nexora, а НЕ документы и таблицы Craft.", projects_path.display(), media_path.display())).size(11.8).color(palette.muted)).wrap());
            ui.add(egui::Label::new(egui::RichText::new(format!("2. Craft Projects (вкладка «Craft Projects») — настоящая зона документов, таблиц и презентаций в стандартном XDG-каталоге «Документы»: {}. Именно здесь программы Craft и пользователь ищут файлы `.docx`, `.odt`, `.pdf`, `.xlsx`, `.pptx`, `.deckcraft` и др.", craft_root.display())).size(11.8).color(palette.accent)).wrap());
            ui.add(egui::Label::new(egui::RichText::new(format!("3. Папка исходников и сборки конкретной программы — Apps/<имя> (например {}), куда Hub клонирует Git-репозиторий для сборки в Bin/. Это код программы, а не пользовательские документы и не настройки приложения.", self.paths.apps.display())).size(11.8).color(palette.muted)).wrap());
            if is_fallback {
                ui.add_space(6.0);
                ui.add(egui::Label::new(egui::RichText::new(format!("Сейчас используется ЗАПАСНОЙ путь {} (потому что `document_dir` системы не определена). Flatpak-манифесты Craft дают программам доступ к `xdg-documents` (`~/.config/user-dirs.dirs` или ~/Documents), поэтому в запасной папке внутри ~/.local/share пакеты Flatpak могут не видеть документы (нет права `--filesystem=home`).", craft_root.display())).size(11.2).color(palette.warning)).wrap());
            } else {
                ui.add_space(6.0);
                ui.add(egui::Label::new(egui::RichText::new(format!("Сейчас определена стандартная папка «Документы» системы, поэтому Craft Projects размещается в {} — доступ к `xdg-documents` есть в официальных Flatpak-манифестах этих четырёх программ.", craft_root.display())).size(11.2).color(palette.success)).wrap());
            }
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Перейти на вкладку «Craft Projects»").clicked() { self.page = crate::ui::Tab::Projects; self.projects_tab = crate::ui::ProjectsTab::Craft; }
                if ui.add_enabled(craft_root.is_dir(), egui::Button::new("Открыть папку Craft Projects")).clicked() {
                    let _ = self.enqueue_job(Job::OpenCraftExistingFolder(craft_root.clone()));
                }
            });
        });
    }

    pub(crate) fn render_obs_original_data_card(&mut self, ui: &mut egui::Ui) {
        let palette = crate::launcher_ui::Palette::dark();
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let main_config = home.join(".config/obs-studio");
        let flatpak_config = home.join(".var/app/com.obsproject.Studio/config/obs-studio");
        let candidates = craft_projects::obs_data_candidates(&home);
        egui::Frame::group(ui.style()).fill(palette.sunken).stroke(egui::Stroke::new(1.0_f32, palette.line_strong)).corner_radius(10.0).inner_margin(15.0).show(ui, |ui| {
            ui.label(egui::RichText::new("Данные оригинального OBS Studio (вне Craft Projects и «Моих файлов и проектов»)").size(14.0).strong().color(palette.warning));
            ui.add_space(6.0);
            ui.add(egui::Label::new(egui::RichText::new(format!("Официальный OBS Studio в нашем каталоге ставится из Flatpak Flathub `com.obsproject.Studio` (не из Craft Projects). У обычного пакета OBS на Linux настройки лежат в {config}/obs-studio (проверено по коду upstream OBS 33.0.3: libobs/util/platform-nix.c использует $XDG_CONFIG_HOME или ~/.config через os_get_config_path, а frontend/OBSApp.cpp запрашивает каталоги «obs-studio/basic», «obs-studio/basic/profiles», «obs-studio/basic/scenes» и файлы «obs-studio/global.ini», «obs-studio/user.ini»).", config = home.join(".config").display())).size(11.8).color(palette.muted)).wrap());
            ui.add_space(5.0);
            ui.add(egui::Label::new(egui::RichText::new("Профили (параметры кодирования и вывода) лежат в `basic/profiles`, коллекции сцен — в `basic/scenes` (`.json`), общие настройки — в `global.ini` и `user.ini` (и отдельные профили пользователя). Для Flatpak (`com.obsproject.Studio`) HOME песочницы находится в `~/.var/app/com.obsproject.Studio`, поэтому там пути повторяются под `config/obs-studio`.").size(11.8).color(palette.muted)).wrap());
            ui.add_space(8.0);
            for path in &candidates {
                let exists = path.is_dir();
                let is_main = path == &main_config || path == &flatpak_config;
                let label = if is_main { "каталог профилей, коллекций сцен, global.ini и настроек OBS" } else if path.file_name().and_then(|s| s.to_str()) == Some("profiles") { "профили OBS (basic/profiles)" } else { "коллекции сцен OBS (basic/scenes)" };
                ui.horizontal_wrapped(|ui| {
                    let badge = if exists { "Существует" } else { "Не найдено" };
                    let badge_color = if exists { palette.success } else { palette.muted };
                    ui.label(egui::RichText::new(badge).size(11.0).strong().color(badge_color));
                    ui.label(egui::RichText::new(format!("— {} · {}", path.display(), label)).size(11.2).monospace().color(palette.muted));
                    if ui.add_enabled(exists, egui::Button::new("Открыть в файловом менеджере").small()).clicked() {
                        let _ = self.enqueue_job(Job::OpenPath(path.clone()));
                    }
                });
            }
            ui.add_space(8.0);
            ui.add(egui::Label::new(egui::RichText::new("Hub ТОЛЬКО проверяет существование этих путей (`is_dir()`) и показывает их на экране, чтобы вы видели, где живёт ваш оригинальный OBS. Hub НИЧЕГО не перемещает, не копирует, не переименовывает и не импортирует оттуда в Craft Projects или «Мои файлы и проекты». Установка или запуск OBS из Flatpak использует штатные механизмы Flatpak (`flatpak install` и `flatpak run com.obsproject.Studio`), которые сами хранят свои данные в стандартном каталоге данных Flatpak.").size(11.5).color(palette.warning)).wrap());
        });
    }
}
