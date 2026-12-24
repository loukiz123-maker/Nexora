use super::theme;
use crate::{system_package, AppEntry, AppState, Job, Nexora};
use eframe::egui;
use std::collections::{HashMap, HashSet, VecDeque};
use std::sync::atomic::Ordering;

struct DownloadActiveItem {
    log_key: String,
    title: String,
    status: String,
    tooltip: String,
    progress: Option<f32>,
    package_transaction: bool,
    app_name: Option<String>,
}

struct DownloadErrorItem {
    log_key: String,
    app_name: String,
    message: String,
}

struct DownloadView {
    active: Vec<DownloadActiveItem>,
    errors: Vec<DownloadErrorItem>,
    session_logs: Vec<String>,
}

fn matches_query(query: &str, parts: &[&str]) -> bool {
    if query.is_empty() {
        return true;
    }
    parts.iter().any(|part| part.to_lowercase().contains(query))
}

/// Собирает модель страницы «Загрузки» из реального состояния UI (без запуска команд):
/// активные задачи программ, установки системных пакетов (в том числе запущенные со вкладки «Система»),
/// ошибки и непустые журналы текущей сессии. Поиск применяется ко всем спискам.
fn build_download_view(
    apps: &[AppEntry],
    states: &HashMap<String, AppState>,
    pending_packages: &HashSet<String>,
    logs: &HashMap<String, VecDeque<String>>,
    search: &str,
) -> DownloadView {
    let query = search.trim().to_lowercase();
    let mut active: Vec<DownloadActiveItem> = Vec::new();
    let mut covered_packages: HashSet<String> = HashSet::new();

    for app in apps {
        let state = states.get(&app.name);
        let is_busy = state.is_some_and(|s| s.busy);
        let is_checking = state.is_some_and(|s| s.update_checking);
        let pkg = system_package(app);
        let pkg_pending = pkg.is_some_and(|name| pending_packages.contains(name));
        if !(is_busy || is_checking || pkg_pending) {
            continue;
        }

        covered_packages.insert(app.name.clone());
        if let Some(name) = pkg {
            covered_packages.insert(name.to_string());
        }

        let status = if is_busy {
            state
                .map(|s| s.status.as_str())
                .filter(|text| !text.trim().is_empty())
                .map(str::to_string)
                .unwrap_or_else(|| "Выполняется задача Hub…".to_string())
        } else if pkg_pending {
            match pkg {
                Some(name) => format!("Установка системного пакета «{name}»…"),
                None => "Установка системного пакета…".to_string(),
            }
        } else {
            "Проверка обновления источника Hub…".to_string()
        };

        if !matches_query(
            &query,
            &[app.name.as_str(), pkg.unwrap_or(""), status.as_str()],
        ) {
            continue;
        }

        let progress = if is_busy {
            state.map(|s| s.progress.clamp(0.0, 1.0))
        } else {
            None
        };
        let package_transaction = !is_busy && pkg_pending;
        let tooltip = if package_transaction || pkg_pending {
            format!(
                "{} · пакет {}\n{}\nПрогресс установки смотрите в «Журнале» задачи.",
                app.name,
                pkg.unwrap_or("—"),
                status
            )
        } else {
            format!("{}\n{}", app.name, status)
        };

        active.push(DownloadActiveItem {
            log_key: app.name.clone(),
            title: app.name.clone(),
            status,
            tooltip,
            progress,
            package_transaction,
            app_name: Some(app.name.clone()),
        });
    }

    let mut extra_packages: Vec<&String> = pending_packages
        .iter()
        .filter(|pkg| !covered_packages.contains(*pkg))
        .collect();
    extra_packages.sort_by_key(|pkg| pkg.to_lowercase());
    for pkg in extra_packages {
        if !matches_query(&query, &[pkg.as_str(), "системный пакет"]) {
            continue;
        }
        active.push(DownloadActiveItem {
            log_key: pkg.clone(),
            title: pkg.clone(),
            status: "Установка системного пакета…".to_string(),
            tooltip: format!(
                "Системный пакет {pkg} устанавливается пакетным менеджером.\nОтмена транзакции отключена, чтобы не повредить базу пакетов. Ход работ виден в «Журнале»."
            ),
            progress: None,
            package_transaction: true,
            app_name: None,
        });
    }
    active.sort_by(|a, b| a.title.to_lowercase().cmp(&b.title.to_lowercase()));

    let mut errors: Vec<DownloadErrorItem> = Vec::new();
    for app in apps {
        let Some(state) = states.get(&app.name) else {
            continue;
        };
        if !(state.error || state.update_error.is_some()) {
            continue;
        }
        let message = state
            .update_error
            .clone()
            .unwrap_or_else(|| state.status.clone());
        if !matches_query(&query, &[app.name.as_str(), message.as_str()]) {
            continue;
        }
        errors.push(DownloadErrorItem {
            log_key: app.name.clone(),
            app_name: app.name.clone(),
            message,
        });
    }
    errors.sort_by(|a, b| a.app_name.to_lowercase().cmp(&b.app_name.to_lowercase()));

    let mut session_logs: Vec<String> = logs
        .iter()
        .filter(|(key, lines)| {
            !lines.is_empty() && (query.is_empty() || key.to_lowercase().contains(&query))
        })
        .map(|(key, _)| key.clone())
        .collect();
    session_logs.sort_by(|a, b| a.to_lowercase().cmp(&b.to_lowercase()));

    DownloadView {
        active,
        errors,
        session_logs,
    }
}

