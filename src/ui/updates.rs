//! UI for unified update checks, batch update plan confirmation and Remove confirmation.
//! UI renders state and calls `Nexora` methods / enqueues checked jobs; logic lives in
//! `src/update_state.rs`, `src/app_sources.rs` and `src/main.rs`.

use super::theme;
use crate::app_sources;
use crate::update_state::{self, STATUS_AVAILABLE, STATUS_ERROR, STATUS_UP_TO_DATE};
use crate::{installation_status_label, relative_time, removable_hub_binary};
use crate::{AppEntry, InstallOrigin, Job};
use eframe::egui;
use std::time::{Duration, UNIX_EPOCH};

fn short_sha(sha: Option<&str>) -> String {
    match sha.map(str::trim).filter(|s| !s.is_empty()) {
        Some(s) => s.chars().take(12).collect(),
        None => "неизвестен".to_string(),
    }
}

fn last_check_text(ts: Option<u64>) -> String {
    ts.map(|secs| relative_time(Some(UNIX_EPOCH + Duration::from_secs(secs))))
        .unwrap_or_else(|| "ещё не выполнялась".to_string())
}

fn status_color(palette: theme::Palette, status: &str) -> egui::Color32 {
    match status {
        STATUS_UP_TO_DATE => palette.success,
        STATUS_AVAILABLE => palette.warning,
        STATUS_ERROR => palette.danger,
        _ => palette.muted,
    }
}

/// Блок счётчиков последней проверки и быстрые кнопки проверки/отмены (список программ и «Загрузки»).
pub(crate) fn show_update_summary_panel(
    nexora: &mut crate::Nexora,
    ui: &mut egui::Ui,
    palette: theme::Palette,
) {
    // Сводка показывается на «Загрузках» ровно один раз и только для завершённой проверки:
    // во время работы прогресс и кнопка отмены показаны в одном отдельном блоке «Проверка обновлений»,
    // поэтому кнопки и прогресс здесь не дублируются.
    if nexora.update_check.running {
        return;
    }
    let summary = nexora.update_reports.summary.clone();
    let last_ts = nexora.update_reports.last_finished_at;
    let has_finished_summary =
        summary.finished || summary.total > 0 || !nexora.update_reports.records.is_empty();
    if !has_finished_summary {
        return;
    }

    theme::card_frame(palette).show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::top_down_left(ui, |ui| {
            theme::section_title(
                ui,
                palette,
                "Сводка последней проверки обновлений (сохранена между запусками)",
                None,
            );
            ui.add_space(4.0);
            for line in summary.counter_lines() {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(line).size(12.0).color(palette.ink),
                    )
                    .wrap(),
                );
            }
            ui.add_space(3.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!(
                        "Последняя проверка: {}. «Пропущено» — не установлена версия Hub в Bin/, неизвестен установленный SHA или отмена (SHA не выдумывается). «Источник не поддерживается» — Flatpak, релиз с проверкой SHA-256, системный пакет или карточка без проверенного Git-источника.",
                        last_check_text(last_ts)
                    ))
                    .size(11.5)
                    .color(palette.muted),
                )
                .wrap(),
            );
            if summary.cancelled {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new("Последняя проверка была остановлена пользователем — частичные результаты показаны как есть, «Обновлено» не выдумывалось.")
                            .size(11.5)
                            .color(palette.warning),
                    )
                    .wrap(),
                );
            }
        });
    });
    ui.add_space(10.0);
}

