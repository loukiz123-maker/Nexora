use super::{theme, ProjectsTab};
use crate::{
    craft_projects, human_size, installation_status_label, is_archived_catalog_app,
    is_managed_hub_binary, relative_time, workspace_roots, Job, WorkspaceItem,
};

use eframe::egui;
use std::path::{Path, PathBuf};

pub(crate) fn show(nexora: &mut crate::Nexora, ui: &mut egui::Ui) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 0.0);
        if theme::tab_button(
            ui,
            "Мои файлы и проекты",
            nexora.projects_tab == ProjectsTab::Files,
            196.0,
        )
        .clicked()
        {
            nexora.projects_tab = ProjectsTab::Files;
        }
        if theme::tab_button(
            ui,
            "Craft Projects",
            nexora.projects_tab == ProjectsTab::Craft,
            144.0,
        )
        .clicked()
        {
            nexora.projects_tab = ProjectsTab::Craft;
        }
        if theme::tab_button(
            ui,
            "Папки Nexora",
            nexora.projects_tab == ProjectsTab::Folders,
            140.0,
        )
        .clicked()
        {
            nexora.projects_tab = ProjectsTab::Folders;
        }
    });
    ui.add_space(10.0);

    match nexora.projects_tab {
        ProjectsTab::Files => nexora.workspace_page(ui),
        ProjectsTab::Craft => nexora.craft_projects_page(ui),
        ProjectsTab::Folders => nexora.architecture_page(ui),
    }
}