fn paint_task_line(ui: &egui::Ui, rect: egui::Rect, text: &str, size: f32, color: egui::Color32) {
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

/// Страница «Загрузки»: реальные активные задачи Hub и системных пакетов, ошибки с переходами
/// на журнал или страницу программы и журналы текущей сессии. Никаких выдуманных процентов и
/// кнопок отмены у неотменяемых транзакций пакетного менеджера.
pub(crate) fn show(nexora: &mut Nexora, ui: &mut egui::Ui, palette: theme::Palette) {
    let view = build_download_view(
        &nexora.settings.apps,
        &nexora.states,
        &nexora.pending_packages,
        &nexora.logs,
        &nexora.search,
    );
    // Счётчик «Активные задачи» считает ТОЛЬКО реальные задачи установки/обновления/пакетов (view.active).
    // Проверка обновлений показывается отдельным блоком ниже — без дублирования и двойного подсчёта.
    let active_total = view.active.len();

    theme::top_down_left(ui, |ui| {
        ui.set_width(ui.available_width());
        let mut run_check = false;
        let mut open_logs_dir = false;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new("Загрузки")
                        .size(14.5)
                        .strong()
                        .color(palette.ink),
                )
                .truncate(),
            );
            ui.add_space(6.0);
            if theme::button(
                ui,
                "Проверить обновления",
                theme::ButtonStyle::Outline,
                !nexora.update_check.running,
                0.0,
            )
            .clicked()
            {
                run_check = true;
            }
            if theme::button(ui, "Папка журналов", theme::ButtonStyle::Outline, true, 0.0).clicked()
            {
                open_logs_dir = true;
            }
        });
        if run_check {
            nexora.request_update_check(None);
        }
        if open_logs_dir {
            let _ = nexora.enqueue_job(Job::OpenPath(nexora.paths.logs.clone()));
        }

        ui.add_space(14.0);
        theme::section_title(
            ui,
            palette,
            "Активные задачи",
            (active_total > 0).then_some(active_total),
        );
        ui.add_space(8.0);

        let mut clear_search = false;
        if active_total == 0 {
            theme::card_frame(palette).show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::top_down_left(ui, |ui| {
                    ui.horizontal(|ui| {
                        ui.label(
                            egui::RichText::new(egui_phosphor::regular::CHECK_CIRCLE)
                                .size(17.0)
                                .color(palette.success),
                        );
                        ui.add_space(4.0);
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(if nexora.search.trim().is_empty() {
                                    "Сейчас ничего не устанавливается и не обновляется"
                                } else {
                                    "По текущему поиску активных задач не найдено"
                                })
                                .size(13.0)
                                .color(palette.ink),
                            )
                            .wrap(),
                        );
                    });
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(if nexora.search.trim().is_empty() {
                                "Установки, сборки и обновления Hub выполняются в фоне и отображаются здесь. Ход и результат проверки обновлений — в блоке проверки ниже."
                            } else {
                                "Поиск также ищет по названию пакета — попробуйте сбросить строку поиска."
                            })
                            .size(12.0)
                            .color(palette.muted),
                        )
                        .wrap(),
                    );
                    if !nexora.search.trim().is_empty() {
                        ui.add_space(6.0);
                        if theme::button(
                            ui,
                            "Сбросить поиск",
                            theme::ButtonStyle::Outline,
                            true,
                            0.0,
                        )
                        .clicked()
                        {
                            clear_search = true;
                        }
                    }
                });
            });
        } else {
            for idx in 0..active_total {
                ui.push_id(("dl_active_row", idx), |ui| {
                    let item = &view.active[idx];
                    let inner_h = if item.progress.is_some() { 104.0 } else { 70.0 };
                    let cancel_token = item
                        .app_name
                        .as_deref()
                        .filter(|_| !item.package_transaction)
                        .and_then(|name| {
                            nexora
                                .operations
                                .token(name)
                                .map(|token| (name.to_string(), token.load(Ordering::Acquire)))
                        });

                    let mut open_log = false;
                    let mut cancel_clicked = false;
                    theme::card_frame(palette).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        let r = ui
                            .allocate_exact_size(
                                egui::vec2(ui.available_width().max(1.0), inner_h),
                                egui::Sense::hover(),
                            )
                            .0;

                        let icon = if item.package_transaction {
                            egui_phosphor::regular::PACKAGE
                        } else if item.progress.is_none() {
                            egui_phosphor::regular::ARROWS_CLOCKWISE
                        } else {
                            egui_phosphor::regular::DOWNLOAD_SIMPLE
                        };
                        ui.painter().text(
                            egui::pos2(r.left() + 10.0, r.top() + 18.0),
                            egui::Align2::CENTER_CENTER,
                            icon,
                            egui::FontId::proportional(18.0),
                            palette.accent,
                        );

                        let log_w = 104.0;
                        let cancel_w = 110.0;
                        let log_rect = egui::Rect::from_min_size(
                            egui::pos2(r.right() - log_w, r.top()),
                            egui::vec2(log_w, theme::BUTTON_HEIGHT),
                        );
                        let cancel_rect = cancel_token.as_ref().map(|_| {
                            egui::Rect::from_min_size(
                                egui::pos2(log_rect.left() - 8.0 - cancel_w, r.top()),
                                egui::vec2(cancel_w, theme::BUTTON_HEIGHT),
                            )
                        });
                        let first_btn_left = cancel_rect
                            .map(|rect| rect.left())
                            .unwrap_or(log_rect.left());
                        let title_right = (first_btn_left - 10.0).max(r.left() + 40.0);

                        paint_task_line(
                            ui,
                            egui::Rect::from_min_max(
                                egui::pos2(r.left() + 30.0, r.top()),
                                egui::pos2(title_right, r.top() + 36.0),
                            ),
                            &item.title,
                            13.5,
                            palette.ink,
                        );
                        let tip_resp = ui.interact(
                            egui::Rect::from_min_max(
                                egui::pos2(r.left(), r.top()),
                                egui::pos2(title_right, r.top() + 36.0),
                            ),
                            ui.id().with("title_tip"),
                            egui::Sense::hover(),
                        );
                        tip_resp.on_hover_text(&item.tooltip);

                        let mut log_btn_ui = ui.new_child(
                            egui::UiBuilder::new()
                                .id_salt("log_btn")
                                .max_rect(log_rect)
                                .layout(egui::Layout::top_down(egui::Align::LEFT)),
                        );
                        if theme::button(
                            &mut log_btn_ui,
                            "Журнал",
                            theme::ButtonStyle::Outline,
                            true,
                            log_rect.width(),
                        )
                        .clicked()
                        {
                            open_log = true;
                        }

                        if let (Some(crect), Some((_, already_canceling))) =
                            (cancel_rect, cancel_token.as_ref())
                        {
                            let mut cancel_btn_ui = ui.new_child(
                                egui::UiBuilder::new()
                                    .id_salt("cancel_btn")
                                    .max_rect(crect)
                                    .layout(egui::Layout::top_down(egui::Align::LEFT)),
                            );
                            if theme::button(
                                &mut cancel_btn_ui,
                                if *already_canceling {
                                    "Отмена…"
                                } else {
                                    "Отмена"
                                },
                                theme::ButtonStyle::Outline,
                                !*already_canceling,
                                crect.width(),
                            )
                            .clicked()
                            {
                                cancel_clicked = true;
                            }
                        }

                        let status_rect = egui::Rect::from_min_max(
                            egui::pos2(r.left(), r.top() + 40.0),
                            egui::pos2(r.right(), r.top() + 62.0),
                        );
                        paint_task_line(ui, status_rect, &item.status, 12.0, palette.muted);
                        ui.interact(
                            status_rect,
                            ui.id().with("status_tip"),
                            egui::Sense::hover(),
                        )
                        .on_hover_text(&item.status);

                        if let Some(frac) = item.progress {
                            let pct = (frac * 100.0).round() as u32;
                            ui.put(
                                egui::Rect::from_min_size(
                                    egui::pos2(r.left(), r.top() + 72.0),
                                    egui::vec2(r.width(), 22.0),
                                ),
                                egui::ProgressBar::new(frac)
                                    .animate(true)
                                    .fill(palette.progress_fill)
                                    .text(format!("{pct}%")),
                            );
                        }
                    });

                    if open_log {
                        nexora.show_logs = Some(item.log_key.clone());
                    }
                    if cancel_clicked {
                        if let Some((name, _)) = cancel_token {
                            if nexora.operations.cancel(&name) {
                                nexora.notice = format!(
                                    "Отмена «{}» запрошена: завершаются только дочерние процессы этой задачи Hub (её группа процессов). Запущенные программы пользователя не закрываются, ранее установленный файл сохраняется.",
                                    name
                                );
                            }
                        }
                    }
                });
            }
        }
        if clear_search {
            nexora.search.clear();
        }

        // ---------- Отдельный блок проверки обновлений (вне счётчика активных задач установки) ----------
        ui.add_space(16.0);
        theme::section_title(ui, palette, "Проверка обновлений", None);
        ui.add_space(8.0);
        if nexora.update_check.running {
            theme::card_frame(palette).show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::top_down_left(ui, |ui| {
                    let total = nexora.update_check.total;
                    let done = nexora.update_check.completed.min(total);
                    let frac = if total == 0 {
                        0.0
                    } else {
                        (done as f32 / total as f32).clamp(0.0, 1.0)
                    };
                    let current = if nexora.update_check.current.trim().is_empty() {
                        "Проверяется…".to_string()
                    } else {
                        format!("Проверяется: {}", nexora.update_check.current)
                    };
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(current).size(12.5).color(palette.ink),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);
                    ui.add(
                        egui::ProgressBar::new(frac)
                            .animate(true)
                            .fill(palette.progress_fill)
                            .text(format!("{done} из {total}")),
                    );
                    ui.add_space(8.0);
                    let mut stop_check = false;
                    if theme::button(
                        ui,
                        "Отменить проверку",
                        theme::ButtonStyle::Outline,
                        true,
                        180.0,
                    )
                    .clicked()
                    {
                        stop_check = true;
                    }
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new("Отмена останавливает только текущий запрос Hub `git ls-remote` к источнику: уже полученные результаты сохраняются, ещё не проверенные карточки получают «Пропущено» (не «Обновлено»). Запущенные программы не закрываются.")
                                .size(11.5)
                                .color(palette.muted),
                        )
                        .wrap(),
                    );
                    if stop_check {
                        nexora.cancel_running_update_check();
                    }
                });
            });
            ui.add_space(10.0);
        }
        super::updates::show_update_summary_panel(nexora, ui, palette);

        // Результаты последней проверки по карточкам из сохранённого отчёта Config/update-checks.json.
        if !nexora.update_reports.records.is_empty() {
            theme::section_title(ui, palette, "Результат", None);
            ui.add_space(6.0);
            theme::card_frame(palette).show(ui, |ui| {
                ui.set_width(ui.available_width());
                theme::top_down_left(ui, |ui| {
                    let query = nexora.search.trim().to_lowercase();
                    let mut ordered_names: Vec<String> = Vec::new();
                    for name in &nexora.update_reports.last_scope {
                        if nexora.update_reports.records.contains_key(name)
                            && !ordered_names.contains(name)
                        {
                            ordered_names.push(name.clone());
                        }
                    }
                    let mut rest: Vec<String> = nexora
                        .update_reports
                        .records
                        .keys()
                        .filter(|k| !ordered_names.contains(*k))
                        .cloned()
                        .collect();
                    rest.sort();
                    ordered_names.extend(rest);
                    let mut shown = 0usize;
                    for name in &ordered_names {
                        let Some(rec) = nexora.update_reports.records.get(name) else {
                            continue;
                        };
                        if !matches_query(&query, &[name.as_str(), rec.status.as_str(), rec.detail.as_str()]) {
                            continue;
                        }
                        shown += 1;
                        ui.add_space(4.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(name).size(13.0).strong().color(palette.ink));
                            ui.label(
                                egui::RichText::new(format!("— {}", rec.status))
                                    .size(12.5)
                                    .strong()
                                    .color(if rec.status == crate::update_state::STATUS_UP_TO_DATE {
                                        palette.success
                                    } else if rec.status == crate::update_state::STATUS_AVAILABLE {
                                        palette.warning
                                    } else if rec.status == crate::update_state::STATUS_ERROR {
                                        palette.danger
                                    } else {
                                        palette.muted
                                    }),
                            );
                            if rec.update_available {
                                ui.label(
                                    egui::RichText::new("· обновление доступно")
                                        .size(12.0)
                                        .color(palette.warning),
                                );
                            }
                        });
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(format!(
                                    "Канал: {} · ветка: {} · установленный SHA: {} · сервер SHA: {}",
                                    rec.channel,
                                    if rec.branch.is_empty() { "—" } else { rec.branch.as_str() },
                                    rec.installed_sha.as_deref().unwrap_or("неизвестен"),
                                    rec.remote_sha.as_deref().unwrap_or("не получен")
                                ))
                                .size(11.5)
                                .color(palette.muted)
                                .monospace(),
                            )
                            .wrap(),
                        );
                        ui.add(
                            egui::Label::new(
                                egui::RichText::new(&rec.detail).size(11.5).color(palette.muted),
                            )
                            .wrap(),
                        );
                        ui.add_space(4.0);
                    }
                    if shown == 0 {
                        ui.label(
                            egui::RichText::new("По текущему поиску записи результатов не найдены")
                                .size(12.0)
                                .color(palette.muted),
                        );
                    }
                });
            });
        }

        if !view.errors.is_empty() {
            ui.add_space(14.0);
            theme::section_title(ui, palette, "Ошибки", Some(view.errors.len()));
            ui.add_space(8.0);
            for (idx, err) in view.errors.iter().enumerate() {
                let mut open_log = false;
                let mut open_program = false;
                ui.push_id(("dl_error_card", idx), |ui| {
                    theme::card_frame(palette).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        theme::top_down_left(ui, |ui| {
                            ui.horizontal(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                                ui.label(
                                    egui::RichText::new(egui_phosphor::regular::WARNING_CIRCLE)
                                        .size(16.0)
                                        .color(palette.danger),
                                );
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&err.app_name)
                                            .size(13.5)
                                            .strong()
                                            .color(palette.ink),
                                    )
                                    .truncate(),
                                );
                            });
                            if !err.message.trim().is_empty() {
                                ui.add_space(4.0);
                                ui.add(
                                    egui::Label::new(
                                        egui::RichText::new(&err.message)
                                            .size(12.0)
                                            .color(palette.danger),
                                    )
                                    .wrap(),
                                );
                            }
                            ui.add_space(6.0);
                            ui.horizontal_wrapped(|ui| {
                                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                                if theme::button(
                                    ui,
                                    "Журнал",
                                    theme::ButtonStyle::Outline,
                                    true,
                                    0.0,
                                )
                                .clicked()
                                {
                                    open_log = true;
                                }
                                if theme::button(
                                    ui,
                                    "Страница программы",
                                    theme::ButtonStyle::Outline,
                                    true,
                                    0.0,
                                )
                                .clicked()
                                {
                                    open_program = true;
                                }
                            });
                        });
                    });
                });
                if open_log {
                    nexora.show_logs = Some(err.log_key.clone());
                }
                if open_program {
                    nexora.page = crate::ui::Tab::Apps;
                    nexora.selected_app = Some(err.app_name.clone());
                }
            }
        }

        if !view.session_logs.is_empty() {
            ui.add_space(14.0);
            let title = format!("Журналы задач этой сессии ({})", view.session_logs.len());
            theme::collapsible(ui, palette, "downloads_session_logs", &title, false, |ui| {
                let mut chosen: Option<String> = None;
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                    for key in &view.session_logs {
                        if theme::button(ui, key, theme::ButtonStyle::Outline, true, 0.0)
                            .on_hover_text(format!("Открыть журнал задачи «{key}»"))
                            .clicked()
                        {
                            chosen = Some(key.clone());
                        }
                    }
                });
                ui.add_space(4.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "Файлы журналов на диске лежат в папке Logs (Logs/<задача>/build.log).",
                        )
                        .size(11.5)
                        .color(palette.muted),
                    )
                    .wrap(),
                );
                if let Some(key) = chosen {
                    nexora.show_logs = Some(key);
                }
            });
        }

        ui.add_space(8.0);
    });
}

