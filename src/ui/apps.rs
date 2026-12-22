use super::{theme, AppsFilter, AppsSort};
use crate::app_sources::{AppSourceChoice, AppSourcePreferences};
use crate::{
    build_hub_install_confirmation, card_install_channel_plan_text, card_origin_explanation,
    card_source_plan_preview, catalog_availability, catalog_block_reason, catalog_install_enabled,
    catalog_launch_enabled, craft_projects, extract_version_from_tag, flatpak_download,
    flatpak_ref, hub_install_version_label, installation_status_label, is_archived_catalog_app,
    is_external_catalog_app, launcher_ui, official_install_guide, official_source_url,
    package_version_from_cargo_toml, paths_bin_note, programs_card_model, removable_hub_binary,
    source_branch, source_plan_display_text, system_package, tag_from_download_url, AppEntry,
    CatalogAvailability, InstallOrigin, Job,
};

use eframe::egui;
use std::{fs, path::PathBuf, sync::atomic::Ordering};

fn origin_of(nexora: &crate::Nexora, app: &AppEntry) -> InstallOrigin {
    nexora
        .states
        .get(&app.name)
        .map(|state| state.origin)
        .unwrap_or(InstallOrigin::None)
}

fn is_installed_origin(origin: InstallOrigin) -> bool {
    matches!(
        origin,
        InstallOrigin::HubManaged | InstallOrigin::Flatpak | InstallOrigin::SystemPackage
    )
}

/// Программы Hub с доступным обновлением управляемой сборки в Bin/ (не внешние копии и не Flatpak/пакеты).
pub(crate) fn updatable_apps(nexora: &crate::Nexora) -> Vec<AppEntry> {
    nexora
        .settings
        .apps
        .iter()
        .filter(|app| {
            !is_archived_catalog_app(app)
                && !is_external_catalog_app(app)
                && catalog_install_enabled(app)
                && nexora
                    .states
                    .get(&app.name)
                    .is_some_and(|state| state.update && state.origin == InstallOrigin::HubManaged)
        })
        .cloned()
        .collect()
}

pub(crate) fn show(nexora: &mut crate::Nexora, ui: &mut egui::Ui, palette: theme::Palette) {
    if let Some(selected_name) = nexora.selected_app.clone() {
        let selected = nexora
            .settings
            .apps
            .iter()
            .find(|app| app.name == selected_name && !is_archived_catalog_app(app))
            .cloned();
        match selected {
            Some(app) => {
                program_page(nexora, ui, palette, app);
                return;
            }
            None => nexora.selected_app = None,
        }
    }

    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
        let chips = [
            (AppsFilter::All, "Все", 64.0_f32),
            (AppsFilter::Installed, "Установленные", 138.0_f32),
            (AppsFilter::Updates, "Обновления", 116.0_f32),
            (AppsFilter::InDevelopment, "В разработке", 128.0_f32),
        ];
        for (filter, label, width) in chips {
            if theme::filter_chip(ui, label, nexora.apps_filter == filter, width).clicked() {
                nexora.apps_filter = filter;
            }
        }

        ui.add_space(8.0);
        let sort_text = match nexora.apps_sort {
            AppsSort::Name => "Сортировка: по названию",
            AppsSort::Status => "Сортировка: по статусу",
        };
        egui::ComboBox::from_id_salt("apps_sort_select")
            .selected_text(egui::RichText::new(sort_text).size(12.5).color(palette.ink))
            .width(206.0)
            .show_ui(ui, |ui| {
                ui.selectable_value(
                    &mut nexora.apps_sort,
                    AppsSort::Name,
                    "Сортировка: по названию",
                );
                ui.selectable_value(
                    &mut nexora.apps_sort,
                    AppsSort::Status,
                    "Сортировка: по статусу",
                );
            });

        if theme::button(
            ui,
            "Проверить обновления",
            theme::ButtonStyle::Outline,
            !nexora.update_check.running,
            0.0,
        )
        .clicked()
        {
            nexora.request_update_check(None);
        }

        let known_updates_now = updatable_apps(nexora).len();
        let update_all_tip = format!(
            "Открыть окно построчного плана «Обновить всё» с подтверждением: канал, источник, ветка, установленный SHA, целевой SHA и причина пропуска у каждой программы. Сейчас бейдж обновления уже показан у {known_updates_now} программ; план дополнительно запросит точный HEAD выбранных веток на сервере."
        );
        if theme::button_with_tooltip(
            ui,
            "Обновить всё",
            theme::ButtonStyle::Primary,
            !nexora.batch_update_plan_loading,
            0.0,
            Some(update_all_tip),
        )
        .clicked()
        {
            nexora.open_batch_update_plan();
        }

        if theme::button(ui, "Добавить", theme::ButtonStyle::Outline, true, 0.0).clicked() {
            nexora.add_dialog_open = true;
        }
    });

    if nexora.update_check.running {
        ui.add_space(8.0);
        let fraction = if nexora.update_check.total == 0 {
            0.0
        } else {
            nexora.update_check.completed as f32 / nexora.update_check.total as f32
        };
        let current = if nexora.update_check.current.is_empty() {
            "Проверка обновлений…".to_string()
        } else {
            format!("Проверяется: {}", nexora.update_check.current)
        };
        ui.add(
            egui::ProgressBar::new(fraction)
                .animate(true)
                .fill(palette.progress_fill)
                .text(format!(
                    "{current} · {}/{}",
                    nexora.update_check.completed, nexora.update_check.total
                )),
        );
    }

    ui.add_space(14.0);

    let mut visible = Vec::new();
    let mut archived = Vec::new();
    for app in nexora
        .settings
        .apps
        .iter()
        .filter(|app| nexora.filtered(app))
    {
        if is_archived_catalog_app(app) {
            archived.push(app.clone());
            continue;
        }
        let availability = catalog_availability(app);
        let origin = origin_of(nexora, app);
        let keep = match nexora.apps_filter {
            AppsFilter::All => true,
            AppsFilter::Installed => {
                availability == CatalogAvailability::Available && is_installed_origin(origin)
            }
            AppsFilter::Updates => {
                !is_external_catalog_app(app)
                    && catalog_install_enabled(app)
                    && nexora.states.get(&app.name).is_some_and(|state| {
                        state.update && state.origin == InstallOrigin::HubManaged
                    })
            }
            AppsFilter::InDevelopment => matches!(
                availability,
                CatalogAvailability::InDevelopment
                    | CatalogAvailability::Planned
                    | CatalogAvailability::BrokenUpstream
            ),
        };
        if keep {
            visible.push(app.clone());
        }
    }

    match nexora.apps_sort {
        AppsSort::Name => {
            visible.sort_by(|a, b| a.name.to_lowercase().cmp(&b.name.to_lowercase()));
        }
        AppsSort::Status => {
            let rank = |app: &AppEntry| -> u8 {
                if is_installed_origin(origin_of(nexora, app)) {
                    0
                } else if catalog_availability(app) == CatalogAvailability::Available {
                    1
                } else if catalog_availability(app) == CatalogAvailability::InDevelopment {
                    2
                } else {
                    3
                }
            };
            visible.sort_by(|a, b| {
                rank(a)
                    .cmp(&rank(b))
                    .then_with(|| a.name.to_lowercase().cmp(&b.name.to_lowercase()))
            });
        }
    }

    if visible.is_empty() {
        let (message, hint) = match nexora.apps_filter {
            AppsFilter::All if nexora.search.trim().is_empty() => (
                "В каталоге пока нет карточек",
                "Нажмите «Добавить», чтобы добавить приложение.",
            ),
            AppsFilter::Updates => (
                "Доступных обновлений нет",
                "Для проверки новых версий в источниках нажмите «Проверить обновления».",
            ),
            AppsFilter::Installed => (
                "Установленных проверенных программ пока нет",
                "Откройте фильтр «Все», чтобы посмотреть доступные программы.",
            ),
            _ => (
                "Ничего не найдено",
                "Попробуйте изменить поисковый запрос или сбросить фильтр.",
            ),
        };
        theme::card_frame(palette).show(ui, |ui| {
            ui.set_width(ui.available_width());
            theme::top_down_left(ui, |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(message)
                            .size(16.0)
                            .strong()
                            .color(palette.ink),
                    )
                    .truncate(),
                );
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(egui::RichText::new(hint).size(13.0).color(palette.muted))
                        .wrap(),
                );
                ui.add_space(12.0);
                if theme::button(
                    ui,
                    "Показать все программы",
                    theme::ButtonStyle::Outline,
                    true,
                    200.0,
                )
                .clicked()
                {
                    nexora.apps_filter = AppsFilter::All;
                    nexora.search.clear();
                }
            });
        });
    } else {
        nexora.app_grid(ui, visible);
    }

    if !archived.is_empty() {
        ui.add_space(16.0);
        theme::collapsible(
            ui,
            palette,
            "legacy_archived_records",
            &format!(
                "Legacy / Archived — прежние записи настроек ({})",
                archived.len()
            ),
            false,
            |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new("Эти старые записи остались только в ваших настройках (их нет среди 16 карточек каталога). Их исходные name, repo и binary сохранены и не переписываются; установка, сборка, запуск, ярлыки и удаление из них в Hub заблокированы.")
                            .size(12.0)
                            .color(palette.muted),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);
                for entry in &archived {
                    let target = crate::archived_repo_target(&entry.name)
                        .unwrap_or("проверенный источник каталога");
                    let old_repo_label = entry.name.replace(' ', "");
                    let binary_label = if entry.binary.is_empty() {
                        "(пусто — не задан)"
                    } else {
                        entry.binary.as_str()
                    };
                    let status_label = crate::catalog_status_label(entry, false);
                    let repo_text = if entry.repo.is_empty() {
                        "(пусто)"
                    } else {
                        &entry.repo
                    };
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!("{} · {} · binary: {} · переход репозитория: {} → {} · repo в настройках: {}", entry.name, status_label, binary_label, old_repo_label, target, repo_text))
                                .size(12.0)
                                .color(palette.muted),
                        )
                        .wrap(),
                    );
                    ui.add_space(4.0);
                }
            },
        );
    }
}