/// Блок точных полей проверки обновлений на странице программы: канал, ref, источник, SHA установленной
/// версии, целевой SHA на сервере, статус, причина, кнопки проверки и удаления версии Hub (с подтверждением).
pub(crate) fn show_program_update_panel(
    nexora: &mut crate::Nexora,
    ui: &mut egui::Ui,
    palette: theme::Palette,
    app: &AppEntry,
) {
    let state = nexora.states.get(&app.name).cloned().unwrap_or_default();
    let supports_git_choice = app_sources::supports_source_choice(app);
    let selection = nexora.app_sources.selection_for(app);
    let rec_for_sel = nexora.update_reports.records.get(&app.name).filter(|rec| {
        if supports_git_choice {
            rec.matches_source(&selection.repo_url, &selection.branch)
        } else {
            true
        }
    });

    let hub_managed = state.origin == InstallOrigin::HubManaged;
    let installed_line = if hub_managed {
        match nexora.app_sources.installed.get(&app.name) {
            Some(rec) if crate::is_valid_commit_sha(&rec.commit_sha) => format!(
                "{} (ветка/ref «{}», источник {}) — записан в app-sources.json при успешной установке в Bin/",
                rec.commit_sha, rec.branch, rec.repo_url
            ),
            _ => format!(
                "неизвестен (бинарник {} есть в Bin/, но проверенной записи его SHA в app-sources.json нет — Hub его не выдумывает)",
                app.binary
            ),
        }
    } else if matches!(
        state.origin,
        InstallOrigin::Flatpak | InstallOrigin::SystemPackage
    ) {
        "не применимо: установлен пакет Flatpak/системный пакет, а не копия Hub в Bin/ (SHA пакета Hub не приписывает)".to_string()
    } else if state.origin == InstallOrigin::External {
        "неизвестен для внешней копии (~/.local/bin и др.): внешняя копия не ставилась Hub, её SHA Hub не приписывает и «Обновлено» не пишет".to_string()
    } else {
        "программа не установлена в управляемой папке Hub Bin/".to_string()
    };

    let (channel_text, ref_text, source_label, source_url) = if supports_git_choice {
        (
            selection.channel_name(),
            selection.branch.clone(),
            selection.source_label(),
            selection.repo_url.clone(),
        )
    } else {
        (
            crate::catalog_source_kind_label(app).to_string(),
            crate::source_branch(app)
                .map(str::to_string)
                .unwrap_or_else(|| "не Git-ветка (пакетный/релизный источник)".to_string()),
            crate::catalog_source_kind_label(app).to_string(),
            app.repo.clone(),
        )
    };

    let target_remote_line = if let Some(rec) = rec_for_sel {
        match &rec.remote_sha {
            Some(sha) => format!(
                "{} (получен git ls-remote в проверке — {status})",
                sha,
                status = rec.status
            ),
            None => format!("не получен ({})", rec.status),
        }
    } else {
        "ещё не получен в текущем канале/ветке — нажмите «Проверить обновление» (без сети целевой SHA не угадывается)".to_string()
    };

    let status_text = if state.update_checking {
        update_state::STATUS_CHECKING.to_string()
    } else {
        rec_for_sel
            .map(|r| r.status.clone())
            .unwrap_or_else(|| "ещё не проверялось".to_string())
    };
    let detail_text = rec_for_sel
        .map(|r| r.detail.clone())
        .or_else(|| update_state::unsupported_source_reason(app))
        .unwrap_or_else(|| {
            "Результатов проверки для этой программы ещё нет — нажмите «Проверить обновление»."
                .to_string()
        });
    let status_color_val = if state.update_checking {
        palette.accent
    } else if rec_for_sel.is_some() {
        status_color(palette, &status_text)
    } else {
        palette.muted
    };

    let can_remove_hub = hub_managed && removable_hub_binary(&nexora.paths, app).is_some();
    let running_check = nexora.update_check.running || state.update_checking;
    let mut do_check = false;
    let mut do_cancel = false;
    let mut do_remove = false;

    theme::card_frame(palette).show(ui, |ui| {
        ui.set_width(ui.available_width());
        theme::top_down_left(ui, |ui| {
            theme::section_title(ui, palette, "Статус проверки обновлений и установленная версия", None);
            ui.add_space(6.0);
            ui.horizontal_wrapped(|ui| {
                ui.label(egui::RichText::new("Статус проверки: ").size(13.0).color(palette.muted));
                ui.label(egui::RichText::new(&status_text).size(13.5).strong().color(status_color_val));
            });
            let rows = [
                ("Канал / источник карточки".to_string(), format!("{channel_text} — {source_label}")),
                ("Ветка / ref".to_string(), ref_text),
                ("Источник (URL / запись)".to_string(), source_url),
                (
                    "Статус установки".to_string(),
                    installation_status_label(app, state.origin).to_string(),
                ),
                ("SHA установленной версии (Bin/ Hub)".to_string(), installed_line),
                (
                    "SHA локального клона (только справочно)".to_string(),
                    if state.local_sha.trim().is_empty() {
                        "клон выбранной ветки локально ещё не создан — и не используется как «установленная версия»".to_string()
                    } else {
                        format!("{} — этот SHA локального клона НЕ сравнивается с сервером вместо установленной версии", state.local_sha)
                    },
                ),
                ("Целевой SHA на сервере (выбранная ветка)".to_string(), target_remote_line),
            ];
            for (label, value) in rows {
                ui.add_space(3.0);
                ui.add(
                    egui::Label::new(egui::RichText::new(label).size(12.0).color(palette.muted))
                        .wrap(),
                );
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(value).size(12.5).color(palette.ink).monospace(),
                    )
                    .wrap(),
                );
            }
            ui.add_space(6.0);
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!("Причина / детали: {detail_text}")).size(12.5).color(palette.ink),
                )
                .wrap(),
            );
            ui.add(
                egui::Label::new(
                    egui::RichText::new(format!(
                        "Последняя проверка этой записи: {}",
                        last_check_text(rec_for_sel.and_then(|r| r.checked_at).or(nexora.update_reports.last_finished_at))
                    ))
                    .size(11.5)
                    .color(palette.muted),
                )
                .wrap(),
            );

            ui.add_space(10.0);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = egui::vec2(8.0, 8.0);
                if theme::button(
                    ui,
                    "Проверить обновление",
                    theme::ButtonStyle::Outline,
                    !nexora.update_check.running,
                    210.0,
                )
                .on_hover_text("Проверяет выбранный источник (или точно объяснит «Пропущено» / «Источник не поддерживается»), не меняя канал и источник")
                .clicked()
                {
                    do_check = true;
                }
                if theme::button(
                    ui,
                    "Отменить проверку",
                    theme::ButtonStyle::Outline,
                    running_check || nexora.update_check.running,
                    190.0,
                )
                .clicked()
                {
                    do_cancel = true;
                }
                if theme::button(
                    ui,
                    "Удалить версию Hub (только Bin/)…",
                    theme::ButtonStyle::Danger,
                    can_remove_hub && !state.busy,
                    270.0,
                )
                .on_hover_text("Открывает окно подтверждения удаления только управляемого бинарника из Bin/ Hub с очисткой записи установленного SHA")
                .clicked()
                {
                    do_remove = true;
                }
            });
        });
    });

    if do_check {
        nexora.request_update_check(Some(app.clone()));
    }
    if do_cancel {
        nexora.cancel_running_update_check();
    }
    if do_remove {
        nexora.confirm_remove = Some(app.name.clone());
    }
}

