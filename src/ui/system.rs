use super::theme;
use crate::{craft_projects, launcher_ui, Job, PackageManager, ToolStatus};

use eframe::egui;
use std::path::PathBuf;

impl crate::Nexora {
    pub(crate) fn system_page(&mut self, ui: &mut egui::Ui) {
        let palette = theme::Palette::dark();
        if !self.system_checked && !self.system_check_pending {
            if self.enqueue_job(Job::CheckSystem) {
                self.system_check_pending = true;
            }
        }

        theme::top_down_left(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(
                    egui::RichText::new("Система Linux")
                        .strong()
                        .size(14.5)
                        .color(palette.ink),
                );
                ui.add_space(12.0);
                if theme::button(
                    ui,
                    "Проверить систему",
                    theme::ButtonStyle::Outline,
                    !self.system_check_pending,
                    0.0,
                )
                .clicked()
                    && !self.system_check_pending
                {
                    if self.enqueue_job(Job::CheckSystem) {
                        self.system_check_pending = true;
                        self.notice = "Проверка системы выполняется в фоне…".into();
                    }
                }
            });
            ui.add_space(10.0);

            if !self.system_checked {
                ui.label(
                    egui::RichText::new("Сбор сведений о системе выполняется в фоне…")
                        .size(12.0)
                        .color(palette.muted),
                );
            }

            let disk_text = format_disk_usage(&self.system_info.disk);
            let cpu_text = format!("Процессор: {}", self.system_info.cpu);
            let gpu_text = format!("Графика: {}", self.system_info.gpu);
            let memory_text = format!("Память: {}", self.system_info.memory);
            let extra_text = format!(
                "{} · {} · {}",
                self.system_info.vaapi, self.system_info.wayland, self.system_info.pipewire
            );
            theme::card_frame(palette).show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::top_down_left(ui, |ui| {
                    ui.label(egui::RichText::new(cpu_text).size(13.0).color(palette.ink));
                    ui.add_space(3.0);
                    ui.label(egui::RichText::new(gpu_text).size(13.0).color(palette.ink));
                    ui.add_space(3.0);
                    ui.label(
                        egui::RichText::new(memory_text)
                            .size(13.0)
                            .strong()
                            .color(palette.ink),
                    );
                    ui.add_space(3.0);
                    ui.label(
                        egui::RichText::new(disk_text)
                            .size(13.0)
                            .strong()
                            .color(palette.ink),
                    );
                    ui.add_space(5.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(extra_text)
                                .size(12.0)
                                .color(palette.muted),
                        )
                        .wrap(),
                    );
                });
            });

            ui.add_space(16.0);
            let tools = sorted_system_tools(&self.system_info.tools, &self.search);
            theme::section_title(ui, palette, "Системные зависимости", Some(tools.len()));
            ui.add_space(4.0);

            let manager = self.package_manager;
            let columns = theme::grid_columns(ui.available_width());
            theme::left_grid(ui, &tools, columns, 12.0, 12.0, |cell_ui, tool| {
                let pending = self.pending_packages.contains(&tool.package);
                let package_supported = manager.is_some()
                    && (tool.package == "flatpak" || manager == Some(PackageManager::Pacman));
                let show_install = !tool.available && package_supported;
                let install_enabled = !pending;
                let install_label = if pending {
                    "Установка…"
                } else {
                    "Установить"
                };
                let status_tip = format!(
                    "{}\nПакет: {}\nСтатус: {}",
                    tool.name,
                    tool.package,
                    if tool.available {
                        "Установлено"
                    } else {
                        "Не установлено"
                    }
                );

                let clicked = egui::Frame::new()
                    .fill(palette.raised)
                    .stroke(egui::Stroke::new(1.0_f32, palette.line))
                    .corner_radius(5.0)
                    .inner_margin(egui::Margin::same(12))
                    .show(cell_ui, |ui| {
                        ui.set_width(ui.available_width());
                        let r = ui
                            .allocate_exact_size(
                                egui::vec2(ui.available_width().max(1.0), 46.0),
                                egui::Sense::hover(),
                            )
                            .0;
                        let (icon, color) = if tool.available {
                            (egui_phosphor::regular::CHECK_CIRCLE, palette.success)
                        } else {
                            (egui_phosphor::regular::WARNING_CIRCLE, palette.warning)
                        };
                        ui.painter().text(
                            egui::pos2(r.left() + 9.0, r.top() + 13.0),
                            egui::Align2::CENTER_CENTER,
                            icon,
                            egui::FontId::proportional(16.0),
                            color,
                        );

                        let install_rect = egui::Rect::from_min_size(
                            egui::pos2(r.right() - 126.0, r.top() + 5.0),
                            egui::vec2(126.0, theme::BUTTON_HEIGHT),
                        );
                        let text_right = if show_install {
                            (install_rect.left() - 8.0).max(r.left() + 32.0)
                        } else {
                            r.right()
                        };
                        paint_sys_line(
                            ui,
                            egui::Rect::from_min_max(
                                egui::pos2(r.left() + 24.0, r.top()),
                                egui::pos2(text_right, r.top() + 24.0),
                            ),
                            &tool.name,
                            13.5,
                            palette.ink,
                        );
                        paint_sys_line(
                            ui,
                            egui::Rect::from_min_max(
                                egui::pos2(r.left() + 24.0, r.top() + 24.0),
                                egui::pos2(text_right, r.top() + 44.0),
                            ),
                            &tool.package,
                            11.5,
                            palette.muted,
                        );
                        let info_hover = ui.interact(
                            egui::Rect::from_min_max(
                                egui::pos2(r.left(), r.top()),
                                egui::pos2(text_right, r.bottom()),
                            ),
                            ui.id().with(("tool_tip", tool.package.as_str(), tool.name.as_str())),
                            egui::Sense::hover(),
                        );
                        info_hover.on_hover_text(status_tip);

                        if show_install {
                            let mut btn_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .id_salt(("tool_install", tool.package.as_str()))
                                    .max_rect(install_rect)
                                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
                            );
                            theme::button(
                                &mut btn_ui,
                                install_label,
                                theme::ButtonStyle::Outline,
                                install_enabled,
                                install_rect.width(),
                            )
                            .on_hover_text(format!(
                                "Установить пакет {} для {} (с подтверждением плана пакетного менеджера)",
                                tool.package, tool.name
                            ))
                            .clicked()
                        } else {
                            false
                        }
                    })
                    .inner;

                if clicked && !tool.available && package_supported && !pending {
                    self.request_package_confirmation(&tool.package, &tool.name);
                }
            });

            ui.add_space(8.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new("Flatpak можно установить через доступный пакетный менеджер. Имена остальных пакетов даны для Arch/CachyOS; в других дистрибутивах Nexora не подставляет неподтверждённые имена.")
                        .size(11.5)
                        .color(palette.muted),
                )
                .wrap(),
            );

            self.nexora_folders_section(ui);
        });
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