/// Короткая однострочная подпись для карточки (~170 px). Полный текст `description` живёт на странице программы.
/// Функция `description` в `main.rs` не изменяется.
pub(crate) fn short_card_description(app_name: &str) -> String {
    match app_name {
        "NexoraStudio" => "Монтаж видео на Rust/egui".to_string(),
        "NexoraMusic" => "Музыкальный плеер на GTK4".to_string(),
        "NexoraGrab" => "Загрузка видео и аудио по ссылке".to_string(),
        "RUSTSTUDIO-IDE" => "IDE для Python на egui".to_string(),
        "OBS Studio" => "Запись видео и трансляции".to_string(),
        "VLC" => "Медиаплеер VLC".to_string(),
        "WordCraft" => "Текстовые документы".to_string(),
        "PdfCraft" => "PDF-документы".to_string(),
        "GridCraft" => "Таблицы (XLSX, ODS, CSV)".to_string(),
        "DeckCraft" => "Презентации".to_string(),
        "EasyEffects" => "Эквалайзер для PipeWire".to_string(),
        "NexoraBrowser" => "Планируемый браузер на Gecko".to_string(),
        "NexoraAudio" => "Редактирование аудио".to_string(),
        "NexoraFonts" => "Изучение шрифтов".to_string(),
        "NexoraVoice" => "Синтез речи".to_string(),
        "NexoraColor" => "Назначение ещё не выбрано".to_string(),
        other => {
            let full = crate::description(other);
            let first = full.split(" · ").next().unwrap_or(full);
            first
                .split(" (")
                .next()
                .unwrap_or(first)
                .split(';')
                .next()
                .unwrap_or(first)
                .trim()
                .to_string()
        }
    }
}

/// Честная короткая строка версии/канала для карточки (без выдуманных номеров версий).
fn card_version_label(app: &AppEntry, cargo_version: Option<&str>) -> String {
    if is_archived_catalog_app(app) {
        return "Прежняя запись".to_string();
    }
    if let Some(v) = cargo_version.map(str::trim).filter(|v| !v.is_empty()) {
        return format!("Версия {v}");
    }
    let pinned_tag = flatpak_download(app)
        .and_then(|(url, _)| tag_from_download_url(url))
        .or_else(|| {
            crate::binary_release_download(app).and_then(|(url, _)| tag_from_download_url(url))
        });
    if let Some(tag) = pinned_tag {
        if let Some(v) = extract_version_from_tag(&tag) {
            return format!("Версия {v}");
        }
        return tag;
    }
    if flatpak_ref(app).is_some() {
        return "Flatpak · Flathub".to_string();
    }
    if let Some(pkg) = system_package(app) {
        return format!("Пакет {pkg}");
    }
    if let Some(branch) = source_branch(app) {
        return format!("Ветка {branch}");
    }
    "Версия не указана".to_string()
}

#[derive(Clone)]
struct MainButtonSpec {
    label: String,
    kind: theme::ButtonStyle,
    enabled: bool,
    action: u8,
    tooltip: String,
}

/// Спецификация единственной главной кнопки карточки (и страницы программы).
/// Коды действий (2..=6) и потоки подтверждений сохранены без изменений.
fn main_button_spec(
    app: &AppEntry,
    state: &crate::AppState,
    package_pending: bool,
    source_exists: bool,
) -> MainButtonSpec {
    let availability = catalog_availability(app);
    let install_enabled = catalog_install_enabled(app);
    let hub_managed = state.origin == InstallOrigin::HubManaged;
    let verified_installed = matches!(
        state.origin,
        InstallOrigin::HubManaged | InstallOrigin::Flatpak | InstallOrigin::SystemPackage
    );
    let has_external_copy = !is_external_catalog_app(app)
        && (state.external_path.is_some() || state.origin == InstallOrigin::External);
    let reason = catalog_block_reason(app);

    if state.busy || package_pending {
        let tooltip = if state.busy && !state.status.is_empty() {
            state.status.clone()
        } else if package_pending {
            "Ожидание плана системного пакета…".to_string()
        } else {
            "Подготовка…".to_string()
        };
        MainButtonSpec {
            label: "Выполняется…".to_string(),
            kind: theme::ButtonStyle::Subtle,
            enabled: false,
            action: 0,
            tooltip,
        }
    } else if is_archived_catalog_app(app) || availability != CatalogAvailability::Available {
        let label = match availability {
            CatalogAvailability::Planned => "Планируется",
            CatalogAvailability::InDevelopment => "В разработке",
            CatalogAvailability::BrokenUpstream => "Сборка сломана",
            CatalogAvailability::UnsupportedArchitecture => "Недоступно",
            _ => "Не проверено",
        };
        let status = installation_status_label(app, state.origin);
        let tooltip = if reason.is_empty() {
            format!("{status} — подробности на странице программы")
        } else {
            format!("{status} — {reason}")
        };
        MainButtonSpec {
            label: label.to_string(),
            kind: theme::ButtonStyle::Subtle,
            enabled: false,
            action: 0,
            tooltip,
        }
    } else if state.update && hub_managed && install_enabled {
        MainButtonSpec {
            label: "Обновить".to_string(),
            kind: theme::ButtonStyle::Primary,
            enabled: true,
            action: 2,
            tooltip: "Обновить управляемую версию Hub в Bin/".to_string(),
        }
    } else if verified_installed {
        let launch_ok = catalog_launch_enabled(app);
        let tooltip = if launch_ok {
            format!(
                "{} — нажмите, чтобы запустить",
                installation_status_label(app, state.origin)
            )
        } else if !reason.is_empty() {
            reason.clone()
        } else {
            installation_status_label(app, state.origin).to_string()
        };
        MainButtonSpec {
            label: "Открыть".to_string(),
            kind: theme::ButtonStyle::Primary,
            enabled: launch_ok,
            action: 3,
            tooltip,
        }
    } else if install_enabled {
        if has_external_copy {
            MainButtonSpec {
                label: "Установить версию Hub".to_string(),
                kind: theme::ButtonStyle::Primary,
                enabled: true,
                action: 4,
                tooltip: format!(
                    "{}. Внешняя копия не удаляется и не перезаписывается — откроется окно подтверждения.",
                    hub_install_version_label(app)
                ),
            }
        } else if !is_external_catalog_app(app) && source_exists && source_branch(app).is_some() {
            MainButtonSpec {
                label: "Собрать".to_string(),
                kind: theme::ButtonStyle::Primary,
                enabled: true,
                action: 5,
                tooltip: "Собрать из источника карточки в Bin/".to_string(),
            }
        } else {
            MainButtonSpec {
                label: "Установить".to_string(),
                kind: theme::ButtonStyle::Primary,
                enabled: true,
                action: 6,
                tooltip: "Установить программу из проверенного источника карточки".to_string(),
            }
        }
    } else {
        MainButtonSpec {
            label: "Недоступно".to_string(),
            kind: theme::ButtonStyle::Subtle,
            enabled: false,
            action: 0,
            tooltip: if reason.is_empty() {
                installation_status_label(app, state.origin).to_string()
            } else {
                reason
            },
        }
    }
}

/// Точная внутренняя рамка карточки: внешний размер всегда `cell_width × CARD_HEIGHT` (168 px).
/// Переданные `inner_margin` = 12×2 (24 px) и `stroke` = 1×2 (2 px) добавляются `Frame` снаружи содержимого.
fn allocate_card_inner_rect(ui: &mut egui::Ui) -> egui::Rect {
    ui.set_width(ui.available_width());
    let inner_w = ui.available_width().max(1.0);
    ui.allocate_exact_size(
        egui::vec2(inner_w, theme::CARD_HEIGHT - 26.0),
        egui::Sense::hover(),
    )
    .0
}