/// Модальные окна «Обновить всё» (построчный план с подтверждением) и Remove (подтверждение).
/// Вызывается один раз в конце `Nexora::update`.
pub(crate) fn show_dialogs(
    nexora: &mut crate::Nexora,
    ctx: &egui::Context,
    palette: theme::Palette,
) {
    // ---------- 1. «Обновить всё» — построчный план с подтверждением ----------
    if nexora.batch_update_plan_open {
        let mut open = true;
        let mut confirm_clicked = false;
        let mut cancel_plan_clicked = false;
        let rows_preview = nexora.batch_update_plan.clone();
        let loading = nexora.batch_update_plan_loading;
        let ready_count = rows_preview
            .iter()
            .filter(|row| row.will_update && row.confirm.is_some())
            .count();
        let has_preview_branch = rows_preview.iter().any(|row| {
            row.channel_name == "Preview" || row.branch == app_sources::STUDIO_PREVIEW_BRANCH
        });
        let mut running_notes: Vec<String> = Vec::new();
        for row in rows_preview.iter().filter(|r| r.will_update) {
            let binary_name = row
                .confirm
                .as_ref()
                .map(|c| c.binary.as_str())
                .unwrap_or_else(|| {
                    nexora
                        .settings
                        .apps
                        .iter()
                        .find(|a| a.name == row.app_name)
                        .map(|a| a.binary.as_str())
                        .unwrap_or("")
                });
            if let Some(w) = update_state::running_warning(&row.app_name, binary_name) {
                running_notes.push(w);
            }
        }

        egui::Window::new("План «Обновить всё» — построчный план и подтверждение")
            .open(&mut open)
            .collapsible(false)
            .default_width(840.0)
            .resizable(true)
            .show(ctx, |ui| {
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "Ниже — точный план по каждой программе ДО запуска какой-либо сборки. Обновляются только отмеченные строки «Обновить» — только версии Hub в Bin/, только после успешной сборки проверенного Cargo-пакета и бинарника, атомарно с бэкапом и откатом. Частичная ошибка одной программы НЕ останавливает остальные — каждая ставится отдельной независимой задачей.",
                        )
                        .size(12.5)
                        .color(palette.ink),
                    )
                    .wrap(),
                );
                ui.add_space(8.0);

                if loading {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new("Получаю актуальные целевые SHA выбранных веток на сервере (git ls-remote с таймаутом, без переключения каналов)…")
                                .size(13.0)
                                .color(palette.accent),
                        )
                        .wrap(),
                    );
                    ui.add_space(6.0);
                    ui.add(egui::ProgressBar::new(0.5).animate(true).fill(palette.progress_fill));
                } else {
                    egui::ScrollArea::vertical().max_height(420.0).show(ui, |ui| {
                        ui.set_width(ui.available_width());
                        for (idx, row) in rows_preview.iter().enumerate() {
                            ui.push_id(("batch_plan_row", idx), |ui| {
                                theme::card_frame(palette).show(ui, |ui| {
                                    ui.set_width(ui.available_width());
                                    theme::top_down_left(ui, |ui| {
                                        let tag = if row.will_update {
                                            "ОБНОВИТЬ"
                                        } else {
                                            "ПРОПУСТИТЬ"
                                        };
                                        let col = if row.will_update {
                                            palette.accent
                                        } else {
                                            palette.muted
                                        };
                                        ui.horizontal_wrapped(|ui| {
                                            ui.label(
                                                egui::RichText::new(&row.app_name)
                                                    .size(14.0)
                                                    .strong()
                                                    .color(palette.ink),
                                            );
                                            ui.label(egui::RichText::new(tag).size(12.5).strong().color(col));
                                        });
                                        for line in [
                                            format!("Канал: {} · метка источника: {}", row.channel_name, row.source_label),
                                            format!("Ветка / ref: {}", row.branch),
                                            format!("Источник (URL): {}", row.repo_url),
                                            format!(
                                                "SHA установленной версии: {} · целевой SHA выбранной ветки на сервере: {}",
                                                row.installed_sha.as_deref().unwrap_or("неизвестен"),
                                                row.remote_sha.as_deref().unwrap_or("не получен")
                                            ),
                                        ] {
                                            ui.add(
                                                egui::Label::new(
                                                    egui::RichText::new(line).size(12.0).monospace().color(palette.ink),
                                                )
                                                .wrap(),
                                            );
                                        }
                                        ui.add_space(2.0);
                                        ui.add(
                                            egui::Label::new(
                                                egui::RichText::new(&row.plan_text).size(12.0).color(palette.muted),
                                            )
                                            .wrap(),
                                        );
                                    });
                                });
                            });
                            ui.add_space(4.0);
                        }
                    });
                }

                if has_preview_branch {
                    ui.add_space(6.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!("Предупреждение Preview: {}", app_sources::studio_preview_warning()))
                                .size(12.0)
                                .strong()
                                .color(palette.warning),
                        )
                        .wrap(),
                    );
                }
                for note in &running_notes {
                    ui.add_space(4.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(note).size(12.0).color(palette.warning),
                        )
                        .wrap(),
                    );
                }

                ui.add_space(8.0);
                ui.add(
                    egui::Label::new(
                        egui::RichText::new(
                            "Внешние файлы (~/.local/bin, /usr/bin, Flatpak, системные пакеты), проекты и данные пользователя не перезаписываются и не удаляются. Грязный клон с локальными изменениями отслеживаемых файлов НЕ сбрасывается (сборка останавливается с причиной). Запущенные экземпляры программ не закрываются. Fallback на main при ошибке сети/ветки/SHA/сборки отсутствует.",
                        )
                        .size(11.5)
                        .color(palette.muted),
                    )
                    .wrap(),
                );
                ui.add_space(10.0);
                ui.horizontal_wrapped(|ui| {
                    ui.spacing_mut().item_spacing = egui::vec2(10.0, 8.0);
                    let label = if ready_count == 1 {
                        "Подтверждаю план — обновить (1 программу)".to_string()
                    } else {
                        format!("Подтверждаю план — обновить ({ready_count})")
                    };
                    if theme::button(
                        ui,
                        &label,
                        theme::ButtonStyle::Primary,
                        !loading && ready_count > 0,
                        320.0,
                    )
                    .on_hover_text("Запускает установку ТОЛЬКО строк с пометкой «ОБНОВИТЬ» по точному SHA из плана")
                    .clicked()
                    {
                        confirm_clicked = true;
                    }
                    if theme::button(
                        ui,
                        "Отмена (ничего не менять)",
                        theme::ButtonStyle::Outline,
                        true,
                        220.0,
                    )
                    .clicked()
                    {
                        cancel_plan_clicked = true;
                    }
                });
            });

        if confirm_clicked {
            let confirms: Vec<app_sources::SourceInstallConfirmation> = rows_preview
                .into_iter()
                .filter(|r| r.will_update)
                .filter_map(|r| r.confirm)
                .collect();
            let mut queued = 0usize;
            for conf in confirms {
                if nexora.enqueue_job(Job::InstallConfirmedSource(conf.clone())) {
                    let st = nexora.states.entry(conf.app_name.clone()).or_default();
                    st.busy = true;
                    st.error = false;
                    st.status = format!(
                        "Обновление по подтверждённому плану (канал {}, ветка «{}», SHA {})…",
                        conf.channel_name,
                        conf.branch,
                        short_sha(Some(&conf.resolved_sha))
                    );
                    queued += 1;
                }
            }
            nexora.batch_update_plan_open = false;
            nexora.notice = format!(
                "По подтверждённому плану поставлено в очередь обновлений: {queued}. Программы обновляются по очереди; ошибка одной не отменяет остальные. Отменить конкретную сборку можно кнопкой «Отменить» у программы или на странице «Загрузки»."
            );
        } else if cancel_plan_clicked || !open {
            nexora.batch_update_plan_open = false;
        }
    }

    // ---------- 2. Remove — подтверждение удаления только версии Hub из Bin/ ----------
    if let Some(remove_name) = nexora.confirm_remove.clone() {
        let app_opt = nexora
            .settings
            .apps
            .iter()
            .find(|a| a.name == remove_name && !crate::is_archived_catalog_app(a))
            .cloned();
        let mut open = true;
        let mut remove_clicked = false;
        let mut cancel_remove_clicked = false;
        egui::Window::new(format!("Подтверждение удаления версии Hub — {remove_name}"))
            .open(&mut open)
            .collapsible(false)
            .default_width(660.0)
            .resizable(true)
            .show(ctx, |ui| {
                if let Some(app) = &app_opt {
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "Будет удалено (ТОЛЬКО файлы самого Hub):\n• Управляемый бинарник Hub из Bin/: {}\n• Ярлык (.desktop) и значок меню Hub ТОЛЬКО с меткой X-Nexora-Card={} (чужие немаркированные ярлыки не трогаются).",
                                nexora.paths.binary(app).display(),
                                app.name
                            ))
                            .size(12.5)
                            .color(palette.ink),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0);
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!(
                                "Будет очищена запись установленного SHA ({} в app-sources.json), а «доступно обновление» сброшено. Выбранный вами канал/источник карточки сохранится.",
                                app_sources::AppSourcePreferences::load_for_paths(&nexora.paths)
                                    .installed
                                    .get(&app.name)
                                    .map(|r| format!("SHA {}", r.commit_sha))
                                    .unwrap_or_else(|| "запись SHA отсутствует".to_string())
                            ))
                            .size(12.5)
                            .color(palette.ink),
                        )
                        .wrap(),
                    );
                    ui.add_space(8.0);
                    let st = nexora.states.get(&app.name);
                    let mut keep_lines = vec![
                        format!("• Исходники в папках Apps/ и папки проектов (Projects/, Craft Projects) НЕ удаляются: {}", nexora.paths.app(app).display()),
                        "• Пользовательские проекты (форматы .kadrix / v5 / v6 и др.), медиа, личные файлы и настройки НЕ трогаются.".to_string(),
                    ];
                    if let Some(st) = st {
                        if let Some(ext) = &st.external_path {
                            keep_lines.push(format!(
                                "• Внешний файл {} (в ~/.local/bin и др., не поставленный Hub) НЕ удаляется и НЕ меняется.",
                                ext.display()
                            ));
                        }
                    }
                    keep_lines.push("• Flatpak и системные пакеты НЕ удаляются (их удаляет только пакетный менеджер).".to_string());
                    ui.add(
                        egui::Label::new(
                            egui::RichText::new(format!("НЕ удаляется:\n{}", keep_lines.join("\n")))
                                .size(12.0)
                                .color(palette.muted),
                        )
                        .wrap(),
                    );
                    if let Some(warn) = update_state::running_warning(&app.name, &app.binary) {
                        ui.add_space(8.0);
                        ui.add(
                            egui::Label::new(egui::RichText::new(warn).size(12.0).color(palette.warning))
                                .wrap(),
                        );
                    }
                    ui.add_space(12.0);
                    ui.horizontal_wrapped(|ui| {
                        ui.spacing_mut().item_spacing = egui::vec2(10.0, 8.0);
                        if theme::button(
                            ui,
                            "Подтверждаю удаление версии Hub из Bin/",
                            theme::ButtonStyle::Danger,
                            true,
                            300.0,
                        )
                        .clicked()
                        {
                            remove_clicked = true;
                        }
                        if theme::button(
                            ui,
                            "Отмена (ничего не удалять)",
                            theme::ButtonStyle::Outline,
                            true,
                            240.0,
                        )
                        .clicked()
                        {
                            cancel_remove_clicked = true;
                        }
                    });
                } else {
                    ui.label("Карточка программы больше не найдена или удалена из Hub — удаление невозможно.");
                }
            });
        if remove_clicked {
            if let Some(app) = app_opt {
                if nexora.enqueue_job(Job::Remove(app.clone())) {
                    let st = nexora.states.entry(app.name.clone()).or_default();
                    st.busy = true;
                    st.error = false;
                    st.status = "Удаление управляемой копии Hub из Bin/…".into();
                }
            }
            nexora.confirm_remove = None;
        } else if cancel_remove_clicked || !open {
            nexora.confirm_remove = None;
        }
    }
}