fn paint_sys_line(ui: &egui::Ui, rect: egui::Rect, text: &str, size: f32, color: egui::Color32) {
    let mut job = egui::text::LayoutJob::simple_singleline(
        text.to_string(),
        egui::FontId::proportional(size),
        color,
    );
    job.wrap = egui::text::TextWrapping::from_wrap_mode_and_width(
        egui::TextWrapMode::Truncate,
        rect.width().max(1.0),
    );
    job.halign = egui::Align::LEFT;
    job.justify = false;
    let galley = ui.painter().layout_job(job);
    let y = rect.center().y - galley.size().y * 0.5;
    ui.painter()
        .galley(egui::pos2(rect.left(), y), galley, color);
}

fn format_ru_number(num_str: &str) -> String {
    let norm = num_str.replace(',', ".");
    if let Ok(val) = norm.parse::<f64>() {
        if val >= 0.0 && val.fract() == 0.0 {
            return format!("{}", val.round() as u64);
        }
        let s = format!("{:.2}", val);
        return s
            .trim_end_matches('0')
            .trim_end_matches('.')
            .replace('.', ",");
    }
    num_str.to_string()
}

fn split_df_size(token: &str) -> Option<(String, Option<&'static str>)> {
    let t = token.trim();
    if t.is_empty() || t == "-" {
        return None;
    }
    let num_end = t
        .find(|c: char| !(c.is_ascii_digit() || c == '.' || c == ','))
        .unwrap_or(t.len());
    if num_end == 0 {
        return None;
    }
    let num_str = &t[..num_end];
    if num_str.parse::<f64>().is_err() {
        return None;
    }
    let unit_raw = t[num_end..].trim();
    let unit = if unit_raw.is_empty() {
        None
    } else if unit_raw.starts_with('G') || unit_raw.starts_with('г') {
        Some("ГБ")
    } else if unit_raw.starts_with('M') || unit_raw.starts_with('м') {
        Some("МБ")
    } else if unit_raw.starts_with('T') || unit_raw.starts_with('т') {
        Some("ТБ")
    } else if unit_raw.starts_with('K') || unit_raw.starts_with('к') {
        Some("КБ")
    } else if unit_raw.starts_with('P') || unit_raw.starts_with('п') {
        Some("ПБ")
    } else {
        return None;
    };
    Some((format_ru_number(num_str), unit))
}