/// Однострочный текст с «…» через `Painter` — не создаёт виджетов поверх кликабельных областей карточки.
fn paint_one_line(ui: &egui::Ui, rect: egui::Rect, text: &str, size: f32, color: egui::Color32) {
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

fn paint_app_icon(
    ui: &egui::Ui,
    palette: theme::Palette,
    app_name: &str,
    rect: egui::Rect,
    texture: Option<&egui::TextureHandle>,
) {
    if let Some(texture) = texture {
        ui.painter().image(
            texture.id(),
            rect,
            egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            palette.accent_text,
        );
    } else {
        ui.painter().rect(
            rect,
            10.0,
            palette.brand_tile_bg,
            egui::Stroke::new(1.0_f32, palette.line_strong),
            egui::StrokeKind::Inside,
        );
        let initial = app_name
            .trim_start_matches("Nexora")
            .trim()
            .chars()
            .next()
            .or_else(|| app_name.chars().next())
            .unwrap_or('N')
            .to_string();
        let accent = palette.title_color(app_name);
        let galley = ui
            .painter()
            .layout_no_wrap(initial, egui::FontId::proportional(28.0), accent);
        ui.painter().galley(
            egui::pos2(
                rect.center().x - galley.size().x * 0.5,
                rect.center().y - galley.size().y * 0.5,
            ),
            galley,
            accent,
        );
    }
}

fn status_color_for(
    palette: theme::Palette,
    state: &crate::AppState,
    availability: CatalogAvailability,
) -> egui::Color32 {
    let verified_installed = matches!(
        state.origin,
        InstallOrigin::HubManaged | InstallOrigin::Flatpak | InstallOrigin::SystemPackage
    );
    if verified_installed {
        palette.success
    } else if state.origin == InstallOrigin::External
        || availability == CatalogAvailability::InDevelopment
        || availability == CatalogAvailability::SourceUnverified
    {
        palette.warning
    } else {
        palette.muted
    }
}

impl crate::Nexora {
    pub(crate) fn app_icon_texture(
        &mut self,
        ctx: &egui::Context,
        app: &AppEntry,
    ) -> Option<egui::TextureHandle> {
        if let Some(cached) = self.app_icons.get(&app.name) {
            return cached.clone();
        }
        let texture = crate::bundled_icon_bytes(app).and_then(|bytes| {
            let rgba = image::load_from_memory(bytes).ok()?.into_rgba8();
            let (w, h) = rgba.dimensions();
            if w == 0 || h == 0 {
                return None;
            }
            let image =
                egui::ColorImage::from_rgba_unmultiplied([w as usize, h as usize], rgba.as_raw());
            Some(ctx.load_texture(
                format!("card_icon_{}", app.name),
                image,
                egui::TextureOptions::LINEAR,
            ))
        });
        self.app_icons.insert(app.name.clone(), texture.clone());
        texture
    }

    pub(crate) fn app_version_text(&mut self, app: &AppEntry) -> String {
        if let Some(cached) = self.app_version_cache.get(&app.name) {
            return cached.clone();
        }
        let manifest_dir = if crate::app_sources::supports_source_choice(app) {
            self.app_sources
                .selection_for(app)
                .checkout_dir(&self.paths, app)
        } else {
            self.paths.app(app)
        };
        let cargo_version = fs::read_to_string(manifest_dir.join("Cargo.toml"))
            .ok()
            .and_then(|text| package_version_from_cargo_toml(&text));
        let label = card_version_label(app, cargo_version.as_deref());
        self.app_version_cache
            .insert(app.name.clone(), label.clone());
        label
    }

    pub(crate) fn selected_remote_cached(
        &self,
        app: &AppEntry,
        selection: &crate::app_sources::GitSourceSelection,
    ) -> Option<&crate::app_sources::SelectedRemoteCheck> {
        self.source_remote_shas.get(&app.name).filter(|check| {
            check.repo_url == selection.repo_url && check.branch == selection.branch
        })
    }

    fn source_choice_card_text(&self, app: &AppEntry, state: &crate::AppState) -> (String, String) {
        let sel = self.app_sources.selection_for(app);
        let local_full = if state.local_sha.trim().is_empty() {
            "клон выбранной ветки ещё не создан (локальный SHA пока неизвестен)".to_string()
        } else {
            state.local_sha.trim().to_string()
        };
        let local_short = if state.local_sha.trim().len() >= 8 {
            format!(
                "лок. SHA {}",
                state.local_sha.trim().chars().take(10).collect::<String>()
            )
        } else {
            "лок. SHA: клона нет".to_string()
        };
        let (target_full, target_short) = match self.selected_remote_cached(app, &sel) {
            Some(check) if crate::is_valid_commit_sha(&check.remote_sha) => {
                let short = format!("цель {}", check.remote_sha.chars().take(10).collect::<String>());
                (
                    format!("{} (получен проверкой выбранной ветки)", check.remote_sha),
                    short,
                )
            }
            _ => (
                format!(
                    "ещё не получен (сервер для ветки «{}» в этой сессии ещё не запрашивался или проверка не удалась — нажмите «Проверить обновление»)",
                    sel.branch
                ),
                "цель: ещё не получена".to_string(),
            ),
        };
        let line = format!("{local_short} · {target_short}");
        let tip = format!(
            "{}\nКанал: {}\nПолный ref (ветка): {}\nМетка источника: {}\nURL источника: {}\nЛокальный SHA: {}\nЦелевой SHA на сервере: {}{}",
            sel.card_channel_branch_text(),
            sel.channel_name(),
            sel.branch,
            sel.source_label(),
            sel.repo_url,
            local_full,
            target_full,
            if sel.is_preview_channel() {
                format!("\n\n{}", crate::app_sources::studio_preview_warning())
            } else {
                String::new()
            },
        );
        (line, tip)
    }

    pub(crate) fn request_selected_source_confirmation(
        &mut self,
        app: &AppEntry,
        clean_rebuild: bool,
    ) {
        if !crate::app_sources::supports_source_choice(app) {
            self.notice = "Для этой карточки выбор Git-источника недоступен: она использует официальный пакетный источник или файл релиза с проверкой SHA-256.".into();
            return;
        }
        self.confirm_source_install = None;
        let _ = self.enqueue_job(Job::PrepareSourceInstall {
            app: app.clone(),
            clean_rebuild,
        });
    }

    pub(crate) fn apply_app_source_choice(&mut self, app: &AppEntry, choice: AppSourceChoice) {
        let file = crate::app_sources::preferences_file(&self.paths.config);
        match AppSourcePreferences::set_choice_for_app(&file, &app.name, choice) {
            Ok(()) => {
                self.app_sources = AppSourcePreferences::load_for_paths(&self.paths);
                self.app_version_cache.clear();
                self.source_remote_shas.remove(&app.name);
                self.source_plans.remove(&app.name);
                self.confirm_source_install = None;
                let sel = self.app_sources.selection_for(app);
                self.notice = format!(
                    "Для «{}» сохранён источник/канал (не влияет на другие карточки): {} · ветка {} · URL {}",
                    app.name,
                    sel.channel_name(),
                    sel.branch,
                    sel.repo_url
                );
                let _ = self.enqueue_job(Job::Scan);
            }
            Err(error) => {
                self.notice = format!("Выбор источника не сохранён: {error}");
            }
        }
    }

    pub(crate) fn run_main_action(&mut self, app: &AppEntry, state: &crate::AppState, action: u8) {
        if crate::app_sources::supports_source_choice(app) && matches!(action, 2 | 4 | 5 | 6) {
            self.request_selected_source_confirmation(app, false);
            return;
        }
        match action {
            2 => {
                if self.enqueue_job(Job::Update(app.clone())) {
                    let st = self.states.entry(app.name.clone()).or_default();
                    st.busy = true;
                    st.error = false;
                    st.status = "Обновление управляемой копии Hub…".into();
                }
            }
            3 => {
                let _ = self.enqueue_job(Job::Launch(app.clone()));
            }
            4 => {
                let ext = state
                    .external_path
                    .clone()
                    .or_else(|| state.origin_path.clone());
                self.confirm_hub_install =
                    Some(build_hub_install_confirmation(app, &self.paths, ext));
            }
            5 => {
                if self.enqueue_job(Job::Build(app.clone())) {
                    let st = self.states.entry(app.name.clone()).or_default();
                    st.busy = true;
                    st.error = false;
                    st.status = "Сборка из источника карточки…".into();
                }
            }
            6 => {
                if let Some(package) = system_package(app) {
                    self.request_package_confirmation(package, &app.name);
                } else {
                    let status = if flatpak_download(app).is_some() || flatpak_ref(app).is_some() {
                        "Загрузка официального Flatpak…"
                    } else {
                        "Получение исходников из источника карточки…"
                    };
                    if self.enqueue_job(Job::Install(app.clone())) {
                        let st = self.states.entry(app.name.clone()).or_default();
                        st.busy = true;
                        st.error = false;
                        st.status = status.into();
                    }
                }
            }
            _ => {}
        }
    }

    pub(crate) fn build_source_plan_preview(&mut self, app: &AppEntry, state: &crate::AppState) {
        if crate::app_sources::supports_source_choice(app) {
            let text = crate::app_sources::selected_channel_plan_text(
                app,
                &self.paths,
                &self.app_sources,
                &state.local_sha,
                state.origin == InstallOrigin::HubManaged,
            );
            self.source_plans.insert(app.name.clone(), text);
            return;
        }
        match card_source_plan_preview(
            app,
            &self.paths,
            state.origin,
            state
                .external_path
                .as_deref()
                .or(state.origin_path.as_deref()),
            &self.channel_prefs,
        ) {
            Ok(plan) => {
                self.source_plans
                    .insert(app.name.clone(), source_plan_display_text(&plan));
            }
            Err(err) => {
                self.source_plans.insert(
                    app.name.clone(),
                    format!(
                        "План источника заблокирован (установка отключена): {}",
                        err.explanation
                    ),
                );
            }
        }
    }

    /// Все пункты прежнего меню «Меню» без потерь (используется в «⋯» карточки и в блоке «Действия» страницы программы).
    pub(crate) fn app_secondary_actions(
        &mut self,
        ui: &mut egui::Ui,
        app: &AppEntry,
        close_menu: bool,
    ) {
        let state = self.states.get(&app.name).cloned().unwrap_or_default();
        let hub_managed = state.origin == InstallOrigin::HubManaged;
        let install_enabled = catalog_install_enabled(app);
        let verified_installed = matches!(
            state.origin,
            InstallOrigin::HubManaged | InstallOrigin::Flatpak | InstallOrigin::SystemPackage
        );
        let source_exists = if crate::app_sources::supports_source_choice(app) {
            self.app_sources
                .selection_for(app)
                .checkout_dir(&self.paths, app)
                .join("Cargo.toml")
                .is_file()
        } else {
            source_branch(app).is_some() && self.paths.app(app).join("Cargo.toml").is_file()
        };

        macro_rules! item {
            ($enabled:expr, $label:expr, $body:block) => {{
                if ui.add_enabled($enabled, egui::Button::new($label)).clicked() {
                    $body
                    if close_menu {
                        ui.close_menu();
                    }
                }
            }};
        }

        item!(true, "Информация о программе", {
            let _ = self.enqueue_job(Job::InspectApp(app.clone()));
        });
        let launch_source_ready = catalog_launch_enabled(app) && verified_installed;
        item!(
            !state.busy && launch_source_ready,
            "Запустить (из источника карточки)",
            {
                let _ = self.enqueue_job(Job::Launch(app.clone()));
            }
        );
        if !is_external_catalog_app(app) {
            item!(
                hub_managed
                    && !state.busy
                    && install_enabled
                    && source_branch(app).is_some()
                    && !self.update_check.running,
                "Проверить обновление выбранного источника",
                {
                    self.request_update_check(Some(app.clone()));
                }
            );
            item!(
                hub_managed && !state.busy && install_enabled,
                "Обновить / пересобрать версию Hub в Bin/",
                {
                    if crate::app_sources::supports_source_choice(app) {
                        self.request_selected_source_confirmation(app, false);
                    } else if self.enqueue_job(Job::Update(app.clone())) {
                        let st = self.states.entry(app.name.clone()).or_default();
                        st.busy = true;
                        st.error = false;
                        st.status = "Обновление из источника карточки…".into();
                    }
                }
            );
        }
        if !is_external_catalog_app(app) {
            item!(
                (source_exists || crate::app_sources::supports_source_choice(app))
                    && !state.busy
                    && install_enabled,
                "Пересобрать с нуля в Bin/",
                {
                    if crate::app_sources::supports_source_choice(app) {
                        self.request_selected_source_confirmation(app, true);
                    } else if self.enqueue_job(Job::CleanBuild(app.clone())) {
                        let st = self.states.entry(app.name.clone()).or_default();
                        st.busy = true;
                        st.error = false;
                        st.status = "Очистка и сборка источника карточки…".into();
                    }
                }
            );
            item!(
                source_exists,
                "Открыть папку исходников Hub",
                {
                    let _ = self.enqueue_job(Job::OpenApp(app.clone()));
                }
            );
        }
        if craft_projects::is_craft_app_name(&app.name) {
            item!(
                true,
                "Открыть папку программы в Craft Projects (не Projects/)",
                {
                    let _ = self.enqueue_job(Job::OpenProject(app.clone()));
                }
            );
            item!(
                true,
                "Перейти на вкладку «Craft Projects»",
                {
                    self.page = crate::ui::Tab::Projects;
                    self.projects_tab = crate::ui::ProjectsTab::Craft;
                    self.selected_app = None;
                }
            );
        } else if !is_external_catalog_app(app) {
            item!(
                true,
                "Открыть папку проектов Nexora (только если уже существует)",
                {
                    let _ = self.enqueue_job(Job::OpenProject(app.clone()));
                }
            );
        }
        item!(
            !state.busy && hub_managed && !is_external_catalog_app(app),
            "Создать ярлык версии Hub в меню приложений",
            {
                if self.enqueue_job(Job::Shortcut(app.clone())) {
                    self.notice = "Создаётся ярлык управляемой версии Hub (Bin/)…".into();
                }
            }
        );
        item!(true, "Показать журнал", {
            self.show_logs = Some(app.name.clone());
        });
        item!(
            true,
            "Подробный план источника (без установки)",
            {
                self.build_source_plan_preview(app, &state);
                if close_menu {
                    self.selected_app = Some(app.name.clone());
                }
            }
        );
        item!(
            !state.busy && hub_managed && removable_hub_binary(&self.paths, app).is_some(),
            "Удалить версию Hub из Bin/ (с подтверждением)…",
            {
                self.confirm_remove = Some(app.name.clone());
            }
        );
        if let Some(url) = official_source_url(app) {
            if close_menu {
                ui.separator();
            }
            item!(true, "Официальный источник ↗", {
                let _ = self.enqueue_job(Job::OpenPath(PathBuf::from(url)));
            });
        }
        if let Some(url) = official_install_guide(app) {
            let label = if flatpak_ref(app).is_some() {
                "Страница в Flathub ↗"
            } else {
                "Страница релиза ↗"
            };
            item!(true, label, {
                let _ = self.enqueue_job(Job::OpenPath(PathBuf::from(url)));
            });
        }
    }

    pub(crate) fn app_card(&mut self, ui: &mut egui::Ui, app: AppEntry) {
        if is_archived_catalog_app(&app) {
            return;
        }
        let state = self.states.get(&app.name).cloned().unwrap_or_default();
        let palette = launcher_ui::Palette::dark();
        let availability = catalog_availability(&app);
        let package_pending =
            system_package(&app).is_some_and(|package| self.pending_packages.contains(package));
        let source_choice_card = crate::app_sources::supports_source_choice(&app);
        let source_exists = if source_choice_card {
            self.app_sources
                .selection_for(&app)
                .checkout_dir(&self.paths, &app)
                .join("Cargo.toml")
                .is_file()
        } else {
            source_branch(&app).is_some() && self.paths.app(&app).join("Cargo.toml").is_file()
        };
        let model = programs_card_model(&app, &state);
        let short_desc = short_card_description(&app.name);
        let version_text = if source_choice_card {
            self.app_sources
                .selection_for(&app)
                .card_channel_branch_text()
        } else {
            self.app_version_text(&app)
        };
        let mut source_card_details_tip = None;
        if source_choice_card {
            let (_line, tip) = self.source_choice_card_text(&app, &state);
            source_card_details_tip = Some(tip);
        }
        let (card_check_line, card_check_detail) = crate::update_state::card_check_badge(
            &app,
            &self.paths,
            &self.app_sources,
            &self.update_reports,
            state.update_checking,
        );
        let card_check_color = if card_check_line == crate::update_state::STATUS_UP_TO_DATE {
            palette.success
        } else if card_check_line == crate::update_state::STATUS_AVAILABLE {
            palette.warning
        } else if card_check_line == crate::update_state::STATUS_ERROR {
            palette.danger
        } else if card_check_line == crate::update_state::STATUS_CHECKING {
            palette.accent
        } else {
            palette.muted
        };
        let texture = self.app_icon_texture(ui.ctx(), &app);
        let spec = main_button_spec(&app, &state, package_pending, source_exists);
        let status_color = status_color_for(palette, &state, availability);
        let ext_warning_tip = state.external_path.as_ref().map(|ext| {
            format!(
                "На диске найден внешний файл {} — Hub его не ставил, из карточки не запускает и при установке/удалении версии Hub не удаляет.",
                ext.display()
            )
        });
        let version_tip = if let Some(tip) = source_card_details_tip.clone() {
            tip
        } else {
            format!("{version_text} · {0}", model.source_text)
        };

        let card_out = theme::card_frame(palette)
            .inner_margin(egui::Margin::same(12))
            .show(ui, |ui| {
                let r = allocate_card_inner_rect(ui);
                let x0 = r.left();
                let y0 = r.top();
                let xr = r.right();

                // 1) Значок 72×72 (`CARD_ICON_SIZE`).
                let icon_rect = egui::Rect::from_min_size(
                    egui::pos2(x0, y0),
                    egui::vec2(theme::CARD_ICON_SIZE, theme::CARD_ICON_SIZE),
                );
                paint_app_icon(ui, palette, &app.name, icon_rect, texture.as_ref());
                let icon_open = ui.interact(
                    icon_rect,
                    ui.id().with(("card_open_icon", app.name.as_str())),
                    egui::Sense::click(),
                );

                // 2) Значок предупреждения о внешнем файле (только иконка + подсказка).
                let menu_slot =
                    egui::Rect::from_min_size(egui::pos2(xr - 40.0, y0), egui::vec2(40.0, 36.0));
                let warn_space = if ext_warning_tip.is_some() { 25.0 } else { 0.0 };
                if let Some(tip) = &ext_warning_tip {
                    let warn_rect = egui::Rect::from_min_size(
                        egui::pos2(menu_slot.left() - 24.0, y0 + 5.0),
                        egui::vec2(22.0, 22.0),
                    );
                    ui.painter().text(
                        warn_rect.center(),
                        egui::Align2::CENTER_CENTER,
                        egui_phosphor::regular::WARNING,
                        egui::FontId::proportional(17.0),
                        palette.warning,
                    );
                    ui.interact(
                        warn_rect,
                        ui.id().with(("card_ext_warn", app.name.as_str())),
                        egui::Sense::hover(),
                    )
                    .on_hover_text(tip.clone());
                }

                // 3) Название, статус и версия справа от значка.
                let info_left = x0 + theme::CARD_ICON_SIZE + 10.0;
                let info_right = (menu_slot.left() - 6.0 - warn_space).max(info_left + 1.0);
                paint_one_line(
                    ui,
                    egui::Rect::from_min_max(
                        egui::pos2(info_left, y0),
                        egui::pos2(info_right, y0 + 24.0),
                    ),
                    &model.title,
                    15.5,
                    palette.ink,
                );
                ui.painter().circle_filled(
                    egui::pos2(info_left + 5.0, y0 + 37.0),
                    4.0,
                    status_color,
                );
                paint_one_line(
                    ui,
                    egui::Rect::from_min_max(
                        egui::pos2(info_left + 14.0, y0 + 27.0),
                        egui::pos2(info_right, y0 + 47.0),
                    ),
                    &model.status_text,
                    12.0,
                    status_color,
                );
                paint_one_line(
                    ui,
                    egui::Rect::from_min_max(
                        egui::pos2(info_left, y0 + 50.0),
                        egui::pos2(info_right, y0 + 70.0),
                    ),
                    &version_text,
                    12.0,
                    palette.muted,
                );
                let info_open = ui.interact(
                    egui::Rect::from_min_max(
                        egui::pos2(info_left, y0),
                        egui::pos2(info_right, y0 + 72.0),
                    ),
                    ui.id().with(("card_open_info", app.name.as_str())),
                    egui::Sense::click(),
                );

                // 4) Одна строка описания (полное описание по наведению и на странице программы).
                let desc_rect = egui::Rect::from_min_size(
                    egui::pos2(x0, y0 + 80.0),
                    egui::vec2(r.width(), 20.0),
                );
                paint_one_line(ui, desc_rect, &card_check_line, 12.0, card_check_color);
                let desc_open = ui.interact(
                    desc_rect,
                    ui.id().with(("card_open_desc", app.name.as_str())),
                    egui::Sense::click(),
                );

                // 5) «⋯» меню всех вторичных действий в своей непересекающейся области.
                {
                    let mut menu_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(("app_menu_slot", app.name.as_str()))
                            .max_rect(menu_slot)
                            .layout(egui::Layout::top_down(egui::Align::LEFT)),
                    );
                    menu_ui.menu_button(
                        egui::RichText::new("⋯").size(15.0).color(palette.ink),
                        |menu_inner| {
                            if menu_inner.button("Страница программы").clicked() {
                                self.selected_app = Some(app.name.clone());
                                menu_inner.close_menu();
                            }
                            menu_inner.separator();
                            self.app_secondary_actions(menu_inner, &app, true);
                        },
                    );
                }

                // 6) Одна главная кнопка через `theme::button` на всю внутреннюю ширину ячейки.
                let button_rect = egui::Rect::from_min_size(
                    egui::pos2(x0, y0 + 106.0),
                    egui::vec2(r.width(), theme::BUTTON_HEIGHT),
                );
                let btn_clicked = {
                    let mut btn_ui = ui.new_child(
                        egui::UiBuilder::new()
                            .id_salt(("card_main_btn", app.name.as_str()))
                            .max_rect(button_rect)
                            .layout(egui::Layout::top_down(egui::Align::LEFT)),
                    );
                    let mut resp = theme::button(
                        &mut btn_ui,
                        &spec.label,
                        spec.kind,
                        spec.enabled,
                        button_rect.width(),
                    );
                    if !spec.tooltip.is_empty() {
                        resp = resp.on_hover_text(spec.tooltip.clone());
                    }
                    resp.clicked()
                };

                let open_page = icon_open.clicked() || info_open.clicked() || desc_open.clicked();
                if icon_open.hovered() || info_open.hovered() || desc_open.hovered() {
                    ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
                }
                icon_open.on_hover_text("Открыть страницу программы");
                info_open.on_hover_text(format!(
                    "{}\n{}\n{}\nНажмите, чтобы открыть страницу программы",
                    model.title, model.status_text, version_tip
                ));
                desc_open.on_hover_text(if let Some(tip) = source_card_details_tip.clone() {
                    format!(
                        "{}: {}\n\n{}\n\n{}\n\nНажмите, чтобы открыть страницу программы",
                        card_check_line, card_check_detail, tip, model.description
                    )
                } else {
                    format!(
                        "{}: {}\n\n{}\n{}\n\nНажмите, чтобы открыть страницу программы",
                        card_check_line, card_check_detail, model.description, short_desc
                    )
                });

                if state.busy {
                    let bar_w = r.width() * state.progress.clamp(0.0, 1.0);
                    if bar_w > 0.0 {
                        ui.painter().line_segment(
                            [
                                egui::pos2(x0, r.bottom() + 8.0),
                                egui::pos2(x0 + bar_w, r.bottom() + 8.0),
                            ],
                            egui::Stroke::new(2.5_f32, palette.progress_fill),
                        );
                    }
                }

                (open_page, btn_clicked)
            });

        let outer_rect = card_out.response.rect;
        let hovered = ui
            .ctx()
            .input(|i| i.pointer.hover_pos())
            .is_some_and(|pos| outer_rect.contains(pos));
        if hovered {
            ui.painter().rect_stroke(
                outer_rect,
                5.0,
                egui::Stroke::new(1.0_f32, palette.accent),
                egui::StrokeKind::Inside,
            );
        }

        if card_out.inner.1 {
            self.run_main_action(&app, &state, spec.action);
        }
        if card_out.inner.0 {
            self.selected_app = Some(app.name.clone());
        }
    }

    pub(crate) fn app_grid(&mut self, ui: &mut egui::Ui, apps: Vec<AppEntry>) {
        let palette = launcher_ui::Palette::dark();
        if apps.is_empty() {
            ui.label(
                egui::RichText::new("Здесь пока пусто.")
                    .size(13.0)
                    .color(palette.faint),
            );
            return;
        }
        let columns = crate::ui::theme::grid_columns(ui.available_width());
        crate::ui::theme::left_grid(ui, &apps, columns, 16.0, 16.0, |cell_ui, app| {
            self.app_card(cell_ui, app.clone());
        });
    }

    pub(crate) fn add_dialog(&mut self, ctx: &egui::Context) {
        let palette = crate::launcher_ui::Palette::dark();
        let mut open = self.add_dialog_open;
        let mut submitted = false;
        egui::Window::new("Добавить приложение из GitHub")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .show(ctx, |ui| {
                ui.label(egui::RichText::new("Добавленные вручную источники остаются непроверенными: установка, сборка и запуск будут заблокированы до подтверждения репозитория и способа установки.").color(palette.muted));
                ui.add_space(12.0);
                ui.label("Репозиторий (owner/repo или HTTPS-ссылка)"); ui.text_edit_singleline(&mut self.add_repo);
                ui.add_space(8.0); ui.label("Название приложения"); ui.text_edit_singleline(&mut self.add_name);
                ui.add_space(8.0); ui.label("Имя исполняемого файла"); ui.text_edit_singleline(&mut self.add_binary);
                ui.add_space(12.0);
                if ui.add(egui::Button::new("Добавить в каталог").fill(palette.action)).clicked() { submitted = true; }
            });
        self.add_dialog_open = open && !submitted;
        if submitted {
            self.add_app();
        }
    }
}