#[cfg(test)]
mod tests {
    use super::build_download_view;
    use crate::{AppEntry, AppState, CatalogAvailability};
    use std::collections::{HashMap, HashSet, VecDeque};

    fn app(name: &str, repo: &str) -> AppEntry {
        AppEntry {
            name: name.to_string(),
            repo: repo.to_string(),
            binary: name.to_string(),
            availability: CatalogAvailability::default(),
        }
    }

    fn state_busy(progress: f32) -> AppState {
        AppState {
            busy: true,
            progress,
            status: "Сборка…".to_string(),
            ..AppState::default()
        }
    }

    #[test]
    fn active_tasks_include_system_packages_and_deduplicate_app_packages() {
        let apps = vec![
            app("Synth", "https://github.com/example/synth"),
            app("PkgApp", "system://mypkg"),
        ];
        let mut states = HashMap::new();
        states.insert("Synth".to_string(), state_busy(0.25));

        let mut pending = HashSet::new();
        pending.insert("mypkg".to_string()); // связан с карточкой PkgApp
        pending.insert("yt-dlp".to_string()); // установлен со вкладки «Система», карточки в apps нет

        let view = build_download_view(&apps, &states, &pending, &HashMap::new(), "");
        let titles: Vec<&str> = view.active.iter().map(|t| t.title.as_str()).collect();
        // Без дублей: PkgApp уже покрывает mypkg, Synth идёт по названию, yt-dlp — отдельный пакет.
        assert_eq!(titles, vec!["PkgApp", "Synth", "yt-dlp"]);

        let pkg_row = &view.active[0];
        assert!(pkg_row.package_transaction);
        assert!(pkg_row.progress.is_none());

        let synth_row = &view.active[1];
        assert_eq!(synth_row.progress, Some(0.25));
        assert!(synth_row.app_name.is_some());

        let extra_row = &view.active[2];
        assert!(extra_row.package_transaction);
        assert!(extra_row.app_name.is_none());
        assert_eq!(extra_row.log_key, "yt-dlp");
    }

