use super::{theme, AppsFilter, AppsSort};
use crate::{
    build_hub_install_confirmation, card_install_channel_plan_text, card_origin_explanation,
    card_source_plan_preview, catalog_availability, catalog_block_reason, catalog_install_enabled,
    catalog_launch_enabled, craft_projects, flatpak_download, flatpak_ref,
    hub_install_version_label, installation_status_label, is_archived_catalog_app,
    is_external_catalog_app, launcher_ui, official_install_guide, official_source_url,
    paths_bin_note, programs_card_model, removable_hub_binary, source_branch,
    source_plan_display_text, system_package, AppEntry, CatalogAvailability, InstallOrigin, Job,
};

use eframe::egui;
use std::{path::PathBuf, sync::atomic::Ordering};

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

        let ready_to_update: Vec<AppEntry> = updatable_apps(nexora)
            .into_iter()
            .filter(|app| !nexora.states.get(&app.name).is_some_and(|state| state.busy))
            .collect();
        let update_all_tip = if ready_to_update.is_empty() {
            "Нет управляемых программ Hub с готовым к установке обновлением (нажмите «Проверить обновления»)"
                .to_string()
        } else {
            format!("Обновить управляемые программы Hub ({})", ready_to_update.len())
        };
        if theme::button_with_tooltip(
            ui,
            "Обновить всё",
            theme::ButtonStyle::Primary,
            !ready_to_update.is_empty(),
            0.0,
            Some(update_all_tip),
        )
        .clicked()
        {
            for app in ready_to_update {
                if nexora.enqueue_job(Job::Update(app.clone())) {
                    let state = nexora.states.entry(app.name.clone()).or_default();
                    state.busy = true;
                    state.error = false;
                    state.status = "Обновление…".into();
                }
            }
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

impl crate::Nexora {
    pub(crate) fn app_card(&mut self, ui: &mut egui::Ui, app: AppEntry) {
        if is_archived_catalog_app(&app) {
            return;
        } // Архивные записи выводятся только в отдельном списке внизу «Программ».
        let state = self.states.get(&app.name).cloned().unwrap_or_default();
        let palette = launcher_ui::Palette::dark();
        let availability = catalog_availability(&app);
        let install_enabled = catalog_install_enabled(&app);
        let package_pending =
            system_package(&app).is_some_and(|package| self.pending_packages.contains(package));
        let source_exists =
            source_branch(&app).is_some() && self.paths.app(&app).join("Cargo.toml").is_file();
        let hub_managed = state.origin == InstallOrigin::HubManaged;
        let verified_installed = matches!(
            state.origin,
            InstallOrigin::HubManaged | InstallOrigin::Flatpak | InstallOrigin::SystemPackage
        );
        let model = programs_card_model(&app, &state);
        let card = egui::Frame::new()
            .fill(palette.raised)
            .stroke(egui::Stroke::new(1.0_f32, palette.line))
            .corner_radius(5.0)
            .inner_margin(12.0)
            .show(ui, |ui| {
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 28.0).max(0.0));
                        ui.horizontal(|ui| {
                            ui.add(egui::Label::new(egui::RichText::new(model.title.as_str()).size(18.0).strong().color(palette.ink)).truncate());
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                ui.menu_button("Меню", |ui| {
                                    if ui.button("Информация о программе").clicked() { let _ = self.enqueue_job(Job::InspectApp(app.clone())); ui.close_menu(); }
                                    let launch_source_ready = catalog_launch_enabled(&app) && verified_installed;
                                    if ui.add_enabled(!state.busy && launch_source_ready, egui::Button::new("Запустить (из источника карточки)")).clicked() { let _ = self.enqueue_job(Job::Launch(app.clone())); ui.close_menu(); }
                                    if !is_external_catalog_app(&app) {
                                        if ui.add_enabled(hub_managed && !state.busy && install_enabled && source_branch(&app).is_some() && !self.update_check.running, egui::Button::new("Проверить обновление из ветки источника")).clicked() { self.request_update_check(Some(app.clone())); ui.close_menu(); }
                                        if ui.add_enabled(hub_managed && !state.busy && install_enabled, egui::Button::new("Обновить / пересобрать версию Hub в Bin/")).clicked() {
                                            if self.enqueue_job(Job::Update(app.clone())) { let state = self.states.entry(app.name.clone()).or_default(); state.busy = true; state.error = false; state.status = "Обновление из источника карточки…".into(); }
                                            ui.close_menu();
                                        }
                                    }
                                    if !is_external_catalog_app(&app) {
                                        if ui.add_enabled(source_exists && !state.busy && install_enabled, egui::Button::new("Пересобрать с нуля в Bin/")).clicked() {
                                            if self.enqueue_job(Job::CleanBuild(app.clone())) { let state = self.states.entry(app.name.clone()).or_default(); state.busy = true; state.error = false; state.status = "Очистка и сборка источника карточки…".into(); }
                                            ui.close_menu();
                                        }
                                        if ui.add_enabled(source_exists, egui::Button::new("Открыть папку исходников Hub")).clicked() { let _ = self.enqueue_job(Job::OpenApp(app.clone())); ui.close_menu(); }
                                    }
                                    if craft_projects::is_craft_app_name(&app.name) {
                                        if ui.button("Открыть папку программы в Craft Projects (не Projects/)").clicked() { let _ = self.enqueue_job(Job::OpenProject(app.clone())); ui.close_menu(); }
                                        if ui.button("Перейти на вкладку «Craft Projects»").clicked() { self.page = crate::ui::Tab::Projects; self.projects_tab = crate::ui::ProjectsTab::Craft; ui.close_menu(); }
                                    } else if !is_external_catalog_app(&app) {
                                        if ui.button("Открыть папку проектов Nexora (только если уже существует)").clicked() { let _ = self.enqueue_job(Job::OpenProject(app.clone())); ui.close_menu(); }
                                    }
                                    if ui.add_enabled(!state.busy && hub_managed && !is_external_catalog_app(&app), egui::Button::new("Создать ярлык версии Hub в меню приложений")).clicked() { if self.enqueue_job(Job::Shortcut(app.clone())) { self.notice = "Создаётся ярлык управляемой версии Hub (Bin/)…".into(); } ui.close_menu(); }
                                    if ui.button("Показать журнал").clicked() { self.show_logs = Some(app.name.clone()); ui.close_menu(); }
                                    if ui.button("Подробный план источника (без установки)").clicked() {
                                        match card_source_plan_preview(&app, &self.paths, state.origin, state.external_path.as_deref().or(state.origin_path.as_deref()), &self.channel_prefs) {
                                            Ok(plan) => { self.source_plans.insert(app.name.clone(), source_plan_display_text(&plan)); }
                                            Err(err) => { self.source_plans.insert(app.name.clone(), format!("План источника заблокирован (установка отключена): {}", err.explanation)); }
                                        }
                                        ui.close_menu();
                                    }
                                    if ui.add_enabled(!state.busy && hub_managed && removable_hub_binary(&self.paths, &app).is_some(), egui::Button::new("Удалить программу (только версию Hub из Bin/)")).clicked() {
                                        if self.enqueue_job(Job::Remove(app.clone())) { let state = self.states.entry(app.name.clone()).or_default(); state.busy = true; state.error = false; state.status = "Удаление управляемой копии из Bin/…".into(); }
                                        ui.close_menu();
                                    }
                                    if let Some(url) = official_source_url(&app) {
                                        ui.separator();
                                        if ui.button("Официальный источник ↗").clicked() { let _ = self.enqueue_job(Job::OpenPath(PathBuf::from(url))); ui.close_menu(); }
                                    }
                                    if let Some(url) = official_install_guide(&app) {
                                        let label = if flatpak_ref(&app).is_some() { "Страница в Flathub ↗" } else { "Страница релиза ↗" };
                                        if ui.button(label).clicked() { let _ = self.enqueue_job(Job::OpenPath(PathBuf::from(url))); ui.close_menu(); }
                                    }
                                });
                            });
                        });
                        ui.add(egui::Label::new(egui::RichText::new(model.description.as_str()).size(12.0).color(palette.muted)).wrap());
                    });
                });

                ui.add_space(12.0);
                ui.horizontal_wrapped(|ui| {
                    let status = model.status_text.as_str();
                    let status_color = if verified_installed { palette.success }
                        else if state.origin == InstallOrigin::External || availability == CatalogAvailability::InDevelopment || availability == CatalogAvailability::SourceUnverified { palette.warning }
                        else { palette.muted };
                    egui::Frame::new().fill(palette.sunken).corner_radius(5.0).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
                        ui.label(egui::RichText::new(status).size(11.0).strong().color(status_color));
                    });
                    ui.label(egui::RichText::new(model.source_text.as_str()).size(11.0).color(palette.muted));
                    if state.update && hub_managed { ui.label(egui::RichText::new("Есть обновление").size(11.0).strong().color(palette.warning)); }
                });

                debug_assert!(!model.shows_image_icon, "app_card is strictly text-only (icons live only in menu shortcuts)");
                let explanation = card_origin_explanation(&app, state.origin, state.origin_path.as_deref());
                if !explanation.is_empty() {
                    ui.add_space(4.0);
                    let exp_color = if state.origin == InstallOrigin::External { palette.warning } else { palette.muted };
                    ui.add(egui::Label::new(egui::RichText::new(&explanation).size(11.0).color(exp_color)).wrap());
                }
                if state.origin == InstallOrigin::HubManaged && source_branch(&app).is_some() && !state.last_commit.is_empty() {
                    ui.label(egui::RichText::new(format!("Дата последнего коммита управляемого клона исходников Hub (Apps/{}): {}", app.name, state.last_commit)).size(10.5).color(palette.muted).monospace());
                }

                if let Some(ext) = &state.external_path {
                    if state.origin != InstallOrigin::External {
                        ui.add_space(4.0);
                        ui.add(egui::Label::new(egui::RichText::new(format!("Также на диске найден внешний файл {} — Hub его не ставил, из карточки не запускает и при установке/удалении версии Hub не удаляет.", ext.display())).size(10.8).color(palette.warning)).wrap());
                    } else if !is_external_catalog_app(&app) && install_enabled {
                        ui.add_space(4.0);
                        ui.add(egui::Label::new(egui::RichText::new(format!("Удаление через Hub удаляет ТОЛЬКО управляемый файл в {} (сейчас отсутствует), ярлык Hub с меткой X-Nexora-Card и его значок в ~/.local/share/icons/nexora-hub. Файл {} НЕ удаляется.", paths_bin_note(&self.paths, &app), ext.display())).size(10.8).color(palette.muted)).wrap());
                    }
                }

                if state.busy {
                    ui.add_space(9.0);
                    ui.horizontal(|ui| {
                        let bar_width = (ui.available_width() - 78.0).max(80.0);
                        ui.add_sized([bar_width, 24.0], egui::ProgressBar::new(state.progress).animate(true).text(&state.status));
                        let canceling = self.operations.token(&app.name).is_some_and(|token| token.load(Ordering::Acquire));
                        if ui.add_enabled(!canceling, egui::Button::new(if canceling { "Отмена…" } else { "Отменить" })).clicked() {
                            if self.operations.cancel(&app.name) { self.notice = format!("Отмена {} запрошена; уже работающие процессы не закрываются", app.name); }
                        }
                    });
                }
                if state.update_checking { ui.add(egui::ProgressBar::new(0.45).animate(true).text("Проверка обновлений источника Hub…")); }
                if let Some(error) = &state.update_error {
                    ui.label(egui::RichText::new(error).size(11.0).color(palette.danger));
                }
                let reason = catalog_block_reason(&app);
                if !reason.is_empty() && !state.error {
                    ui.add_space(4.0);
                    ui.add(egui::Label::new(egui::RichText::new(&reason).size(11.5).color(palette.warning)).wrap());
                }
                if state.error {
                    ui.add(egui::Label::new(egui::RichText::new(&state.status).size(11.5).color(palette.danger)).wrap());
                    ui.add(egui::Label::new(egui::RichText::new("Подробный журнал: меню «…» → «Показать журнал»").size(10.5).color(palette.muted)).wrap());
                }

                ui.add_space(10.0);
                let source_plan_text = card_install_channel_plan_text(&app, &self.paths, &self.channel_prefs, state.origin, state.external_path.as_deref().or(state.origin_path.as_deref()));
                egui::Frame::new().fill(palette.sunken).corner_radius(6.0).inner_margin(8.0).show(ui, |ui| {
                    ui.add(egui::Label::new(egui::RichText::new(&source_plan_text).size(10.8).color(palette.muted)).wrap());
                    if let Some(detail) = self.source_plans.get(&app.name) {
                        ui.add_space(4.0);
                        ui.add(egui::Label::new(egui::RichText::new(detail).size(10.6).color(palette.ink)).wrap());
                    }
                });
                ui.add_space(8.0);
                let has_external_copy = !is_external_catalog_app(&app) && (state.external_path.is_some() || state.origin == InstallOrigin::External);
                let (label, enabled, action) = if state.busy || package_pending {
                    ("Подготовка…".to_string(), false, 0u8)
                } else if is_archived_catalog_app(&app) || availability != CatalogAvailability::Available {
                    (installation_status_label(&app, state.origin).to_string(), false, 0)
                } else if state.update && hub_managed && install_enabled {
                    ("Обновить версию Hub".to_string(), true, 2)
                } else if verified_installed {
                    ("Открыть".to_string(), catalog_launch_enabled(&app), 3)
                } else if install_enabled {
                    if has_external_copy {
                        (hub_install_version_label(&app), true, 4) // окно подтверждения HubInstallConfirmation
                    } else if !is_external_catalog_app(&app) && source_exists && source_branch(&app).is_some() {
                        ("Собрать из источника карточки в Bin/".to_string(), true, 5)
                    } else {
                        ("Установить".to_string(), true, 6)
                    }
                } else {
                    ("Недоступно".to_string(), false, 0)
                };
                let button_width = ui.available_width();
                let button = egui::Button::new(egui::RichText::new(label).size(13.0).strong())
                    .min_size(egui::vec2(button_width, 38.0))
                    .fill(if enabled { palette.action } else { palette.sunken })
                    .corner_radius(6.0);
                if ui.add_enabled(enabled, button).clicked() {
                    match action {
                        2 => {
                            if self.enqueue_job(Job::Update(app.clone())) {
                                let st = self.states.entry(app.name.clone()).or_default();
                                st.busy = true; st.error = false; st.status = "Обновление управляемой копии Hub…".into();
                            }
                        }
                        3 => { let _ = self.enqueue_job(Job::Launch(app.clone())); }
                        4 => {
                            let ext = state.external_path.clone().or_else(|| state.origin_path.clone());
                            self.confirm_hub_install = Some(build_hub_install_confirmation(&app, &self.paths, ext));
                        }
                        5 => {
                            if self.enqueue_job(Job::Build(app.clone())) {
                                let st = self.states.entry(app.name.clone()).or_default();
                                st.busy = true; st.error = false; st.status = "Сборка из источника карточки…".into();
                            }
                        }
                        6 => {
                            if let Some(package) = system_package(&app) {
                                self.request_package_confirmation(package, &app.name);
                            } else {
                                let status = if flatpak_download(&app).is_some() || flatpak_ref(&app).is_some() { "Загрузка официального Flatpak…" } else { "Получение исходников из источника карточки…" };
                                if self.enqueue_job(Job::Install(app.clone())) {
                                    let st = self.states.entry(app.name.clone()).or_default();
                                    st.busy = true; st.error = false; st.status = status.into();
                                }
                            }
                        }
                        _ => {}
                    }
                }
            });
        if card.response.hovered() {
            ui.painter().rect_stroke(
                card.response.rect,
                5.0,
                egui::Stroke::new(1.0_f32, palette.accent),
                egui::StrokeKind::Inside,
            );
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