fn app_source_choice_section(
    ui: &mut egui::Ui,
    palette: theme::Palette,
    nexora: &mut crate::Nexora,
    app: &AppEntry,
    state: &crate::AppState,
) {
    if !crate::app_sources::supports_source_choice(app) {
        return;
    }
    let selection = nexora.app_sources.selection_for(app);
    let channel_color = if selection.is_custom {
        palette.warning
    } else {
        palette.accent
    };
    ui.add_space(4.0);
    ui.add(
        egui::Label::new(
            egui::RichText::new(format!(
                "Сейчас выбрано для этой карточки: {} (канал: {}, ветка/ref: {})",
                selection.channel_name(),
                selection.channel_name(),
                selection.branch
            ))
            .size(13.0)
            .strong()
            .color(channel_color),
        )
        .wrap(),
    );
    ui.add_space(3.0);
    let source_meta_line = if selection.is_custom {
        format!(
            "Метка источника: {} — источник пользователя, не проверен Hub (Hub проверяет только Cargo-пакет и бинарник, но не подтверждает код пользовательского репозитория)",
            selection.source_label()
        )
    } else {
        format!("Метка источника: {}", selection.source_label())
    };
    ui.add(
        egui::Label::new(egui::RichText::new(source_meta_line).size(12.0).color(
            if selection.is_custom {
                palette.warning
            } else {
                palette.muted
            },
        ))
        .wrap(),
    );
    ui.add(
        egui::Label::new(
            egui::RichText::new(format!("URL источника: {}", selection.repo_url))
                .size(12.0)
                .color(palette.ink)
                .monospace(),
        )
        .wrap(),
    );
    ui.add(
        egui::Label::new(
            egui::RichText::new(format!(
                "Ветка / ref для проверки и обновлений: {}",
                selection.branch
            ))
            .size(12.0)
            .color(palette.ink)
            .monospace(),
        )
        .wrap(),
    );
    let local_sha_text = if state.local_sha.trim().is_empty() {
        "ещё не известен — клон этой выбранной ветки локально ещё не создан".to_string()
    } else {
        state.local_sha.clone()
    };
    ui.add(
        egui::Label::new(
            egui::RichText::new(format!(
                "Локальный SHA клона выбранного источника: {local_sha_text}"
            ))
            .size(12.0)
            .color(palette.muted)
            .monospace(),
        )
        .wrap(),
    );
    let target_sha_text = match nexora.selected_remote_cached(app, &selection) {
        Some(check) if crate::is_valid_commit_sha(&check.remote_sha) => {
            format!(
                "{} (ветка «{}» с {}, получен проверкой)",
                check.remote_sha, check.branch, check.repo_url
            )
        }
        _ => format!(
            "ещё не получен — Hub не угадывает целевой SHA: нажмите «Проверить обновление» ниже (для ветки «{}» из {} сервер в этой сессии ещё не опрашивался или проверка не удалась)",
            selection.branch, selection.repo_url
        ),
    };
    ui.add(
        egui::Label::new(
            egui::RichText::new(format!(
                "Целевой SHA от выбранного источника (remote HEAD выбранного ref): {target_sha_text}"
            ))
            .size(12.0)
            .color(palette.ink)
            .monospace(),
        )
        .wrap(),
    );
    let installed_text = if state.origin != InstallOrigin::HubManaged {
        match state.origin {
            InstallOrigin::External => "управляемая версия Hub в Bin/ не установлена (найден внешний файл вне Bin/ — его SHA Hub не приписывает и не считает установленным)".to_string(),
            InstallOrigin::Flatpak | InstallOrigin::SystemPackage => "установлен пакет Flatpak/системный пакет, а не бинарник Hub в Bin/ (SHA пакета не Git SHA)".to_string(),
            _ => "управляемая версия Hub в Bin/ не установлена — SHA установленной версии отсутствует".to_string(),
        }
    } else {
        match nexora
            .app_sources
            .installed
            .get(&app.name)
            .filter(|rec| crate::is_valid_commit_sha(&rec.commit_sha))
        {
            Some(rec) => format!(
                "{} (ветка/ref {}, источник {} — записан в app-sources.json после установки в Bin/)",
                rec.commit_sha, rec.branch, rec.repo_url
            ),
            None => "неизвестен (бинарник в Bin/ есть, но запись SHA установленной версии не сохранена — Hub не подставляет SHA клона)".to_string(),
        }
    };
    ui.add(
        egui::Label::new(
            egui::RichText::new(format!("Установленный SHA: {installed_text}"))
                .size(12.0)
                .color(palette.muted)
                .monospace(),
        )
        .wrap(),
    );
    ui.add(
        egui::Label::new(
            egui::RichText::new(format!(
                "Папка клона этой ветки: {} (старый клон при смене источника НЕ удаляется и НЕ перезаписывается)",
                selection.checkout_dir(&nexora.paths, app).display()
            ))
            .size(11.5)
            .color(palette.muted),
        )
        .wrap(),
    );

    if crate::app_sources::supports_studio_presets(app) {
        ui.add_space(8.0);
        ui.add(egui::Label::new(egui::RichText::new("Пресеты источника для NexoraStudio (Stable и Preview раздельно; на другие карточки не влияют):").size(12.5).color(palette.ink)).wrap());
        ui.add_space(5.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
            let stable_active = !selection.is_custom && selection.branch == crate::STUDIO_BRANCH;
            if theme::button(
                ui,
                "Stable — ветка main",
                if stable_active {
                    theme::ButtonStyle::Primary
                } else {
                    theme::ButtonStyle::Outline
                },
                true,
                180.0,
            )
            .on_hover_text(format!(
                "Репозиторий {} · стабильная ветка {}",
                crate::STUDIO_REPO,
                crate::STUDIO_BRANCH
            ))
            .clicked()
            {
                nexora.apply_app_source_choice(app, AppSourceChoice::Stable);
                nexora.custom_source_branch_input = crate::STUDIO_BRANCH.to_string();
            }
            if theme::button(
                ui,
                &format!("Preview — {}", crate::app_sources::STUDIO_PREVIEW_BRANCH),
                if !selection.is_custom && selection.is_preview_channel() {
                    theme::ButtonStyle::Primary
                } else {
                    theme::ButtonStyle::Outline
                },
                true,
                340.0,
            )
            .on_hover_text(
                "Выбрать точный ref Preview (НЕ стабильный релиз; ветка не влита в main)",
            )
            .clicked()
            {
                nexora.apply_app_source_choice(app, AppSourceChoice::Preview);
                nexora.custom_source_branch_input =
                    crate::app_sources::STUDIO_PREVIEW_BRANCH.to_string();
            }
        });
    }

    if selection.is_preview_channel()
        || selection.branch == crate::app_sources::STUDIO_PREVIEW_BRANCH
    {
        ui.add_space(8.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(format!(
                    "Предупреждение Preview: {}",
                    crate::app_sources::studio_preview_warning()
                ))
                .size(12.0)
                .strong()
                .color(palette.warning),
            )
            .wrap(),
        );
    }

    if crate::app_sources::supports_custom_git_source(app) {
        ui.add_space(10.0);
        ui.add(
            egui::Label::new(
                egui::RichText::new(format!(
                    "Пользовательский источник — метка всегда: «{}»",
                    crate::app_sources::CUSTOM_SOURCE_LABEL
                ))
                .size(12.5)
                .strong()
                .color(palette.warning),
            )
            .wrap(),
        );
        ui.add(
            egui::Label::new(
                egui::RichText::new(crate::app_sources::custom_git_source_explanation())
                    .size(11.5)
                    .color(palette.muted),
            )
            .wrap(),
        );
        if nexora.custom_source_form_for != app.name {
            nexora.custom_source_form_for = app.name.clone();
            nexora.custom_source_url_input = selection.repo_url.clone();
            nexora.custom_source_branch_input = selection.branch.clone();
        }
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("URL Git-репозитория:")
                    .size(12.0)
                    .color(palette.ink),
            );
            ui.add(
                egui::TextEdit::singleline(&mut nexora.custom_source_url_input)
                    .desired_width(440.0)
                    .hint_text("https://github.com/…/repo.git"),
            );
        });
        ui.add_space(4.0);
        ui.horizontal_wrapped(|ui| {
            ui.label(
                egui::RichText::new("Ветка / ref:")
                    .size(12.0)
                    .color(palette.ink),
            );
            ui.add(
                egui::TextEdit::singleline(&mut nexora.custom_source_branch_input)
                    .desired_width(340.0)
                    .hint_text("точное имя ветки, например feature-x или main"),
            );
        });
        ui.add_space(6.0);
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
            if theme::button(ui, "Сохранить пользовательский источник", theme::ButtonStyle::Outline, true, 260.0)
                .on_hover_text("Перед установкой/обновлением всё равно откроется окно явного подтверждения с URL, веткой/ref и точным SHA")
                .clicked()
            {
                let url = nexora.custom_source_url_input.trim().to_string();
                let branch = nexora.custom_source_branch_input.trim().to_string();
                match crate::app_sources::validate_custom_input(&url, &branch) {
                    Ok(()) => nexora.apply_app_source_choice(app, AppSourceChoice::Custom { repo_url: url, branch }),
                    Err(reason) => nexora.notice = format!("Пользовательский источник не сохранён: {reason}"),
                }
            }
        });
    }

    ui.add_space(10.0);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
        if theme::button(
            ui,
            "Установить / обновить выбранный источник (план с SHA)…",
            theme::ButtonStyle::Primary,
            !state.busy && catalog_install_enabled(app),
            320.0,
        )
        .clicked()
        {
            nexora.request_selected_source_confirmation(app, false);
        }
        if crate::app_sources::supports_source_choice(app) {
            if theme::button(
                ui,
                "Проверить обновление (remote HEAD выбранной ветки)",
                theme::ButtonStyle::Outline,
                !state.busy && !nexora.update_check.running,
                380.0,
            )
            .on_hover_text("Сначала запрашивает актуальный HEAD выбранной ветки на сервере (git ls-remote), а не из старого локального клона")
            .clicked()
            {
                nexora.request_update_check(Some(app.clone()));
            }
        }
    });
    if !crate::can_check_selected_source_update(app, &nexora.paths) {
        ui.add(
            egui::Label::new(
                egui::RichText::new(
                    "Полноценная проверка «Обновлено / Доступно обновление» выполняется только для управляемого бинарника Hub в Bin/. Пока такого бинарника (или известного его SHA) нет, нажатие «Проверить обновление» честно запишет статус «Пропущено» с точной причиной — «Обновлено» не выдумывается.",
                )
                .size(11.5)
                .color(palette.muted),
            )
            .wrap(),
        );
    }
    ui.add(egui::Label::new(egui::RichText::new("Кнопка «Установить / обновить выбранный источник» открывает окно плана/подтверждения с URL, каналом, веткой, локальным SHA клона и актуальным целевым SHA на сервере. Для источника пользователя метка там — точная «Источник пользователя / не проверен» (источник пользователя, не проверен Hub).").size(11.5).color(palette.muted)).wrap());
}