    #[test]
    fn errors_progress_and_logs_respect_search_and_dedup_not_needed() {
        let apps = vec![
            app("Alpha", "https://github.com/example/alpha"),
            app("Beta", "https://github.com/example/beta"),
        ];
        let mut states = HashMap::new();
        states.insert(
            "Alpha".to_string(),
            AppState {
                error: true,
                status: "Ошибка сети при клонировании".to_string(),
                ..AppState::default()
            },
        );
        states.insert(
            "Beta".to_string(),
            AppState {
                update_error: Some("GitHub rate limit".to_string()),
                status: "Старый статус".to_string(),
                ..AppState::default()
            },
        );
        let mut logs = HashMap::new();
        logs.insert("Alpha".to_string(), VecDeque::from(["line".to_string()]));
        logs.insert("Empty".to_string(), VecDeque::new());

        let view = build_download_view(&apps, &states, &HashSet::new(), &logs, "");
        assert!(view.active.is_empty());
        assert_eq!(view.errors.len(), 2);
        assert_eq!(view.errors[0].message, "Ошибка сети при клонировании");
        // Для Beta приоритет у реального текста update_error, как в прежней странице.
        assert_eq!(view.errors[1].message, "GitHub rate limit");
        assert_eq!(view.session_logs, vec!["Alpha".to_string()]);

        let filtered = build_download_view(&apps, &states, &HashSet::new(), &logs, "rate limit");
        assert_eq!(filtered.errors.len(), 1);
        assert_eq!(filtered.errors[0].app_name, "Beta");
        assert!(filtered.session_logs.is_empty());

        let filtered_pkg = build_download_view(
            &apps,
            &HashMap::new(),
            &HashSet::from(["ffmpeg".to_string()]),
            &HashMap::new(),
            "FFMPEG",
        );
        assert_eq!(filtered_pkg.active.len(), 1);
        assert_eq!(filtered_pkg.active[0].title, "ffmpeg");
    }
}