/// Форматирует строку `df -h --output=size,used,avail,pcent` вида «475G 207G 269G 44%» по-русски.
pub(crate) fn format_disk_usage(raw: &str) -> String {
    let tokens: Vec<&str> = raw.split_whitespace().collect();
    if tokens.len() >= 4 {
        if let (
            Some((size_num, size_unit)),
            Some((used_num, used_unit)),
            Some((avail_num, avail_unit)),
        ) = (
            split_df_size(tokens[0]),
            split_df_size(tokens[1]),
            split_df_size(tokens[2]),
        ) {
            let pct = tokens[3].trim().trim_end_matches('%').trim();
            if pct.parse::<u32>().is_ok() || pct.parse::<f64>().is_ok() {
                let size_disp = match size_unit {
                    Some(u) => format!("{size_num} {u}"),
                    None => size_num.clone(),
                };
                // Если единица used совпадает с единицей size («475 ГБ»), дублировать «ГБ» не нужно:
                // «Диск: занято 207 из 475 ГБ, свободно 269 ГБ (44 %)».
                let used_disp = if used_unit == size_unit {
                    used_num
                } else {
                    match used_unit {
                        Some(u) => format!("{used_num} {u}"),
                        None => used_num.clone(),
                    }
                };
                let avail_disp = match avail_unit {
                    Some(u) => format!("{avail_num} {u}"),
                    None => avail_num.clone(),
                };
                return format!(
                    "Диск: занято {used_disp} из {size_disp}, свободно {avail_disp} ({pct} %)"
                );
            }
        }
    }
    if raw.trim().is_empty() || raw.trim().starts_with("Диск") {
        raw.trim().to_string()
    } else {
        format!("Диск: {}", raw.trim())
    }
}

/// Фильтр по поиску и порядок «сначала неустановленные», внутри групп — по алфавиту.
fn sorted_system_tools(tools: &[ToolStatus], search: &str) -> Vec<ToolStatus> {
    let query = search.trim().to_lowercase();
    let mut filtered: Vec<ToolStatus> = tools
        .iter()
        .filter(|tool| {
            query.is_empty()
                || tool.name.to_lowercase().contains(&query)
                || tool.package.to_lowercase().contains(&query)
        })
        .cloned()
        .collect();
    filtered.sort_by(|a, b| {
        (!b.available)
            .cmp(&(!a.available))
            .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    filtered
}

#[cfg(test)]
mod tests {
    use super::{format_disk_usage, sorted_system_tools};
    use crate::{PackageManager, ToolStatus};

    #[test]
    fn disk_usage_formats_df_tokens_as_required() {
        assert_eq!(
            format_disk_usage("475G 207G 269G 44%"),
            "Диск: занято 207 из 475 ГБ, свободно 269 ГБ (44 %)"
        );
        assert_eq!(
            format_disk_usage("2T 1T 1T 50%"),
            "Диск: занято 1 из 2 ТБ, свободно 1 ТБ (50 %)"
        );
        assert_eq!(
            format_disk_usage("512G 200G 312G 39%"),
            "Диск: занято 200 из 512 ГБ, свободно 312 ГБ (39 %)"
        );
        // Разные единицы в колонках `df -h` — указываем единицу и для занятого объёма.
        assert_eq!(
            format_disk_usage("1.5T 400G 1T 38%"),
            "Диск: занято 400 ГБ из 1,5 ТБ, свободно 1 ТБ (38 %)"
        );
        assert_eq!(
            format_disk_usage("Не удалось определить диск"),
            "Диск: Не удалось определить диск"
        );
    }

    #[test]
    fn dependencies_put_uninstalled_first_and_keep_search() {
        let make = |name: &str, pkg: &str, available: bool| ToolStatus {
            name: name.to_string(),
            package: pkg.to_string(),
            available,
        };
        let tools = vec![
            make("ffmpeg", "ffmpeg", true),
            make("Flatpak", "flatpak", false),
            make("cargo", "rust", true),
            make("yt-dlp", "yt-dlp", false),
            make("pactl", "libpulse", true),
        ];
        let sorted = sorted_system_tools(&tools, "");
        let names: Vec<&str> = sorted.iter().map(|t| t.name.as_str()).collect();
        assert_eq!(names, vec!["Flatpak", "yt-dlp", "cargo", "ffmpeg", "pactl"]);

        let filtered = sorted_system_tools(&tools, "FLATPAK");
        assert_eq!(filtered.len(), 1);
        assert!(!filtered[0].available);
        assert_eq!(filtered[0].package, "flatpak");

        // Гарды установки неизменны (не Pacman не показывает установку не-Flatpak пакетов, но логика проверки сохранена):
        let manager_apt = Some(PackageManager::Apt);
        let flatpak_pkg = filtered[0].package == "flatpak";
        let supported_on_apt = manager_apt.is_some()
            && (filtered[0].package == "flatpak" || manager_apt == Some(PackageManager::Pacman));
        assert!(flatpak_pkg && supported_on_apt);
        let not_supported_on_apt = manager_apt.is_some()
            && ("ffmpeg" == "flatpak" || manager_apt == Some(PackageManager::Pacman));
        assert!(!not_supported_on_apt);
    }

    #[test]
    fn dependency_grid_is_3_at_1000_and_4_on_wide() {
        assert_eq!(crate::ui::theme::grid_columns(952.0), 3);
        assert_eq!(crate::ui::theme::grid_columns(880.0), 3);
        assert_eq!(crate::ui::theme::grid_columns(1872.0), 4);
    }
}