fn program_page(
    nexora: &mut crate::Nexora,
    ui: &mut egui::Ui,
    palette: theme::Palette,
    app: AppEntry,
) {
    let state = nexora.states.get(&app.name).cloned().unwrap_or_default();
    let model = programs_card_model(&app, &state);
    let version_text = nexora.app_version_text(&app);
    let texture = nexora.app_icon_texture(ui.ctx(), &app);
    let availability = catalog_availability(&app);
    let package_pending =
        system_package(&app).is_some_and(|package| nexora.pending_packages.contains(package));
    let source_choice_page = crate::app_sources::supports_source_choice(&app);
    let source_exists = if source_choice_page {
        nexora
            .app_sources
            .selection_for(&app)
            .checkout_dir(&nexora.paths, &app)
            .join("Cargo.toml")
            .is_file()
    } else {
        source_branch(&app).is_some() && nexora.paths.app(&app).join("Cargo.toml").is_file()
    };
    let install_enabled = catalog_install_enabled(&app);
    let spec = main_button_spec(&app, &state, package_pending, source_exists);
    let status_color = status_color_for(palette, &state, availability);
    let explanation = if source_choice_page {
        let sel = nexora.app_sources.selection_for(&app);
        if sel.is_custom {
            format!(
                "{}: сборка идёт из указанного пользователем репозитория {} (ветка/ref {}), но проверяются только Cargo-пакет и бинарник карточки. Этот источник НЕ официальный и НЕ проверен Hub.",
                crate::app_sources::CUSTOM_SOURCE_LABEL,
                sel.repo_url,
                sel.branch
            )
        } else {
            format!(
                "Для этой карточки отдельно выбран канал {} (ветка {} из репозитория {}). Клон хранится в отдельной папке источника, бинарник ставится только в Bin/ Hub атомарно после успешной сборки.",
                sel.channel_name(),
                sel.branch,
                sel.repo_url
            )
        }
    } else {
        card_origin_explanation(&app, state.origin, state.origin_path.as_deref())
    };
    let source_plan_text = card_install_channel_plan_text(
        &app,
        &nexora.paths,
        &nexora.channel_prefs,
        state.origin,
        state
            .external_path
            .as_deref()
            .or(state.origin_path.as_deref()),
        &nexora.app_sources,
        &state.local_sha,
    );
    let reason = catalog_block_reason(&app);

    theme::top_down_left(ui, |ui| {
        ui.horizontal(|ui| {
            if theme::button(
                ui,
                "← К программам",
                theme::ButtonStyle::Outline,
                true,
                150.0,
            )
            .clicked()
            {
                nexora.selected_app = None;
            }
            ui.add_space(8.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(&model.title)
                        .size(17.0)
                        .strong()
                        .color(palette.ink),
                )
                .truncate(),
            );
        });
        ui.add_space(10.0);

        egui::ScrollArea::vertical()
            .id_salt("program_page_scroll")
            .auto_shrink([false, false])
            .show(ui, |ui| {
                theme::top_down_left(ui, |ui| {
                    theme::card_frame(palette).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        theme::top_down_left(ui, |ui| {
                            ui.horizontal_top(|ui| {
                                let (irect, _) = ui.allocate_exact_size(
                                    egui::vec2(theme::CARD_ICON_SIZE, theme::CARD_ICON_SIZE),
                                    egui::Sense::hover(),
                                );
                                paint_app_icon(ui, palette, &app.name, irect, texture.as_ref());
                                ui.add_space(14.0);
                                theme::top_down_left(ui, |ui| {
                                    ui.label(
                                        egui::RichText::new(&model.title)
                                            .size(22.0)
                                            .strong()
                                            .color(palette.ink),
                                    );
                                    ui.label(
                                        egui::RichText::new(&model.status_text)
                                            .size(13.5)
                                            .color(status_color),
                                    );
                                    ui.label(
                                        egui::RichText::new(format!(
                                            "{version_text} · Источник карточки: {}",
                                            crate::catalog_source_kind_label(&app)
                                        ))
                                        .size(12.5)
                                        .color(palette.muted),
                                    );
                                });
                            });
                            ui.add_space(14.0);
                            let mut run_main = false;
                            let mut inspect = false;
                            ui.horizontal_wrapped(|ui| {
                                if theme::button(ui, &spec.label, spec.kind, spec.enabled, 260.0)
                                    .on_hover_text(spec.tooltip.clone())
                                    .clicked()
                                {
                                    run_main = true;
                                }
                                if theme::button(
                                    ui,
                                    "Информация о программе",
                                    theme::ButtonStyle::Outline,
                                    true,
                                    240.0,
                                )
                                .clicked()
                                {
                                    inspect = true;
                                }
                            });
                            if run_main {
                                nexora.run_main_action(&app, &state, spec.action);
                            }
                            if inspect {
                                let _ = nexora.enqueue_job(Job::InspectApp(app.clone()));
                            }

                            if state.busy {
                                ui.add_space(8.0);
                                ui.horizontal(|ui| {
                                    let bar_width = (ui.available_width() - 110.0).max(80.0);
                                    ui.add_sized(
                                        [bar_width, 24.0],
                                        egui::ProgressBar::new(state.progress)
                                            .animate(true)
                                            .fill(palette.progress_fill)
                                            .text(&state.status),
                                    );
                                    let canceling = nexora
                                        .operations
                                        .token(&app.name)
                                        .is_some_and(|token| token.load(Ordering::Acquire));
                                    if ui
                                        .add_enabled(
                                            !canceling,
                                            egui::Button::new(if canceling {
                                                "Отмена…"
                                            } else {
                                                "Отменить"
                                            }),
                                        )
                                        .clicked()
                                    {
                                        if nexora.operations.cancel(&app.name) {
                                            nexora.notice = format!(
                                                "Отмена «{}» запрошена: завершаются только дочерние процессы этой задачи Hub (её группа процессов). Запущенные программы пользователя НЕ закрываются; ранее установленный бинарник сохраняется, потому что новый ставится атомарно только после успешной сборки.",
                                                app.name
                                            );
                                        }
                                    }
                                });
                            }
                            if state.update_checking {
                                ui.add_space(6.0);
                                ui.add(
                                    egui::ProgressBar::new(0.45)
                                        .animate(true)
                                        .fill(palette.progress_fill)
                                        .text("Проверка обновлений источника Hub…"),
                                );
                            }
                            if let Some(error) = &state.update_error {
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(error).size(12.5).color(palette.danger),
                                    )
                                    .wrap(),
                                );
                            }
                            if !reason.is_empty() {
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&reason)
                                            .size(12.5)
                                            .color(palette.warning),
                                    )
                                    .wrap(),
                                );
                            }
                            if state.error {
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&state.status)
                                            .size(12.5)
                                            .color(palette.danger),
                                    )
                                    .wrap(),
                                );
                            }

                            if let Some(ext) = &state.external_path {
                                ui.add_space(8.0);
                                let text = if state.origin != InstallOrigin::External {
                                    format!(
                                        "Также на диске найден внешний файл {} — Hub его не ставил, из карточки не запускает и при установке/удалении версии Hub не удаляет.",
                                        ext.display()
                                    )
                                } else if !is_external_catalog_app(&app) && install_enabled {
                                    format!(
                                        "Удаление через Hub удаляет ТОЛЬКО управляемый файл в {} (сейчас отсутствует), ярлык Hub с меткой X-Nexora-Card и его значок в ~/.local/share/icons/nexora-hub. Файл {} НЕ удаляется.",
                                        paths_bin_note(&nexora.paths, &app),
                                        ext.display()
                                    )
                                } else {
                                    format!("Внешний файл на диске: {}", ext.display())
                                };
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(text).size(12.5).color(palette.warning),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                    });

                    ui.add_space(12.0);
                    theme::card_frame(palette).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        theme::top_down_left(ui, |ui| {
                            theme::section_title(ui, palette, "Описание", None);
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(&model.description)
                                        .size(14.0)
                                        .color(palette.ink),
                                )
                                .wrap(),
                            );
                            if !explanation.is_empty() {
                                ui.add_space(6.0);
                                let exp_color = if state.origin == InstallOrigin::External {
                                    palette.warning
                                } else {
                                    palette.muted
                                };
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&explanation)
                                            .size(12.5)
                                            .color(exp_color),
                                    )
                                    .wrap(),
                                );
                            }
                            if state.origin == InstallOrigin::HubManaged
                                && source_branch(&app).is_some()
                                && !state.last_commit.is_empty()
                            {
                                ui.add_space(6.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(format!(
                                            "Дата последнего коммита клона выбранного источника Hub: {}",
                                            state.last_commit
                                        ))
                                        .size(12.0)
                                        .color(palette.muted)
                                        .monospace(),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                    });

                    ui.add_space(12.0);
                    theme::card_frame(palette).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        theme::top_down_left(ui, |ui| {
                            theme::section_title(ui, palette, "Источник и канал обновлений", None);
                            app_source_choice_section(ui, palette, nexora, &app, &state);
                        });
                    });

                    ui.add_space(12.0);
                    super::updates::show_program_update_panel(nexora, ui, palette, &app);

                    ui.add_space(12.0);
                    theme::card_frame(palette).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        theme::top_down_left(ui, |ui| {
                            theme::section_title(ui, palette, "План источника и канала", None);
                            ui.add_space(6.0);
                            egui::Frame::new()
                                .fill(palette.sunken)
                                .corner_radius(5.0)
                                .inner_margin(10.0)
                                .show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    ui.add(
                                        egui::Label::new(
                                            egui::RichText::new(&source_plan_text)
                                                .size(12.5)
                                                .color(palette.muted),
                                        )
                                        .wrap(),
                                    );
                                });
                            ui.add_space(8.0);
                            if theme::button(
                                ui,
                                "Подробный план источника (без установки)",
                                theme::ButtonStyle::Outline,
                                true,
                                320.0,
                            )
                            .clicked()
                            {
                                nexora.build_source_plan_preview(&app, &state);
                            }
                            if let Some(detail) = nexora.source_plans.get(&app.name) {
                                ui.add_space(8.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(detail).size(12.5).color(palette.ink),
                                    )
                                    .wrap(),
                                );
                            }
                        });
                    });

                    ui.add_space(12.0);
                    theme::card_frame(palette).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        theme::top_down_left(ui, |ui| {
                            theme::section_title(ui, palette, "Пути и файлы", None);
                            ui.add_space(6.0);
                            let origin_path = state
                                .origin_path
                                .as_ref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_else(|| "не найден".to_string());
                            let ext_path = state
                                .external_path
                                .as_ref()
                                .map(|p| p.display().to_string())
                                .unwrap_or_else(|| "не найден".to_string());
                            let repo_text = if app.repo.is_empty() {
                                "не задан (планируемая карточка)".to_string()
                            } else {
                                app.repo.clone()
                            };
                            let binary_text = if app.binary.is_empty() {
                                "не назначен".to_string()
                            } else {
                                app.binary.clone()
                            };
                            let official = official_source_url(&app).unwrap_or("—").to_string();
                            let rows = [
                                (
                                    "Управляемый бинарник Hub (Bin/)".to_string(),
                                    nexora.paths.binary(&app).display().to_string(),
                                ),
                                (
                                    "Папка исходников Hub (Apps/)".to_string(),
                                    nexora.paths.app(&app).display().to_string(),
                                ),
                                ("Путь найденного установленного файла".to_string(), origin_path),
                                ("Внешний файл (не управляется Hub)".to_string(), ext_path),
                                ("Настроенный бинарник".to_string(), binary_text),
                                ("Запись repo в каталоге".to_string(), repo_text),
                                ("Официальный источник".to_string(), official),
                            ];
                            for (label, value) in rows {
                                ui.label(
                                    egui::RichText::new(label)
                                        .size(12.5)
                                        .strong()
                                        .color(palette.muted),
                                );
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(value)
                                            .size(12.5)
                                            .monospace()
                                            .color(palette.ink),
                                    )
                                    .wrap(),
                                );
                                ui.add_space(6.0);
                            }
                        });
                    });

                    ui.add_space(12.0);
                    theme::card_frame(palette).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        theme::top_down_left(ui, |ui| {
                            theme::section_title(ui, palette, "Действия", None);
                            ui.add_space(4.0);
                            ui.add(
                                egui::Label::new(
                                    egui::RichText::new(
                                        "Все действия программы — также доступны в меню «⋯» на карточке.",
                                    )
                                    .size(12.0)
                                    .color(palette.muted),
                                )
                                .wrap(),
                            );
                            ui.add_space(8.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                                nexora.app_secondary_actions(ui, &app, false);
                            });
                        });
                    });
                    ui.add_space(16.0);
                });
            });
    });
}