impl crate::Nexora {
    pub(crate) fn workspace_card(&mut self, ui: &mut egui::Ui, item: WorkspaceItem) {
        let palette = crate::launcher_ui::Palette::dark();
        let studio = self
            .settings
            .apps
            .iter()
            .find(|app| app.name == "NexoraStudio")
            .cloned();
        let title = item
            .path
            .file_name()
            .and_then(|name| name.to_str())
            .unwrap_or("Файл")
            .to_string();
        egui::Frame::group(ui.style())
            .fill(palette.sunken)
            .stroke(egui::Stroke::new(1.0_f32, palette.line))
            .corner_radius(10.0)
            .inner_margin(13.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    let glyph = if item.kind == "Аудиозапись" {
                        egui_phosphor::regular::WAVEFORM
                    } else if item.kind == "Запись экрана" {
                        egui_phosphor::regular::VIDEO_CAMERA
                    } else {
                        egui_phosphor::regular::FOLDER_OPEN
                    };
                    ui.label(egui::RichText::new(glyph).size(24.0).color(palette.accent));
                    ui.vertical(|ui| {
                        ui.label(egui::RichText::new(title).strong().color(palette.ink));
                        ui.label(
                            egui::RichText::new(format!(
                                "{} · {} · {}",
                                item.kind,
                                human_size(item.size),
                                relative_time(item.modified)
                            ))
                            .small()
                            .color(palette.muted),
                        );
                    });
                });
                ui.add_space(5.0);
                ui.label(
                    egui::RichText::new(item.path.display().to_string())
                        .small()
                        .color(palette.accent),
                );
                ui.add_space(9.0);
                ui.horizontal_wrapped(|ui| {
                    let studio_managed = studio
                        .as_ref()
                        .is_some_and(|app| is_managed_hub_binary(app, &self.paths));
                    if ui
                        .add_enabled(
                            studio_managed,
                            egui::Button::new(format!(
                                "{} Открыть в NexoraStudio (Bin/)",
                                egui_phosphor::regular::FILM_REEL
                            )),
                        )
                        .clicked()
                    {
                        if let Some(app) = studio.clone() {
                            let _ = self.enqueue_job(Job::LaunchFile(app, item.path.clone()));
                        }
                    }
                    if ui
                        .button(format!(
                            "{} Показать в папке",
                            egui_phosphor::regular::FOLDER_OPEN
                        ))
                        .clicked()
                    {
                        let parent = if item.path.is_dir() {
                            item.path.clone()
                        } else {
                            item.path.parent().unwrap_or(Path::new(".")).to_path_buf()
                        };
                        let _ = self.enqueue_job(Job::OpenPath(parent));
                    }
                });
            });
    }

    pub(crate) fn workspace_page(&mut self, ui: &mut egui::Ui) {
        let palette = crate::launcher_ui::Palette::dark();
        ui.add_space(10.0);
        let mut refresh = false;
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new("МОИ ФАЙЛЫ И ПРОЕКТЫ")
                    .strong()
                    .size(13.0)
                    .color(palette.muted),
            );
            refresh = ui
                .button(format!(
                    "{} Обновить список",
                    egui_phosphor::regular::ARROW_CLOCKWISE
                ))
                .clicked();
        });
        ui.label(egui::RichText::new("Это папки Nexora для проектов монтажа/медиа и записей экрана и звука — НЕ Craft Projects и НЕ данные OBS.").small().color(palette.muted));
        ui.add_space(6.0);
        let roots = workspace_roots(&self.paths);
        for root in &roots {
            let exists = if root.is_dir() {
                "существует"
            } else {
                "не создана"
            };
            ui.label(
                egui::RichText::new(format!("• {} ({})", root.display(), exists))
                    .small()
                    .monospace()
                    .color(palette.accent),
            );
        }
        ui.add(egui::Label::new(egui::RichText::new("В Projects/ сканируются папки проектов и медиа-форматы проектов (mp4, mov, mkv, wav, mlt, kdenlive и т.п.), а не документы. Документы и презентации WordCraft / PdfCraft / GridCraft / DeckCraft находятся в отдельной зоне — откройте вкладку «Craft Projects». Папки OBS Studio указаны в «Папках Nexora».").size(11.5).color(palette.muted)).wrap());
        if ui.button("Перейти на вкладку «Craft Projects»").clicked() {
            self.page = crate::ui::Tab::Projects;
            self.projects_tab = crate::ui::ProjectsTab::Craft;
        }
        ui.add_space(10.0);
        if (refresh || !self.workspace_scanned) && !self.workspace_loading {
            if self.enqueue_job(Job::ScanWorkspace) {
                self.workspace_loading = true;
            }
        }
        if refresh {
            self.notice = "Обновление списка файлов в Projects и Media…".into();
        }
        let mut items = self.workspace_cache.clone();
        if !self.search.trim().is_empty() {
            let query = self.search.to_lowercase();
            items.retain(|item| {
                item.path
                    .to_string_lossy()
                    .to_lowercase()
                    .contains(query.as_str())
            });
        }
        if items.is_empty() {
            let message = if self.workspace_loading {
                "Сканирование реальных папок Projects и Media…".into()
            } else {
                format!("Проектов и записей в папках выше пока нет. Hub показывает только реальные существующие файлы и не создаёт демо-файлы.")
            };
            ui.label(egui::RichText::new(message).color(palette.muted));
        }
        let columns = if ui.available_width() >= 680.0 { 2 } else { 1 };
        crate::ui::theme::left_grid(ui, &items, columns, 16.0, 16.0, |cell_ui, item| {
            self.workspace_card(cell_ui, item.clone());
        });
    }

    pub(crate) fn architecture_page(&mut self, ui: &mut egui::Ui) {
        let palette = crate::launcher_ui::Palette::dark();
        ui.add_space(16.0);
        ui.label(
            egui::RichText::new("АРХИТЕКТУРА NEXORA")
                .size(13.0)
                .strong()
                .color(palette.muted),
        );
        ui.add_space(12.0);
        let entries = [("Apps", &self.paths.apps, "Клоны исходников (Git) тех сборок Hub, которые ставятся из исходного кода (не папка и не профиль самих программ)"), ("Bin", &self.paths.bin, "Управляемые бинарники Hub — только программы, которые Hub собрал или поставил сюда сам (сюда НЕ кладутся бинарники из ~/.local/bin)"), ("Projects", &self.paths.projects, "Рабочие папки проектов монтажа/медиа Nexora. Это НЕ Craft Projects и НЕ данные OBS!"), ("Media", &self.paths.media, "Записи экрана (Recordings) и звука (Audio) программ Nexora — не документы Craft и не конфиги OBS"), ("Config", &self.paths.config, "Реестр карточек (apps.json), настройки Hub и список дополнительных папок Craft (craft-folders.json)"), ("Logs", &self.paths.logs, "Журналы сборок и установок Hub")];
        for (name, path, explanation) in entries {
            egui::Frame::group(ui.style())
                .fill(palette.sunken)
                .stroke(egui::Stroke::new(1.0_f32, palette.line))
                .corner_radius(9.0)
                .inner_margin(14.0)
                .show(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(egui_phosphor::regular::FOLDER_OPEN)
                                .size(21.0)
                                .color(palette.accent),
                        );
                        ui.vertical(|ui| {
                            ui.label(egui::RichText::new(name).strong());
                            ui.label(
                                egui::RichText::new(explanation)
                                    .small()
                                    .color(palette.muted),
                            );
                            ui.label(
                                egui::RichText::new(path.display().to_string())
                                    .small()
                                    .monospace()
                                    .color(palette.accent),
                            );
                        });
                        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                            if ui.button("Открыть").clicked() {
                                let _ = self.jobs.try_send(Job::OpenPath(path.to_path_buf()));
                            }
                        });
                    });
                });
            ui.add_space(8.0);
        }
        ui.label(egui::RichText::new("Новые управляемые данные Hub хранятся в ~/.local/share/nexora. Старые папки (~/Nexora, ~/NexoraApps, ~/KadrixStudio, ~/NexoraStudio) не перемещаются и не удаляются; старые apps.json/settings.json только читаются, если новых файлов ещё нет.").small().color(palette.muted));

        ui.add_space(20.0);
        self.render_craft_zone_explainer_card(ui);

        ui.add_space(20.0);
        self.render_obs_original_data_card(ui);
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

    pub(crate) fn craft_projects_page(&mut self, ui: &mut egui::Ui) {
        let palette = crate::launcher_ui::Palette::dark();
        let craft_root = craft_projects::craft_projects_root_runtime();
        let is_fallback = dirs::document_dir().is_none();
        let registry = self.craft_registry.clone();
        ui.add_space(10.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("CRAFT PROJECTS").strong().size(14.0).color(palette.accent));
            ui.label(egui::RichText::new("WordCraft · PdfCraft · GridCraft · DeckCraft — документы, таблицы и презентации (не Projects/ и не данные OBS)").size(12.0).color(palette.muted));
        });
        ui.add_space(8.0);

        egui::Frame::group(ui.style()).fill(palette.sunken).inner_margin(14.0).corner_radius(10.0).show(ui, |ui| {
            ui.label(egui::RichText::new(format!("Корень Craft Projects: {}", craft_root.display())).size(13.0).strong().monospace().color(palette.ink));
            ui.label(egui::RichText::new("Корень папки документов Craft: <Documents>/Nexora/Craft Projects · четыре точные подпапки внутри: WordCraft, PdfCraft, GridCraft, DeckCraft. Они создаются ТОЛЬКО явной кнопкой ниже и только вместе с корнем Craft Projects (никогда в Projects/<Craft> и никогда автоматически при открытии вкладки).").size(11.8).color(palette.muted));
            ui.label(egui::RichText::new(if is_fallback { "Запасной путь (системная папка «Документы» не определена; подробности ниже)" } else { "Папка XDG «Документы» системы (`dirs::document_dir()`)" }).size(11.5).color(palette.muted));
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Создать папки Craft Projects").on_hover_text("Создаёт только корень Craft Projects и 4 подпапки (WordCraft, PdfCraft, GridCraft, DeckCraft) по этому явному нажатию").clicked() {
                    let _ = self.enqueue_job(Job::CreateCraftFolders);
                }
                if ui.button("Обновить список файлов").clicked() {
                    self.craft_loading = true;
                    if !self.enqueue_job(Job::ScanCraftProjects) { self.craft_loading = false; }
                }
                if ui.add_enabled(craft_root.is_dir(), egui::Button::new("Открыть корень Craft Projects")).clicked() {
                    let _ = self.enqueue_job(Job::OpenCraftExistingFolder(craft_root.clone()));
                }
                if ui.button("Добавить папку для программы Craft…").clicked() {
                    self.craft_add_error.clear();
                    self.craft_add_open = true;
                }
                if ui.button("Отличие от Projects, Media и OBS («Папки Nexora»)").clicked() { self.page = crate::ui::Tab::Projects; self.projects_tab = crate::ui::ProjectsTab::Folders; }
            });
        });

        ui.add_space(10.0);
        ui.add(egui::Label::new(egui::RichText::new("Папки создаются ТОЛЬКО кнопкой «Создать папки Craft Projects» выше. При открытии вкладки, запуске программ и сканировании папки НЕ создаются. Файлы не перемещаются, не копируются и не переименовываются.").size(11.8).color(palette.muted)).wrap());

        if is_fallback {
            ui.add_space(8.0);
            ui.add(egui::Label::new(egui::RichText::new("Внимание про Flatpak-доступ: у системы сейчас не определён каталог «Документы» (`dirs::document_dir()` вернул None), поэтому выбран запасной путь внутри каталога локальных данных Hub (`~/.local/share/nexora/Craft Projects`). В официальных Flatpak-манифестах WordCraft, PdfCraft, GridCraft и DeckCraft указан доступ `--filesystem=xdg-documents` (доступ к папке «Документы»), а НЕ к всему `~/.local/share` или `--filesystem=home`. Значит Flatpak-пакеты могут НЕ видеть файлы в запасной папке. Рекомендуется настроить системную папку «Документы» или добавить папку внутри Документов через кнопку «Добавить папку для программы Craft…». Hub права Flatpak сам не меняет.").size(11.6).color(palette.warning)).wrap());
        } else {
            ui.add_space(8.0);
            ui.add(egui::Label::new(egui::RichText::new("Почему путь именно здесь: у всех четырёх Flatpak-манифестов Craft (`ai.storyteller.*`, проверено по файлам `packaging/linux/flatpak/*.yml` релизов WordCraft v0.21.0, PdfCraft v0.23.2, GridCraft v0.20.0, DeckCraft v0.20.0) есть разрешение `--filesystem=xdg-documents` (Flatpak имеет доступ к стандартной папке «Документы» пользователя). Поэтому выбран путь `<Документы>/Nexora/Craft Projects`.").size(11.4).color(palette.success)).wrap());
        }

        ui.add_space(14.0);
        ui.label(
            egui::RichText::new("Четыре подпапки Craft Projects (реальное состояние на диске):")
                .strong()
                .size(13.0),
        );
        ui.add_space(6.0);
        for (app_name, folder) in craft_projects::craft_subfolders(&craft_root) {
            egui::Frame::group(ui.style())
                .fill(palette.sunken)
                .corner_radius(8.0)
                .inner_margin(11.0)
                .show(ui, |ui| {
                    ui.horizontal_wrapped(|ui| {
                        let exists = folder.is_dir();
                        let badge = if exists {
                            "Существует"
                        } else {
                            "Ещё не создана"
                        };
                        let color = if exists {
                            palette.success
                        } else {
                            palette.muted
                        };
                        ui.label(
                            egui::RichText::new(format!("{app_name} — {badge}"))
                                .strong()
                                .color(color),
                        );
                        ui.label(
                            egui::RichText::new(folder.display().to_string())
                                .monospace()
                                .size(11.5)
                                .color(palette.accent),
                        );
                    });
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(craft_projects::craft_format_summary(&app_name))
                                .size(11.2)
                                .color(palette.muted),
                        )
                        .wrap(),
                    );
                    ui.horizontal_wrapped(|ui| {
                        if ui.button(format!("Открыть папку {app_name}")).clicked() {
                            let _ = self.enqueue_job(Job::OpenCraftExistingFolder(folder.clone()));
                        }
                        if ui
                            .button(format!("Добавить другую папку для {app_name}…"))
                            .clicked()
                        {
                            self.craft_add_app = app_name.clone();
                            self.craft_add_path.clear();
                            self.craft_add_error.clear();
                            self.craft_add_open = true;
                        }
                        if let Some(craft_app_entry) = self
                            .settings
                            .apps
                            .iter()
                            .find(|a| a.name == app_name && !is_archived_catalog_app(a))
                            .cloned()
                        {
                            if ui
                                .button(format!("Карточка {app_name} (проверенный источник)"))
                                .clicked()
                            {
                                let status = self
                                    .states
                                    .get(&app_name)
                                    .map(|s| installation_status_label(&craft_app_entry, s.origin))
                                    .unwrap_or("Не установлено");
                                self.notice = format!(
                                    "{}: {} · Источник: {}",
                                    craft_app_entry.name, status, craft_app_entry.repo
                                );
                                self.search = app_name.clone();
                                self.page = crate::ui::Tab::Apps;
                                self.apps_filter = crate::ui::AppsFilter::All;
                            }
                        }
                    });
                });
            ui.add_space(6.0);
        }

        ui.add_space(10.0);
        egui::CollapsingHeader::new("Как файл связан с программой Craft: только по папке (Craft Projects или ваша явно выбранная папка)")
            .id_salt("craft_linking_rules")
            .default_open(true)
            .show(ui, |ui| {
                ui.add(egui::Label::new(egui::RichText::new("Строгие правила без fallback по расширению: (1) файл строго ВНУТРИ одной из 4 подпапок <Documents>/Nexora/Craft Projects/{WordCraft, PdfCraft, GridCraft, DeckCraft} — принадлежит этой программе независимо от расширения (сама подпапка, сам корень Craft Projects и любой файл прямо в корне, например `craft_root/Отчёт.DOCX`, НЕ привязываются); (2) иначе файл строго ВНУТРИ папки, которую вы сами явно добавили для этой программы ниже в реестре (при вложенных папках побеждает самая вложенная — deepest wins; при равной глубине побеждает порядок WordCraft, PdfCraft, GridCraft, DeckCraft) — принадлежит этой программе.").size(12.0)).wrap());
                ui.add(egui::Label::new(egui::RichText::new("Вне этих папок расширение НИКОГДА не привязывает файл: `.csv`, `.odt`, `.docx`, `.pdf`, `.PPTX` (и верхний регистр), `.deckcraft` и любые другие расширения в ~/Downloads или произвольной папке НЕ создают связь с программой и возвращают «не привязан». Слова wordcraft, pdf, deck в имени файла также ничего не привязывают.").size(11.5).color(palette.warning)).wrap());
                ui.add(egui::Label::new(egui::RichText::new(format!("Справочно — форматы диалога Open самих программ (это НЕ правило привязки): WordCraft (Open v0.21.0, {} расширений): {}.", craft_projects::craft_extensions("WordCraft").len(), craft_projects::craft_extensions("WordCraft").join(", "))).size(11.3).color(palette.muted)).wrap());
                ui.add(egui::Label::new(egui::RichText::new(format!("Справочно о форматах: GridCraft — {}; PdfCraft — только PDF (.pdf, формата `.pdfcraft` не существует); DeckCraft — нативный `.deckcraft` (application/x-deckcraft) и форматы PowerPoint ({}). Hub никогда не перемещает, не переименовывает, не копирует и не удаляет ваши файлы.", craft_projects::craft_extensions("GridCraft").join(", "), craft_projects::craft_extensions("DeckCraft").join(", "))).size(11.3).color(palette.muted)).wrap());
            });

        ui.add_space(10.0);
        ui.label(
            egui::RichText::new(format!(
                "Дополнительные папки, добавленные вами ({})",
                registry.folders.values().map(Vec::len).sum::<usize>()
            ))
            .strong()
            .size(13.0),
        );
        ui.add(egui::Label::new(egui::RichText::new(format!("Сохраняются только в файле {} (без изменения карточек каталога). Папки при добавлении не создаются, удаление записи из списка НЕ удаляет папку с диска.", craft_projects::craft_registry_file(&self.paths.config).display())).size(11.2).color(palette.muted)).wrap());
        ui.add_space(4.0);
        let mut any_registered = false;
        for app_name in craft_projects::CRAFT_APP_NAMES {
            let list = registry.list_for(app_name).to_vec();
            for folder in list {
                any_registered = true;
                ui.horizontal_wrapped(|ui| {
                    let dir_state = if folder.is_dir() {
                        "папка существует"
                    } else {
                        "папки сейчас нет на диске"
                    };
                    ui.label(
                        egui::RichText::new(format!(
                            "{app_name}: {} ({})",
                            folder.display(),
                            dir_state
                        ))
                        .size(11.8)
                        .color(palette.muted),
                    );
                    if ui.button("Открыть папку").clicked() {
                        let _ = self.enqueue_job(Job::OpenCraftExistingFolder(folder.clone()));
                    }
                    if ui.button("Убрать из списка (не удаляя с диска)").clicked()
                    {
                        let _ = self.enqueue_job(Job::UnregisterCraftFolder(
                            app_name.to_string(),
                            folder.clone(),
                        ));
                    }
                });
            }
        }
        if !any_registered {
            ui.add(egui::Label::new(egui::RichText::new("Вы пока не добавляли дополнительных папок. Если ваши документы лежат в другом месте (например в `~/Документы/Работа`), добавьте эту папку сюда — файлы останутся на месте.").size(11.5).color(palette.muted)).wrap());
        }

        ui.add_space(16.0);
        if !self.craft_scanned && !self.craft_loading {
            self.craft_loading = true;
            if !self.enqueue_job(Job::ScanCraftProjects) {
                self.craft_loading = false;
            }
        }
        ui.horizontal(|ui| {
            ui.label(
                egui::RichText::new(format!("Реальные файлы ({})", self.craft_files.len()))
                    .strong()
                    .size(13.0),
            );
            if self.craft_loading {
                ui.label(
                    egui::RichText::new("сканирование…")
                        .small()
                        .color(palette.muted),
                );
            }
        });
        let mut files = self.craft_files.clone();
        if !self.search.trim().is_empty() {
            let q = self.search.to_lowercase();
            files.retain(|item| item.path.to_string_lossy().to_lowercase().contains(&q));
        }
        if files.is_empty() {
            ui.add_space(6.0);
            ui.label(egui::RichText::new("Файлов не найдено — папки и файлы НЕ создаются автоматически, демо-файлов на странице нет.").size(12.5).color(palette.muted));
            ui.add(egui::Label::new(egui::RichText::new(format!("Проверены только существующие папки: {} (и 4 подпапки WordCraft, PdfCraft, GridCraft, DeckCraft внутри него), плюс папки, которые вы сами зарегистрировали выше. Остальные ваши диски и папки домашнего каталога не сканируются.", craft_root.display())).size(11.5).color(palette.muted)).wrap());
            ui.horizontal_wrapped(|ui| {
                if ui.button("Создать папки Craft Projects").clicked() {
                    if self.enqueue_job(Job::CreateCraftFolders) {
                        self.notice = "Создаются папки Craft Projects по вашему запросу…".into();
                    }
                }
                if ui
                    .button("Добавить существующую папку с документами…")
                    .clicked()
                {
                    self.craft_add_error.clear();
                    self.craft_add_open = true;
                }
            });
        } else {
            ui.add_space(6.0);
            for item in files {
                egui::Frame::group(ui.style())
                    .fill(palette.sunken)
                    .corner_radius(8.0)
                    .inner_margin(11.0)
                    .show(ui, |ui| {
                        ui.horizontal_wrapped(|ui| {
                            ui.label(
                                egui::RichText::new(item.app_name)
                                    .strong()
                                    .size(11.5)
                                    .color(palette.accent),
                            );
                            let name = item
                                .path
                                .file_name()
                                .and_then(|s| s.to_str())
                                .unwrap_or("(файл)");
                            ui.label(
                                egui::RichText::new(name)
                                    .strong()
                                    .size(12.5)
                                    .color(palette.ink),
                            );
                            ui.label(
                                egui::RichText::new(format!(
                                    "{} · {}",
                                    human_size(item.size),
                                    relative_time(item.modified)
                                ))
                                .size(11.0)
                                .color(palette.muted),
                            );
                        });
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(item.path.display().to_string())
                                    .size(11.2)
                                    .monospace()
                                    .color(palette.accent),
                            )
                            .wrap(),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!(
                                    "Обнаружен при просмотре папки: {}",
                                    item.origin_note
                                ))
                                .size(10.8)
                                .color(palette.muted),
                            )
                            .wrap(),
                        );
                        ui.horizontal_wrapped(|ui| {
                            if ui.button("Открыть файл в программе по умолчанию").clicked()
                            {
                                let _ = self.enqueue_job(Job::OpenCraftFile(item.path.clone()));
                            }
                            if let Some(parent) = item.path.parent().map(Path::to_path_buf) {
                                if ui.button("Открыть папку файла").clicked() {
                                    let _ = self.enqueue_job(Job::OpenCraftExistingFolder(parent));
                                }
                            }
                        });
                    });
                ui.add_space(6.0);
            }
        }
    }

    pub(crate) fn craft_add_dialog(&mut self, ctx: &egui::Context) {
        let palette = crate::launcher_ui::Palette::dark();
        let mut open = self.craft_add_open;
        egui::Window::new("Добавить папку с документами для программы Craft").open(&mut open).collapsible(false).resizable(true).default_width(520.0).show(ctx, |ui| {
            ui.label(egui::RichText::new("Выберите одну из четырёх программ Craft Projects:").strong().size(12.0));
            ui.horizontal_wrapped(|ui| {
                for name in craft_projects::CRAFT_APP_NAMES {
                    ui.selectable_value(&mut self.craft_add_app, name.to_string(), name);
                }
            });
            ui.add_space(8.0);
            ui.label(format!("Полный (абсолютный) путь к папке с файлами «{}»:", self.craft_add_app));
            ui.add(egui::TextEdit::singleline(&mut self.craft_add_path).hint_text("/home/имя/Documents/Мои документы").desired_width(f32::INFINITY));
            ui.add(egui::Label::new(egui::RichText::new("Папка НЕ создаётся, существующие файлы НЕ перемещаются и НЕ копируются — Hub только запомнит этот путь в своём файле списка папок (`craft-folders.json`) и будет показывать реальные файлы из этой папки на вкладке Craft Projects.").small().color(palette.muted)).wrap());
            if !self.craft_add_error.is_empty() {
                ui.add_space(6.0);
                ui.label(egui::RichText::new(&self.craft_add_error).color(palette.danger));
            }
            ui.add_space(10.0);
            ui.horizontal(|ui| {
                if ui.button("Добавить папку").clicked() {
                    let trimmed = self.craft_add_path.trim().to_string();
                    if trimmed.is_empty() {
                        self.craft_add_error = "Введите путь к папке.".into();
                    } else if !Path::new(&trimmed).is_absolute() {
                        self.craft_add_error = format!("Укажите абсолютный путь (начинается с `/`), а не относительный: {trimmed}");
                    } else if trimmed.split(std::path::MAIN_SEPARATOR).any(|seg| seg == ".." || seg == ".") {
                        self.craft_add_error = "Укажите путь без сегментов «.» и «..» — путь сохраняется строго таким, какой вы указали, без подмены на соседнюю папку.".into();
                    } else if self.craft_add_app.is_empty() || !craft_projects::is_craft_app_name(&self.craft_add_app) {
                        self.craft_add_error = "Выберите одно из четырёх приложений Craft.".into();
                    } else if self.enqueue_job(Job::RegisterCraftFolder(self.craft_add_app.clone(), PathBuf::from(trimmed))) {
                        self.craft_add_open = false;
                    } else {
                        self.craft_add_error = self.notice.clone();
                    }
                }
                if ui.button("Отмена").clicked() { self.craft_add_open = false; }
            });
        });
        if !open {
            self.craft_add_open = false;
        }
    }
}