#[cfg(test)]
mod tests {
    use super::{
        allocate_card_inner_rect, card_version_label, main_button_spec, short_card_description,
    };
    use crate::ui::theme;
    use crate::{AppState, InstallOrigin, Settings};
    use eframe::egui;

    #[test]
    fn compact_card_descriptions_and_icons_exist_for_all_16_programs() {
        let apps = Settings::default().apps;
        assert_eq!(apps.len(), 16, "в каталоге 16 программ");
        for app in &apps {
            let short = short_card_description(&app.name);
            assert!(!short.trim().is_empty(), "пустое описание для {}", app.name);
            assert!(!short.contains('\n'), "описание не одной строкой: {short}");
            assert!(
                short.chars().count() <= 34,
                "слишком длинное описание карточки ({} символов): {short}",
                short.chars().count()
            );
            assert!(
                crate::bundled_icon_bytes(app).is_some(),
                "у {} должна быть встроенная иконка",
                app.name
            );
        }
        assert!(short_card_description("CustomGitHubApp").chars().count() > 5);
    }

    #[test]
    fn card_version_line_uses_real_pins_and_packages() {
        let apps = Settings::default().apps;
        let by_name = |name: &str| apps.iter().find(|a| a.name == name).unwrap();

        let word = by_name("WordCraft");
        assert_eq!(card_version_label(word, None), "Версия 0.21.0");
        let studio = by_name("NexoraStudio");
        assert_eq!(
            card_version_label(studio, Some("0.7.1")),
            "Версия 0.7.1",
            "версия из Cargo.toml берётся первой"
        );
        assert_eq!(card_version_label(studio, None), "Ветка main");
        assert_eq!(
            card_version_label(by_name("OBS Studio"), None),
            "Flatpak · Flathub"
        );
        assert_eq!(
            card_version_label(by_name("VLC"), None),
            format!("Пакет {}", crate::system_package(by_name("VLC")).unwrap())
        );
        if crate::binary_release_download(by_name("NexoraGrab")).is_some() {
            assert_eq!(
                card_version_label(by_name("NexoraGrab"), None),
                "Версия 0.2.0"
            );
        }
        for app in &apps {
            let label = card_version_label(app, None);
            assert!(!label.is_empty() && !label.contains('\n'));
            assert!(
                label.chars().count() <= 24,
                "слишком длинная строка версии на карточке: {label}"
            );
        }
    }

    #[test]
    fn main_button_labels_are_short_and_keep_confirmation_actions() {
        let apps = Settings::default().apps;
        let mut st = AppState::default();
        for app in &apps {
            st.origin = InstallOrigin::None;
            st.update = false;
            st.busy = false;
            let s_none = main_button_spec(app, &st, false, false);
            assert!(s_none.label.chars().count() <= 22, "{}", s_none.label);

            st.origin = InstallOrigin::External;
            st.external_path = Some(std::path::PathBuf::from("/home/u/.local/bin/x"));
            if crate::catalog_availability(app) == crate::CatalogAvailability::Available
                && crate::catalog_install_enabled(app)
                && !crate::is_external_catalog_app(app)
            {
                let s_ext = main_button_spec(app, &st, false, false);
                assert_eq!(
                    s_ext.action, 4,
                    "внешняя копия ведёт в подтверждение HubInstall"
                );
                assert!(s_ext.enabled);
            }
            st.external_path = None;
            st.origin = InstallOrigin::HubManaged;
            st.update = true;
            if crate::catalog_install_enabled(app)
                && crate::catalog_availability(app) == crate::CatalogAvailability::Available
            {
                let s_upd = main_button_spec(app, &st, false, true);
                assert_eq!(s_upd.action, 2);
                assert_eq!(s_upd.label, "Обновить");
            }
        }
    }

    #[test]
    fn cards_are_168px_tall_share_row_tops_and_show_12plus_at_1920() {
        for avail_w in [1872.0_f32, 952.0_f32] {
            let columns = theme::grid_columns(avail_w);
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    egui::pos2(0.0, 0.0),
                    egui::vec2(2000.0, 1600.0),
                )),
                ..Default::default()
            };
            let mut rects = Vec::new();
            let _ = ctx.run(input, |ctx| {
                egui::CentralPanel::default()
                    .frame(egui::Frame::new())
                    .show(ctx, |ui| {
                        ui.allocate_ui_with_layout(
                            egui::vec2(avail_w, 0.0),
                            egui::Layout::top_down(egui::Align::LEFT),
                            |grid_ui| {
                                let palette = theme::Palette::dark();
                                let items: Vec<usize> = (0..16).collect();
                                theme::left_grid(
                                    grid_ui,
                                    &items,
                                    columns,
                                    16.0,
                                    16.0,
                                    |cell_ui, _| {
                                        let outer = theme::card_frame(palette)
                                            .inner_margin(egui::Margin::same(12))
                                            .show(cell_ui, |ui| {
                                                allocate_card_inner_rect(ui);
                                            })
                                            .response
                                            .rect;
                                        rects.push(outer);
                                    },
                                );
                            },
                        );
                    });
            });
            assert_eq!(rects.len(), 16);
            for (i, r) in rects.iter().enumerate() {
                assert!(
                    (r.height() - theme::CARD_HEIGHT).abs() <= 0.5,
                    "высота карточки {i} равна {} вместо {}",
                    r.height(),
                    theme::CARD_HEIGHT
                );
            }
            let full_rows = 16 / columns;
            for row in 0..full_rows {
                for col in 1..columns {
                    let idx = row * columns + col;
                    assert!(
                        (rects[idx].top() - rects[row * columns].top()).abs() <= 0.5,
                        "карточки ряда {row} не стоят в линию"
                    );
                }
            }
            if columns == 4 {
                assert_eq!(theme::CARD_ICON_SIZE, 72.0);
                // 3 ряда (12 программ) при шаге ~184 px занимают около 536 px — легко помещаются в 1080 px.
                let third_row_bottom = rects[2 * columns + (columns - 1)].bottom() - rects[0].top();
                assert!(
                    third_row_bottom < 620.0,
                    "3 ряда по 4 карточки занимают {third_row_bottom:.1} px (нужно меньше 620 px)"
                );
            }
        }
    }
}
