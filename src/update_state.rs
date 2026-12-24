//! Unified, non-UI update check logic and persisted results for Nexora Hub.
//!
//! Stored in `Config/update-checks.json` — strictly outside `Settings` (`apps.json` / preferences)
//! so `Settings` keeps its exact serde layout and user source lists are never reset.
//! Never kills user programs, never runs `sh -c`/`sudo`, never falls back to `main`, and never marks
//! an uninstalled app or an app with unknown installed SHA as «Обновлено»/«Доступно обновление».

use crossbeam_channel::Sender;
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
#[cfg(test)]
use std::sync::atomic::Ordering;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

pub(crate) const STATUS_CHECKING: &str = "Проверяется";
pub(crate) const STATUS_UP_TO_DATE: &str = "Обновлено";
pub(crate) const STATUS_AVAILABLE: &str = "Доступно обновление";
pub(crate) const STATUS_ERROR: &str = "Ошибка проверки";
pub(crate) const STATUS_UNSUPPORTED: &str = "Источник не поддерживается";
pub(crate) const STATUS_SKIPPED: &str = "Пропущено";

pub(crate) const UPDATE_CHECK_OP_KEY: &str = "__hub_source_update_check__";
pub(crate) const DEFAULT_CHECK_TIMEOUT_SECS: u64 = 30;

const MAX_CAPTURE_BYTES: usize = 512 * 1024;

fn default_report_version() -> u32 {
    1
}

fn io_lock() -> &'static Mutex<()> {
    static LOCK: OnceLock<Mutex<()>> = OnceLock::new();
    LOCK.get_or_init(|| Mutex::new(()))
}

fn unix_now() -> u64 {
    crate::unix_timestamp()
}

/// Одна строка последнего результата проверки для конкретной программы (сохраняется между запусками).
/// Все обязательные для UI пояснения — канал, ref (ветка), источник, метка источника, установленный SHA,
/// целевой SHA на сервере, причина/детали — присутствуют прямо в записи.
#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UpdateCheckRecord {
    #[serde(default)]
    pub app_name: String,
    #[serde(default)]
    pub status: String,
    #[serde(default)]
    pub channel: String,
    #[serde(default)]
    pub branch: String,
    #[serde(default)]
    pub repo_url: String,
    #[serde(default)]
    pub source_label: String,
    #[serde(default)]
    pub is_custom: bool,
    #[serde(default)]
    pub installed_sha: Option<String>,
    #[serde(default)]
    pub installed_branch: String,
    #[serde(default)]
    pub installed_repo: String,
    #[serde(default)]
    pub remote_sha: Option<String>,
    #[serde(default)]
    pub local_checkout_sha: Option<String>,
    #[serde(default)]
    pub update_available: bool,
    #[serde(default)]
    pub detail: String,
    #[serde(default)]
    pub checked_at: Option<u64>,
}

impl UpdateCheckRecord {
    pub(crate) fn matches_source(&self, repo_url: &str, branch: &str) -> bool {
        self.repo_url == repo_url && self.branch == branch
    }
}

/// Точные взаимно не пересекающиеся счётчики последней проверки:
/// `total` (карточек в области проверки) = `unsupported` («Источник не поддерживается») + `eligible`.
/// Каждая карточка из `eligible` находится ровно в одной корзине:
/// `checking` («Проверяется»), `checked` («Обновлено» или «Доступно обновление» — сервер ответил,
/// remote SHA сравнен с установленным SHA), `skipped` («Пропущено») или `errors` («Ошибка проверки»).
/// `updates_available` — сколько из проверенных карточек показывают «Доступно обновление».
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct UpdateCheckSummary {
    #[serde(default)]
    pub eligible: usize,
    #[serde(default)]
    pub checked: usize,
    #[serde(default)]
    pub skipped: usize,
    #[serde(default)]
    pub updates_available: usize,
    #[serde(default)]
    pub errors: usize,
    #[serde(default)]
    pub unsupported: usize,
    #[serde(default)]
    pub total: usize,
    #[serde(default)]
    pub checking: usize,
    #[serde(default)]
    pub cancelled: bool,
    #[serde(default)]
    pub finished: bool,
}

impl UpdateCheckSummary {
    fn recompute_counts(
        &mut self,
        records: &BTreeMap<String, UpdateCheckRecord>,
        scope: &[String],
    ) {
        let mut names = HashSet::new();
        for name in scope {
            names.insert(name.clone());
        }
        self.eligible = 0;
        self.checked = 0;
        self.skipped = 0;
        self.updates_available = 0;
        self.errors = 0;
        self.unsupported = 0;
        self.checking = 0;
        self.total = names.len();
        for name in &names {
            let Some(record) = records.get(name) else {
                self.eligible += 1;
                self.skipped += 1;
                continue;
            };
            match record.status.as_str() {
                STATUS_UNSUPPORTED => self.unsupported += 1,
                STATUS_SKIPPED => {
                    self.eligible += 1;
                    self.skipped += 1;
                }
                STATUS_UP_TO_DATE => {
                    self.eligible += 1;
                    self.checked += 1;
                }
                STATUS_AVAILABLE => {
                    self.eligible += 1;
                    self.checked += 1;
                    self.updates_available += 1;
                }
                STATUS_ERROR => {
                    self.eligible += 1;
                    self.errors += 1;
                }
                STATUS_CHECKING => {
                    self.eligible += 1;
                    self.checking += 1;
                }
                _ => {
                    self.eligible += 1;
                    self.skipped += 1;
                }
            }
        }
    }

    pub(crate) fn counter_lines(&self) -> [String; 2] {
        [
            format!(
                "Подходит для проверки Git-источника (eligible): {} · Фактически проверено (получен remote SHA): {} · Пропущено: {}{}",
                self.eligible,
                self.checked,
                self.skipped,
                if self.checking > 0 {
                    format!(" · Сейчас проверяется: {}", self.checking)
                } else {
                    String::new()
                }
            ),
            format!(
                "Доступно обновлений: {} · Ошибок проверки: {} · Источник не поддерживается: {} (всего карточек в проверке: {})",
                self.updates_available, self.errors, self.unsupported, self.total
            ),
        ]
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub(crate) struct UpdateCheckReport {
    #[serde(default = "default_report_version")]
    pub version: u32,
    #[serde(default)]
    pub last_finished_at: Option<u64>,
    #[serde(default)]
    pub last_scope: Vec<String>,
    #[serde(default)]
    pub records: BTreeMap<String, UpdateCheckRecord>,
    #[serde(default)]
    pub summary: UpdateCheckSummary,
}

impl Default for UpdateCheckReport {
    fn default() -> Self {
        Self {
            version: default_report_version(),
            last_finished_at: None,
            last_scope: Vec::new(),
            records: BTreeMap::new(),
            summary: UpdateCheckSummary::default(),
        }
    }
}

impl UpdateCheckReport {
    pub(crate) fn file_path(config_dir: &Path) -> PathBuf {
        config_dir.join("update-checks.json")
    }

    pub(crate) fn recompute_summary(&mut self) {
        self.summary
            .recompute_counts(&self.records, &self.last_scope);
    }

    pub(crate) fn upsert(&mut self, record: UpdateCheckRecord) {
        self.records.insert(record.app_name.clone(), record);
        self.recompute_summary();
    }

    /// Только чтение: при загрузке из файла «Проверяется» никогда не остаётся вечным статусом.
    pub(crate) fn load(config_dir: &Path) -> Self {
        let _guard = io_lock().lock().unwrap_or_else(|p| p.into_inner());
        let mut report = fs::read_to_string(Self::file_path(config_dir))
            .ok()
            .and_then(|text| serde_json::from_str::<Self>(&text).ok())
            .unwrap_or_default();
        for rec in report.records.values_mut() {
            if rec.status == STATUS_CHECKING {
                rec.status = STATUS_SKIPPED.to_string();
                rec.update_available = false;
                rec.detail = format!(
                    "Проверка была прервана до получения ответа источника (например, Hub был закрыт); «Обновлено» не выставлялось. {}",
                    rec.detail
                );
            }
            rec.update_available = rec.status == STATUS_AVAILABLE;
        }
        report.recompute_summary();
        report
    }

    pub(crate) fn save(&self, config_dir: &Path) -> Result<(), String> {
        let _guard = io_lock().lock().unwrap_or_else(|p| p.into_inner());
        crate::atomic_write_text(
            &Self::file_path(config_dir),
            &serde_json::to_string_pretty(self)
                .map_err(|e| format!("Не удалось сериализовать отчёт проверок: {e}"))?,
        )
    }
}

/// Атомарная запись JSON-отчёта после изменения одной записи (общий Mutex защищает чтение-изменение-запись
/// от потери соседних программ при параллельном запуске потоков проверки и установки).
pub(crate) fn persist_record_change(
    config_dir: &Path,
    scope: &[String],
    records: &[UpdateCheckRecord],
) -> UpdateCheckReport {
    let mut report = UpdateCheckReport::load(config_dir);
    if !scope.is_empty() {
        report.last_scope = scope.to_vec();
    } else if report.last_scope.is_empty() {
        report.last_scope = records.iter().map(|r| r.app_name.clone()).collect();
    }
    for rec in records {
        report.records.insert(rec.app_name.clone(), rec.clone());
    }
    report.recompute_summary();
    let _ = report.save(config_dir);
    report
}

/// Только чтение `/proc` (никаких сигналов и никакого `kill`/`pkill`): возвращает PID живых процессов,
/// чьё имя (`comm` с учётом лимита ядра в 15 символов) или имя исполняемого файла (`exe`) совпадает с бинарником.
pub(crate) fn running_instances_in(proc_root: &Path, binary_name: &str) -> Vec<u32> {
    if binary_name.trim().is_empty() {
        return Vec::new();
    }
    let comm_limit: String = binary_name.chars().take(15).collect();
    let self_pid = std::process::id();
    let mut pids = Vec::new();
    let Ok(entries) = fs::read_dir(proc_root) else {
        return pids;
    };
    for entry in entries.flatten() {
        let Ok(pid) = entry.file_name().to_string_lossy().parse::<u32>() else {
            continue;
        };
        if pid == self_pid {
            continue;
        }
        let dir = entry.path();
        let comm_match = fs::read_to_string(dir.join("comm"))
            .ok()
            .map(|text| {
                let comm = text.trim_end_matches(['\n', '\r']);
                comm == binary_name || comm == comm_limit
            })
            .unwrap_or(false);
        let exe_match = fs::read_link(dir.join("exe"))
            .ok()
            .and_then(|path| {
                path.file_name()
                    .map(|name| name.to_string_lossy() == binary_name)
            })
            .unwrap_or(false);
        if comm_match || exe_match {
            pids.push(pid);
        }
    }
    pids.sort_unstable();
    pids.dedup();
    pids
}

pub(crate) fn running_instances(binary_name: &str) -> Vec<u32> {
    #[cfg(target_os = "linux")]
    {
        running_instances_in(Path::new("/proc"), binary_name)
    }
    #[cfg(not(target_os = "linux"))]
    {
        let _ = binary_name;
        Vec::new()
    }
}

pub(crate) fn running_warning(app_name: &str, binary_name: &str) -> Option<String> {
    let pids = running_instances(binary_name);
    if pids.is_empty() {
        return None;
    }
    Some(running_warning_for_pids(app_name, &pids))
}

pub(crate) fn running_warning_for_pids(app_name: &str, pids: &[u32]) -> String {
    let list = pids
        .iter()
        .map(|pid| pid.to_string())
        .collect::<Vec<_>>()
        .join(", ");
    format!(
        "Внимание: «{app_name}» сейчас запущена (PID: {list}). Программа НЕ закрывается принудительно — работающие экземпляры продолжат работу, а новая версия откроется при следующем запуске."
    )
}

fn drain_pipe(mut pipe: impl Read, sink: Arc<Mutex<Vec<u8>>>) {
    let mut chunk = [0_u8; 8192];
    loop {
        match pipe.read(&mut chunk) {
            Ok(0) | Err(_) => break,
            Ok(n) => {
                let mut buf = sink.lock().unwrap_or_else(|p| p.into_inner());
                buf.extend_from_slice(&chunk[..n]);
                if buf.len() > MAX_CAPTURE_BYTES {
                    let excess = buf.len() - MAX_CAPTURE_BYTES;
                    buf.drain(..excess);
                }
            }
        }
    }
}

fn join_reader(handle: Option<std::thread::JoinHandle<()>>) {
    if let Some(handle) = handle {
        let _ = handle.join();
    }
}

fn stderr_summary(stdout: &[u8], stderr: &[u8], code: i32, program: &str) -> String {
    let text = String::from_utf8_lossy(stderr);
    let lines: Vec<String> = text
        .lines()
        .map(str::trim)
        .filter(|l| !l.is_empty())
        .rev()
        .take(4)
        .map(|line| {
            let safe = crate::redact_git_credentials(line);
            safe.chars().take(360).collect()
        })
        .collect();
    let details = lines.into_iter().rev().collect::<Vec<_>>().join(" | ");
    let out_hint = String::from_utf8_lossy(stdout)
        .trim()
        .chars()
        .take(240)
        .collect::<String>();
    format!(
        "{program} завершился с кодом {code}{}",
        if !details.is_empty() {
            format!(": {details}")
        } else if !out_hint.is_empty() {
            format!(": {out_hint}")
        } else {
            String::new()
        }
    )
}

/// Безопасный запуск процесса без shell с жёстким таймаутом и отменой. Процесс стартует в собственной
/// группе (`process_group(0)`), и при отмене/таймауте завершается ТОЛЬКО эта группа дочерних процессов
/// Hub (через `terminate_child_tree`), никогда — запущенные программы пользователя или системные пакеты.
pub(crate) fn run_capture_cancellable(
    program: &str,
    args: &[&str],
    cwd: Option<&Path>,
    timeout: Duration,
    cancel: Option<&crate::CancelSignal<'_>>,
) -> Result<String, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if program == "git" {
        command
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GCM_INTERACTIVE", "never")
            .env("GIT_HTTP_LOW_SPEED_LIMIT", "1000")
            .env("GIT_HTTP_LOW_SPEED_TIME", "15");
    }
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn().map_err(|error| {
        format!(
            "Не удалось запустить {program} (проверьте, что он установлен и доступен в PATH): {error}"
        )
    })?;

    let stdout_buf = Arc::new(Mutex::new(Vec::new()));
    let stderr_buf = Arc::new(Mutex::new(Vec::new()));
    let mut stdout_thread = child.stdout.take().map(|pipe| {
        let sink = Arc::clone(&stdout_buf);
        std::thread::spawn(move || drain_pipe(pipe, sink))
    });
    let mut stderr_thread = child.stderr.take().map(|pipe| {
        let sink = Arc::clone(&stderr_buf);
        std::thread::spawn(move || drain_pipe(pipe, sink))
    });

    let started = Instant::now();
    let limit = timeout.max(Duration::from_millis(50));
    loop {
        if cancel.is_some_and(|c| c.is_cancelled()) {
            crate::terminate_child_tree(&mut child);
            let _ = child.wait();
            join_reader(stdout_thread.take());
            join_reader(stderr_thread.take());
            return Err(
                "Процесс остановлен по отмене пользователя (завершена только группа дочерних процессов этой операции Hub; запущенные программы пользователя не закрывались)"
                    .into(),
            );
        }
        if started.elapsed() >= limit {
            crate::terminate_child_tree(&mut child);
            let _ = child.wait();
            join_reader(stdout_thread.take());
            join_reader(stderr_thread.take());
            let secs = limit.as_secs();
            let limit_text = if secs >= 1 {
                format!("{secs} сек")
            } else {
                format!("{} мс", limit.as_millis())
            };
            return Err(format!(
                "Превышен таймаут {limit_text} при выполнении {program}: источник/сеть не ответили вовремя. Дочерний процесс запроса остановлен, результат не угадывался."
            ));
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                join_reader(stdout_thread.take());
                join_reader(stderr_thread.take());
                let out = stdout_buf.lock().unwrap_or_else(|p| p.into_inner()).clone();
                let err = stderr_buf.lock().unwrap_or_else(|p| p.into_inner()).clone();
                if status.success() {
                    return Ok(String::from_utf8_lossy(&out).into_owned());
                }
                return Err(stderr_summary(
                    &out,
                    &err,
                    status.code().unwrap_or(-1),
                    program,
                ));
            }
            Ok(None) => std::thread::sleep(Duration::from_millis(40)),
            Err(error) => {
                crate::terminate_child_tree(&mut child);
                let _ = child.wait();
                join_reader(stdout_thread.take());
                join_reader(stderr_thread.take());
                return Err(format!("Ошибка ожидания процесса {program}: {error}"));
            }
        }
    }
}

/// Актуальный HEAD ТОЛЬКО ветки `branch` в репозитории `repo_url` через `git ls-remote` с таймаутом и отменой.
pub(crate) fn remote_branch_sha_cancellable(
    repo_url: &str,
    branch: &str,
    timeout: Duration,
    cancel: Option<&crate::CancelSignal<'_>>,
) -> Result<String, String> {
    crate::app_sources::validate_repo_and_branch(repo_url, branch)?;
    if cancel.is_some_and(|c| c.is_cancelled()) {
        return Err(format!(
            "Проверка отменена пользователем до запроса HEAD ветки «{branch}» в {repo_url}"
        ));
    }
    let expected_ref = format!("refs/heads/{branch}");
    let out = run_capture_cancellable(
        "git",
        &["ls-remote", "--heads", "--", repo_url, expected_ref.as_str()],
        None,
        timeout,
        cancel,
    )
    .map_err(|error| {
        format!(
            "Не удалось получить HEAD ветки «{branch}» из источника {repo_url} (git ls-remote): {error}. Переключение на main или другой источник не выполнялось."
        )
    })?;
    for line in out.lines() {
        let Some((sha, refname)) = line.split_once('\t') else {
            continue;
        };
        if refname.trim() == expected_ref && crate::is_valid_commit_sha(sha.trim()) {
            return Ok(sha.trim().to_ascii_lowercase());
        }
    }
    Err(format!(
        "В источнике {repo_url} не найдена ветка «{branch}» ({expected_ref} отсутствует в git ls-remote). Никакого fallback на main не выполняется."
    ))
}

/// Почему карточка НЕ поддерживает проверку обновлений сравнением Git SHA (Flatpak, релиз с SHA-256,
/// системный пакет, архив, в разработке, нет проверенного Cargo-пакета). `None` — Git-источник поддерживается.
pub(crate) fn unsupported_source_reason(app: &crate::AppEntry) -> Option<String> {
    if crate::app_sources::supports_source_choice(app) {
        return None;
    }
    if crate::is_archived_catalog_app(app) {
        return Some(crate::catalog_block_reason(app));
    }
    if crate::flatpak_ref(app).is_some() || app.repo.starts_with("flatpak://") {
        let fp_label = crate::flatpak_ref(app)
            .map(str::to_string)
            .unwrap_or_else(|| "официальный Flatpak из файла релиза".to_string());
        return Some(format!(
            "Источник карточки — официальный пакет Flatpak ({fp_label}, источник карточки: {}). Обновление Flatpak выполняется через сам Flatpak/Flathub, а не сравнением коммитов Git-ветки и пересборкой в Bin/.",
            crate::catalog_source_kind_label(app)
        ));
    }
    if crate::is_external_catalog_app(app) {
        return Some(format!(
            "Карточка обслуживается пакетным источником ({}); проверка Git SHA к ней не применяется.",
            crate::catalog_source_kind_label(app)
        ));
    }
    if crate::binary_release_download(app).is_some() {
        return Some(format!(
            "Источник карточки — официальный файл релиза с фиксированной проверкой SHA-256 ({}, {}). Это не Git-ветка: подменять его Custom Git или собирать из случайного HEAD запрещено.",
            crate::GRAB_RELEASE_TAG,
            crate::catalog_source_kind_label(app)
        ));
    }
    if crate::system_package(app).is_some() {
        return Some(format!(
            "Источник карточки — системный пакет дистрибутива ({}) из {}. Сравнение Git-коммитов и сборка в Bin/ для системного пакета не выполняются.",
            crate::system_package(app).unwrap_or("system"),
            crate::catalog_source_kind_label(app)
        ));
    }
    Some(format!(
        "У карточки «{}» нет проверенной поддержки проверки обновлений из Git-источника ({}). {}",
        app.name,
        crate::catalog_source_kind_label(app),
        crate::catalog_block_reason(app)
    ))
}

pub(crate) fn unsupported_record(app: &crate::AppEntry) -> UpdateCheckRecord {
    let reason = unsupported_source_reason(app).unwrap_or_else(|| {
        "Источник карточки не поддерживается для Git-проверки обновлений".into()
    });
    UpdateCheckRecord {
        app_name: app.name.clone(),
        status: STATUS_UNSUPPORTED.to_string(),
        channel: crate::catalog_source_kind_label(app).to_string(),
        branch: crate::source_branch(app).unwrap_or("").to_string(),
        repo_url: app.repo.clone(),
        source_label: crate::catalog_source_kind_label(app).to_string(),
        is_custom: false,
        installed_sha: None,
        installed_branch: String::new(),
        installed_repo: String::new(),
        remote_sha: None,
        local_checkout_sha: None,
        update_available: false,
        detail: reason,
        checked_at: Some(unix_now()),
    }
}

pub(crate) fn skip_reason_for_git_app(
    app: &crate::AppEntry,
    paths: &crate::AppPaths,
    prefs: &crate::app_sources::AppSourcePreferences,
) -> Option<String> {
    if let Some(reason) = unsupported_source_reason(app) {
        return Some(reason);
    }
    if !crate::is_managed_hub_binary(app, paths) {
        return Some(format!(
            "Программа не установлена как управляемая копия Hub в Bin/ (нет исполняемого файла {}). Внешние копии в ~/.local/bin, /usr/bin и Flatpak установкой Hub не считаются, Hub ими не управляет. Обновление не предлагается и «Обновлено» не выставляется.",
            paths.binary(app).display()
        ));
    }
    let has_installed = prefs
        .installed
        .get(&app.name)
        .is_some_and(|rec| crate::is_valid_commit_sha(&rec.commit_sha));
    if !has_installed {
        return Some(format!(
            "SHA установленной версии неизвестен: бинарник {} в Bin/ существует, но проверенная запись его установки в app-sources.json отсутствует (или удалена). Hub НЕ подставляет HEAD локального клона вместо SHA установленной версии и не выдумывает «Обновлено»/«Доступно обновление». Установите или обновите версию Hub через окно плана — после успешной установки Hub запишет точный установленный SHA.",
            paths.binary(app).display()
        ));
    }
    None
}

fn make_git_record(
    app: &crate::AppEntry,
    selection: &crate::app_sources::GitSourceSelection,
    prefs: &crate::app_sources::AppSourcePreferences,
    local_checkout_sha: Option<String>,
    status: &str,
    remote_sha: Option<String>,
    detail: String,
    checked_at: Option<u64>,
) -> UpdateCheckRecord {
    let installed = prefs.installed.get(&app.name);
    let installed_sha = installed
        .map(|rec| rec.commit_sha.trim().to_ascii_lowercase())
        .filter(|sha| crate::is_valid_commit_sha(sha));
    UpdateCheckRecord {
        app_name: app.name.clone(),
        status: status.to_string(),
        channel: selection.channel_name(),
        branch: selection.branch.clone(),
        repo_url: selection.repo_url.clone(),
        source_label: selection.source_label(),
        is_custom: selection.is_custom,
        installed_sha,
        installed_branch: installed.map(|r| r.branch.clone()).unwrap_or_default(),
        installed_repo: installed.map(|r| r.repo_url.clone()).unwrap_or_default(),
        remote_sha: remote_sha.filter(|sha| crate::is_valid_commit_sha(sha)),
        local_checkout_sha,
        update_available: status == STATUS_AVAILABLE,
        detail,
        checked_at,
    }
}

/// Чистая классификация результата `git ls-remote` (без сети и файловой системы — тестируется напрямую).
#[allow(clippy::too_many_arguments)]
pub(crate) fn classify_remote_check(
    app: &crate::AppEntry,
    selection: &crate::app_sources::GitSourceSelection,
    prefs: &crate::app_sources::AppSourcePreferences,
    local_checkout_sha: Option<String>,
    is_hub_managed_now: bool,
    remote: Result<String, String>,
    cancelled: bool,
) -> UpdateCheckRecord {
    if cancelled {
        let mut rec = make_git_record(
            app,
            selection,
            prefs,
            local_checkout_sha,
            STATUS_SKIPPED,
            None,
            String::new(),
            Some(unix_now()),
        );
        rec.detail = format!(
            "Пропущено из-за отмены пользователя: запрос HEAD ветки «{}» не завершён. «Обновлено» и «Доступно обновление» не выставлялись; установленный бинарник не менялся.",
            selection.branch
        );
        return rec;
    }
    if !is_hub_managed_now {
        return make_git_record(
            app,
            selection,
            prefs,
            local_checkout_sha,
            STATUS_SKIPPED,
            None,
            format!(
                "Пропущено: во время проверки управляемый бинарник Hub для «{}» ({}) перестал быть установленной копией в Bin/. Обновление не предлагается.",
                app.name, app.binary
            ),
            Some(unix_now()),
        );
    }
    match remote {
        Err(err) => make_git_record(
            app,
            selection,
            prefs,
            local_checkout_sha,
            STATUS_ERROR,
            None,
            format!(
                "Ошибка проверки источника (канал «{}», ветка «{}», URL {}): {err}. «Обновлено» не выставлено, fallback на main не выполнялся.",
                selection.channel_name(),
                selection.branch,
                selection.repo_url
            ),
            Some(unix_now()),
        ),
        Ok(remote_sha) => {
            let installed = prefs
                .installed
                .get(&app.name)
                .filter(|rec| crate::is_valid_commit_sha(&rec.commit_sha));
            let Some(installed) = installed else {
                return make_git_record(
                    app,
                    selection,
                    prefs,
                    local_checkout_sha,
                    STATUS_SKIPPED,
                    Some(remote_sha.clone()),
                    format!(
                        "SHA установленной версии неизвестен — сравнение remote SHA {} с установленной версией невозможно; «Обновлено» не выставляется.",
                        remote_sha
                    ),
                    Some(unix_now()),
                );
            };
            if remote_sha.eq_ignore_ascii_case(&installed.commit_sha) {
                make_git_record(
                    app,
                    selection,
                    prefs,
                    local_checkout_sha,
                    STATUS_UP_TO_DATE,
                    Some(remote_sha),
                    format!(
                        "Версия в Bin/ актуальна: установленный SHA ({}) совпадает с текущим HEAD выбранной ветки «{}» из выбранного источника (канал «{}», метка «{}»). Обновление не требуется.",
                        installed.commit_sha, selection.branch, selection.channel_name(), selection.source_label()
                    ),
                    Some(unix_now()),
                )
            } else {
                let channel_note = if installed.branch != selection.branch
                    || !crate::same_source_repo(&installed.repo_url, &selection.repo_url)
                {
                    format!(
                        " Учтите: текущий бинарник в Bin/ был установлен из ветки «{}» (источник {}), а сейчас выбран канал «{}» (ветка «{}») — обновление переведёт копию Hub на ВЫБРАННЫЙ вами канал только после подтверждения плана.",
                        installed.branch, installed.repo_url, selection.channel_name(), selection.branch
                    )
                } else {
                    " Ветка/ref и источник совпадают с источником установки в Bin/.".to_string()
                };
                make_git_record(
                    app,
                    selection,
                    prefs,
                    local_checkout_sha,
                    STATUS_AVAILABLE,
                    Some(remote_sha.clone()),
                    format!(
                        "Доступно обновление: HEAD выбранной ветки «{}» на сервере ({remote_sha}) отличается от SHA установленной версии в Bin/ ({}). Канал: «{}», метка: «{}», источник: {}. Сравнение выполнено с записанным SHA установленного бинарника, а не с HEAD локального клона.{}",
                        selection.branch,
                        installed.commit_sha,
                        selection.channel_name(),
                        selection.source_label(),
                        selection.repo_url,
                        channel_note
                    ),
                    Some(unix_now()),
                )
            }
        }
    }
}

/// Выполняет единую проверку по области `scope_apps` (все карточки при проверке всех, либо 1 при проверке одной).
/// Результаты всех программ (включая «Пропущено» и «Источник не поддерживается») сохраняются в
/// `Config/update-checks.json` и рассылаются в UI через события. `last_scope` отражает текущий вызов,
/// а `records` сохраняет последние известные статусы остальных карточек между запусками.
pub(crate) fn perform_update_check(
    scope_apps: &[crate::AppEntry],
    paths: &crate::AppPaths,
    events: &Sender<crate::Event>,
    cancel: &crate::CancelSignal<'_>,
    timeout: Duration,
    update_cache: &mut HashMap<String, bool>,
) -> UpdateCheckReport {
    let mut seen = HashSet::new();
    let mut scoped: Vec<crate::AppEntry> = Vec::new();
    for app in scope_apps {
        if seen.insert(app.name.clone()) {
            scoped.push(app.clone());
        }
    }
    let scope_names: Vec<String> = scoped.iter().map(|a| a.name.clone()).collect();
    let prefs = crate::app_sources::AppSourcePreferences::load_for_paths(paths);

    let mut to_check: Vec<crate::AppEntry> = Vec::new();
    let mut immediate: Vec<UpdateCheckRecord> = Vec::new();
    let mut checking_initial: Vec<UpdateCheckRecord> = Vec::new();

    for app in &scoped {
        if !crate::app_sources::supports_source_choice(app) {
            let rec = unsupported_record(app);
            update_cache.insert(app.name.clone(), false);
            immediate.push(rec);
            continue;
        }
        let selection = prefs.selection_for(app);
        let local_sha = crate::app_sources::local_head_sha(&selection.checkout_dir(paths, app));
        if let Some(reason) = skip_reason_for_git_app(app, paths, &prefs) {
            let rec = make_git_record(
                app,
                &selection,
                &prefs,
                local_sha,
                STATUS_SKIPPED,
                None,
                reason,
                Some(unix_now()),
            );
            update_cache.insert(app.name.clone(), false);
            immediate.push(rec);
            continue;
        }
        let rec = make_git_record(
            app,
            &selection,
            &prefs,
            local_sha,
            STATUS_CHECKING,
            None,
            format!(
                "Проверяется: запрос актуального HEAD ветки «{}» в {} (git ls-remote, таймаут {} сек)… Сравнение пойдёт с SHA установленной версии в Bin/.",
                selection.branch,
                selection.repo_url,
                timeout.as_secs().max(1)
            ),
            None,
        );
        checking_initial.push(rec);
        to_check.push(app.clone());
    }

    let mut base_report = UpdateCheckReport::load(&paths.config);
    base_report.last_scope = scope_names.clone();
    base_report.summary.cancelled = false;
    base_report.summary.finished = false;
    for rec in immediate.iter().chain(checking_initial.iter()) {
        base_report
            .records
            .insert(rec.app_name.clone(), rec.clone());
    }
    base_report.recompute_summary();
    if let Err(error) = base_report.save(&paths.config) {
        crate::send_log(
            events,
            paths,
            "Обновления",
            format!("Не удалось сохранить update-checks.json в начале проверки: {error}"),
        );
    }
    let _ = events.send(crate::Event::UpdateReportUpdated(base_report.clone()));
    let checking_names: Vec<String> = to_check.iter().map(|a| a.name.clone()).collect();
    let _ = events.send(crate::Event::UpdateCheckStarted {
        apps: checking_names.clone(),
        total: checking_names.len(),
    });
    for rec in &immediate {
        let _ = events.send(crate::Event::UpdateCheckResult {
            app: rec.app_name.clone(),
            update: Some(false),
            error: None,
        });
    }

    let mut last_report = base_report;
    let total_to_check = to_check.len();
    for (index, app) in to_check.iter().enumerate() {
        let _ = events.send(crate::Event::UpdateCheckProgress {
            app: app.name.clone(),
            completed: index,
            total: total_to_check,
        });

        if cancel.is_cancelled() {
            let fresh_prefs = crate::app_sources::AppSourcePreferences::load_for_paths(paths);
            let selection = fresh_prefs.selection_for(app);
            let local_sha = checking_initial
                .get(index)
                .and_then(|r| r.local_checkout_sha.clone());
            let rec = make_git_record(
                app,
                &selection,
                &fresh_prefs,
                local_sha,
                STATUS_SKIPPED,
                None,
                format!(
                    "Пропущено: общая проверка остановлена пользователем до обращения к источнику {} (ветка «{}»). Результат для этого источника не выдумывался.",
                    selection.repo_url, selection.branch
                ),
                Some(unix_now()),
            );
            update_cache.insert(app.name.clone(), false);
            last_report.upsert(rec.clone());
            last_report.summary.cancelled = true;
            last_report.summary.finished = false;
            let _ = last_report.save(&paths.config);
            let _ = events.send(crate::Event::UpdateReportUpdated(last_report.clone()));
            let _ = events.send(crate::Event::UpdateCheckResult {
                app: app.name.clone(),
                update: Some(false),
                error: None,
            });
            continue;
        }

        let prefs_before = crate::app_sources::AppSourcePreferences::load_for_paths(paths);
        let selection = prefs_before.selection_for(app);
        let local_checkout_sha =
            crate::app_sources::local_head_sha(&selection.checkout_dir(paths, app));
        let remote = remote_branch_sha_cancellable(
            &selection.repo_url,
            &selection.branch,
            timeout,
            Some(cancel),
        );

        let prefs_now = crate::app_sources::AppSourcePreferences::load_for_paths(paths);
        let selection_now = prefs_now.selection_for(app);
        let same_selection_now = selection_now.repo_url == selection.repo_url
            && selection_now.branch == selection.branch;
        let still_managed = crate::is_managed_hub_binary(app, paths);
        let mut rec = if !same_selection_now {
            make_git_record(
                app,
                &selection,
                &prefs_now,
                local_checkout_sha.clone(),
                STATUS_SKIPPED,
                None,
                format!(
                    "Пока шла проверка, выбранный источник/канал карточки изменился (было: ветка «{}» из {}, сейчас: ветка «{}» из {}). Старый результат к новому каналу НЕ применяется — повторите проверку для нового источника.",
                    selection.branch, selection.repo_url, selection_now.branch, selection_now.repo_url
                ),
                Some(unix_now()),
            )
        } else {
            classify_remote_check(
                app,
                &selection,
                &prefs_now,
                local_checkout_sha.clone(),
                still_managed,
                remote,
                cancel.is_cancelled(),
            )
        };
        if same_selection_now && !still_managed {
            rec.detail = format!(
                "Программа {} больше не установлена в управляемой папке Hub Bin/ — проверка обновления пропущена, обновление не предлагается.",
                app.name
            );
        }

        update_cache.insert(app.name.clone(), rec.update_available);
        let remote_for_cache = rec.remote_sha.clone();
        let local_for_cache = rec.local_checkout_sha.clone();
        let detail_for_log = rec.detail.clone();
        let status_for_log = rec.status.clone();
        let update_bool = rec.update_available;

        last_report.upsert(rec.clone());
        last_report.summary.finished = false;
        let _ = last_report.save(&paths.config);

        if let Some(rsha) = remote_for_cache.filter(|s| crate::is_valid_commit_sha(s)) {
            let _ = events.send(crate::Event::SourceRemoteShaChecked(
                crate::app_sources::SelectedRemoteCheck {
                    app_name: app.name.clone(),
                    repo_url: rec.repo_url.clone(),
                    branch: rec.branch.clone(),
                    remote_sha: rsha,
                    local_sha: local_for_cache,
                    update_available: update_bool,
                },
            ));
        }
        let err_opt = if status_for_log == STATUS_ERROR {
            Some(detail_for_log.clone())
        } else {
            None
        };
        let _ = events.send(crate::Event::UpdateCheckResult {
            app: app.name.clone(),
            update: Some(update_bool),
            error: err_opt,
        });
        crate::send_log(
            events,
            paths,
            &app.name,
            format!(
                "Проверка источника завершена (канал «{}», ветка «{}», URL {}): статус «{}», установленный SHA={}, целевой remote SHA={}, обновление={}. {}",
                rec.channel,
                rec.branch,
                rec.repo_url,
                status_for_log,
                rec.installed_sha.as_deref().unwrap_or("неизвестен"),
                rec.remote_sha.as_deref().unwrap_or("не получен"),
                update_bool,
                detail_for_log
            ),
        );
        let _ = events.send(crate::Event::UpdateReportUpdated(last_report.clone()));
        let _ = events.send(crate::Event::UpdateCheckProgress {
            app: String::new(),
            completed: index + 1,
            total: total_to_check,
        });
    }

    let ts = unix_now();
    last_report.last_finished_at = Some(ts);
    last_report.recompute_summary();
    last_report.summary.finished = true;
    last_report.summary.cancelled = cancel.is_cancelled();
    let _ = last_report.save(&paths.config);
    let _ = events.send(crate::Event::UpdateReportUpdated(last_report.clone()));
    let _ = events.send(crate::Event::UpdateCheckFinished {
        timestamp: ts,
        checked: last_report.summary.checked,
        total: last_report.summary.eligible,
        errors: last_report.summary.errors,
    });
    last_report
}

/// Возвращает `(статус_карточки, причина_или_деталь)` — ТОЛЬКО одно из 6 точных значений `STATUS_*`.
/// Используется и живой отчёт (`update-checks.json`), и мгновенная локальная проверка прав (без сети):
/// • не Git-source карточка (Flatpak, Grab SHA-256, системный пакет, планируемая и др.) → «Источник не поддерживается»;
/// • Git-карточка без управляемого бинарника Hub в Bin/ (не установлена или внешний файл `~/.local/bin`) → «Пропущено»;
/// • нет проверенного SHA установленного бинарника в `prefs.installed` → «Пропущено» (SHA не выдумывается и не берётся из HEAD клона);
/// • идёт проверка → «Проверяется»;
/// • результат отчёта применим только если он от ТОГО ЖЕ URL+ветки и для ТОГО ЖЕ установленного SHA — иначе «Пропущено».
pub(crate) fn card_check_badge(
    app: &crate::AppEntry,
    paths: &crate::AppPaths,
    prefs: &crate::app_sources::AppSourcePreferences,
    report: &UpdateCheckReport,
    state_checking: bool,
) -> (String, String) {
    if state_checking {
        return (
            STATUS_CHECKING.to_string(),
            "Идёт проверка актуального HEAD выбранной ветки на сервере (git ls-remote с таймаутом); результат ещё не готов.".to_string(),
        );
    }
    if let Some(reason) = unsupported_source_reason(app) {
        return (STATUS_UNSUPPORTED.to_string(), reason);
    }
    if !crate::is_managed_hub_binary(app, paths) {
        return (
            STATUS_SKIPPED.to_string(),
            format!(
                "Программа {} не установлена как управляемый бинарник Hub в {} (внешние копии из ~/.local/bin не считаются установкой Hub) — проверка обновления пропускается.",
                app.name,
                paths.bin.display()
            ),
        );
    }
    let prefs = prefs;
    let selection = prefs.selection_for(app);
    let Some(inst) = prefs
        .installed
        .get(&app.name)
        .filter(|rec| crate::is_valid_commit_sha(&rec.commit_sha))
    else {
        return (
            STATUS_SKIPPED.to_string(),
            "SHA установленной версии неизвестен (в app-sources.json нет записи SHA для этой версии Hub в Bin/). Hub НЕ подставляет HEAD локального клона и НЕ угадывает SHA — сначала обновите/установите версию Hub через его источник.".to_string(),
        );
    };
    if let Some(rec) = report.records.get(&app.name) {
        if rec.status == STATUS_CHECKING {
            return (
                STATUS_CHECKING.to_string(),
                format!(
                    "Проверяется ветка «{}» в {} (запись текущего сеанса)…",
                    rec.branch, rec.repo_url
                ),
            );
        }
        if !rec.matches_source(&selection.repo_url, &selection.branch) {
            return (
                STATUS_SKIPPED.to_string(),
                format!(
                    "Последняя проверка выполнялась для другого источника/ветки ({} · ветка «{}»). Для сейчас выбранного канала «{}» ({} · ветка «{}») проверка ещё не выполнялась — нажмите «Проверить обновление».",
                    rec.repo_url, rec.branch, selection.channel_name(), selection.repo_url, selection.branch
                ),
            );
        }
        let sha_now_matches = rec.installed_sha.as_deref() == Some(inst.commit_sha.as_str())
            && rec
                .installed_sha
                .as_deref()
                .is_some_and(crate::is_valid_commit_sha);
        if !sha_now_matches {
            return (
                STATUS_SKIPPED.to_string(),
                "После последней проверки изменился SHA бинарника в Bin/ (или переустановлена версия Hub) — старый результат не применяется, запустите проверку заново.".to_string(),
            );
        }
        if matches!(
            rec.status.as_str(),
            STATUS_UP_TO_DATE | STATUS_AVAILABLE | STATUS_ERROR | STATUS_SKIPPED
        ) {
            return (rec.status.clone(), rec.detail.clone());
        }
    }
    (
        STATUS_SKIPPED.to_string(),
        format!(
            "Проверка обновления для выбранного источника {} (ветка «{}») ещё не запускалась — нажмите «Проверить обновление». SHA не угадывается, HEAD локального клона не используется.",
            selection.repo_url, selection.branch
        ),
    )
}

/// Честный флаг `state.update` («Доступно обновление» на карточке) из сохранённого отчёта — переживает `Job::Scan` и перезапуск.
/// `true` ТОЛЬКО если управляемый бинарник Hub стоит в `Bin/`, установленный SHA записан и совпадает с записью проверки,
/// проверка относится к текущему выбранному URL+ветке и её статус — «Доступно обновление» (`remote_sha != installed_sha`).
pub(crate) fn verified_update_available_from_report(
    app: &crate::AppEntry,
    paths: &crate::AppPaths,
    prefs: &crate::app_sources::AppSourcePreferences,
    report: &UpdateCheckReport,
) -> bool {
    if !crate::app_sources::supports_source_choice(app) || !crate::is_managed_hub_binary(app, paths)
    {
        return false;
    }
    let Some(inst) = prefs
        .installed
        .get(&app.name)
        .filter(|rec| crate::is_valid_commit_sha(&rec.commit_sha))
    else {
        return false;
    };
    let selection = prefs.selection_for(app);
    report.records.get(&app.name).is_some_and(|rec| {
        rec.status == STATUS_AVAILABLE
            && rec.update_available
            && rec.matches_source(&selection.repo_url, &selection.branch)
            && rec.installed_sha.as_deref() == Some(inst.commit_sha.as_str())
            && rec.remote_sha.as_deref().is_some_and(|remote| {
                crate::is_valid_commit_sha(remote) && remote != inst.commit_sha
            })
    })
}

/// Записывает итог установки/обновления в сохранённый отчёт: «Обновлено» ставится ТОЛЬКО если бинарник
/// установлен и в `app-sources.json` реально записан его SHA; если SHA не записан — «Пропущено».
pub(crate) fn record_install_outcome_in_report(
    config_dir: &Path,
    app_name: &str,
    selection: Option<&crate::app_sources::GitSourceSelection>,
    prefs: &crate::app_sources::AppSourcePreferences,
    expected_sha: Option<&str>,
    ok: bool,
    removed: bool,
) -> UpdateCheckReport {
    let mut report = UpdateCheckReport::load(config_dir);
    if removed {
        let mut rec = report
            .records
            .get(app_name)
            .cloned()
            .unwrap_or(UpdateCheckRecord {
                app_name: app_name.to_string(),
                status: STATUS_SKIPPED.to_string(),
                channel: selection.map(|s| s.channel_name()).unwrap_or_default(),
                branch: selection.map(|s| s.branch.clone()).unwrap_or_default(),
                repo_url: selection.map(|s| s.repo_url.clone()).unwrap_or_default(),
                source_label: selection.map(|s| s.source_label()).unwrap_or_default(),
                is_custom: selection.is_some_and(|s| s.is_custom),
                installed_sha: None,
                installed_branch: String::new(),
                installed_repo: String::new(),
                remote_sha: None,
                local_checkout_sha: None,
                update_available: false,
                detail: String::new(),
                checked_at: Some(unix_now()),
            });
        rec.status = STATUS_SKIPPED.to_string();
        rec.update_available = false;
        rec.installed_sha = None;
        rec.installed_branch.clear();
        rec.installed_repo.clear();
        rec.remote_sha = None;
        rec.checked_at = Some(unix_now());
        rec.detail = "Программа удалена из Bin/ Hub с подтверждением: управляемый бинарник и запись его установленного SHA удалены/очищены. Внешние файлы (~/.local/bin и др.) не тронуты.".to_string();
        report.records.insert(app_name.to_string(), rec);
        report.recompute_summary();
        let _ = report.save(config_dir);
        return report;
    }
    if ok {
        let installed_valid = prefs
            .installed
            .get(app_name)
            .filter(|rec| crate::is_valid_commit_sha(&rec.commit_sha))
            .filter(|rec| expected_sha.is_none_or(|sha| rec.commit_sha.eq_ignore_ascii_case(sha)));
        let mut rec = report
            .records
            .get(app_name)
            .cloned()
            .unwrap_or(UpdateCheckRecord {
                app_name: app_name.to_string(),
                status: STATUS_SKIPPED.to_string(),
                channel: selection.map(|s| s.channel_name()).unwrap_or_default(),
                branch: selection.map(|s| s.branch.clone()).unwrap_or_default(),
                repo_url: selection.map(|s| s.repo_url.clone()).unwrap_or_default(),
                source_label: selection.map(|s| s.source_label()).unwrap_or_default(),
                is_custom: selection.is_some_and(|s| s.is_custom),
                installed_sha: None,
                installed_branch: String::new(),
                installed_repo: String::new(),
                remote_sha: None,
                local_checkout_sha: None,
                update_available: false,
                detail: String::new(),
                checked_at: Some(unix_now()),
            });
        if let Some(inst) = installed_valid {
            rec.status = STATUS_UP_TO_DATE.to_string();
            rec.update_available = false;
            rec.installed_sha = Some(inst.commit_sha.clone());
            rec.installed_branch = inst.branch.clone();
            rec.installed_repo = inst.repo_url.clone();
            if let Some(sel) = selection {
                rec.channel = sel.channel_name();
                rec.branch = sel.branch.clone();
                rec.repo_url = sel.repo_url.clone();
                rec.source_label = sel.source_label();
                rec.is_custom = sel.is_custom;
            }
            rec.remote_sha = Some(inst.commit_sha.clone());
            rec.checked_at = Some(unix_now());
            rec.detail = format!(
                "Обновлено (установлена новая версия в Bin/): бинарник атомарно установлен с бэкапом прежнего файла, установленный SHA записан в app-sources.json ({}). Ветка «{}» из {}.",
                inst.commit_sha, inst.branch, inst.repo_url
            );
        } else {
            rec.status = STATUS_SKIPPED.to_string();
            rec.update_available = false;
            rec.installed_sha = None;
            rec.checked_at = Some(unix_now());
            rec.detail = "Бинарник в Bin/ обновлён, но SHA установленной версии в app-sources.json не подтверждён (запись не сохранилась или не совпадает с установленным SHA) — SHA считается неизвестным и «Обновлено» не выставляется.".to_string();
        }
        report.records.insert(app_name.to_string(), rec);
        report.recompute_summary();
        let _ = report.save(config_dir);
    }
    report
}

/// При успешном удалении/установке записывает реальное состояние в сохранённый отчёт (не трогая `Settings`).
pub(crate) fn record_remove_in_report(config_dir: &Path, app_name: &str) -> UpdateCheckReport {
    let mut report = UpdateCheckReport::load(config_dir);
    if let Some(mut rec) = report.records.get(app_name).cloned() {
        rec.status = STATUS_SKIPPED.to_string();
        rec.update_available = false;
        rec.installed_sha = None;
        rec.installed_branch.clear();
        rec.installed_repo.clear();
        rec.remote_sha = None;
        rec.checked_at = Some(unix_now());
        rec.detail =
            "Программа удалена из Bin/ Hub: управляемого бинарника больше нет, запись установленного SHA очищена. Внешние файлы (~/.local/bin и др.) не удалялись."
                .to_string();
        report.records.insert(app_name.to_string(), rec);
    }
    report.recompute_summary();
    let _ = report.save(config_dir);
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::app_sources::{preferences_file, AppSourceChoice, AppSourcePreferences};
    use std::sync::atomic::AtomicBool;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_dir(tag: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let dir =
            std::env::temp_dir().join(format!("nx-upd-state-{tag}-{}-{nanos}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_paths(root: &Path) -> crate::AppPaths {
        let paths = crate::AppPaths {
            root: root.to_path_buf(),
            apps: root.join("Apps"),
            bin: root.join("Bin"),
            projects: root.join("Projects"),
            media: root.join("Media"),
            config: root.join("Config"),
            logs: root.join("Logs"),
        };
        for d in [
            &paths.apps,
            &paths.bin,
            &paths.projects,
            &paths.media,
            &paths.config,
            &paths.logs,
        ] {
            fs::create_dir_all(d).unwrap();
        }
        paths
    }

    fn app_named(name: &str) -> crate::AppEntry {
        crate::Settings::default()
            .apps
            .into_iter()
            .find(|a| a.name == name)
            .unwrap_or_else(|| panic!("нет карточки {name}"))
    }

    fn install_fake_hub_binary(app: &crate::AppEntry, paths: &crate::AppPaths) {
        let target = paths.binary(app);
        fs::write(&target, b"#!/bin/false\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert!(crate::is_managed_hub_binary(app, paths));
    }

    fn git_ok(dir: &Path, args: &[&str]) -> String {
        let out = Command::new("git")
            .current_dir(dir)
            .args([
                "-c",
                "user.name=Test",
                "-c",
                "user.email=test@example.invalid",
                "-c",
                "commit.gpgsign=false",
            ])
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0")
            .output()
            .unwrap();
        assert!(
            out.status.success(),
            "git {:?}: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    #[test]
    fn a_exact_statuses_counters_and_persistence_outside_settings() {
        let all_six = [
            STATUS_CHECKING,
            STATUS_UP_TO_DATE,
            STATUS_AVAILABLE,
            STATUS_ERROR,
            STATUS_UNSUPPORTED,
            STATUS_SKIPPED,
        ];
        assert_eq!(all_six[0], "Проверяется");
        assert_eq!(all_six[1], "Обновлено");
        assert_eq!(all_six[2], "Доступно обновление");
        assert_eq!(all_six[3], "Ошибка проверки");
        assert_eq!(all_six[4], "Источник не поддерживается");
        assert_eq!(all_six[5], "Пропущено");

        let root = temp_dir("report");
        let paths = make_paths(&root);
        let scope = vec![
            "A".to_string(),
            "B".to_string(),
            "C".to_string(),
            "D".to_string(),
            "E".to_string(),
        ];
        let mut report = UpdateCheckReport::default();
        report.last_scope = scope.clone();
        report.records.insert(
            "A".into(),
            UpdateCheckRecord {
                app_name: "A".into(),
                status: STATUS_AVAILABLE.into(),
                channel: "Preview".into(),
                branch: crate::app_sources::STUDIO_PREVIEW_BRANCH.into(),
                repo_url: crate::STUDIO_REPO.into(),
                source_label: "label".into(),
                is_custom: false,
                installed_sha: Some("1".repeat(40)),
                installed_branch: crate::STUDIO_BRANCH.into(),
                installed_repo: crate::STUDIO_REPO.into(),
                remote_sha: Some("2".repeat(40)),
                local_checkout_sha: Some("3".repeat(40)),
                update_available: true,
                detail: "diff".into(),
                checked_at: Some(10),
            },
        );
        report.records.insert(
            "B".into(),
            UpdateCheckRecord {
                app_name: "B".into(),
                status: STATUS_UP_TO_DATE.into(),
                channel: "Stable".into(),
                branch: "main".into(),
                repo_url: crate::STUDIO_REPO.into(),
                source_label: "official".into(),
                is_custom: false,
                installed_sha: Some("4".repeat(40)),
                installed_branch: "main".into(),
                installed_repo: crate::STUDIO_REPO.into(),
                remote_sha: Some("4".repeat(40)),
                local_checkout_sha: None,
                update_available: false,
                detail: "same".into(),
                checked_at: Some(11),
            },
        );
        report.records.insert(
            "C".into(),
            UpdateCheckRecord {
                app_name: "C".into(),
                status: STATUS_ERROR.into(),
                channel: "Stable".into(),
                branch: "main".into(),
                repo_url: crate::VOICE_REPO.into(),
                source_label: "official".into(),
                is_custom: false,
                installed_sha: None,
                installed_branch: String::new(),
                installed_repo: String::new(),
                remote_sha: None,
                local_checkout_sha: None,
                update_available: false,
                detail: "network".into(),
                checked_at: Some(12),
            },
        );
        report.records.insert(
            "D".into(),
            UpdateCheckRecord {
                app_name: "D".into(),
                status: STATUS_SKIPPED.into(),
                channel: "Stable".into(),
                branch: "main".into(),
                repo_url: crate::VOICE_REPO.into(),
                source_label: "official".into(),
                is_custom: false,
                installed_sha: None,
                installed_branch: String::new(),
                installed_repo: String::new(),
                remote_sha: None,
                local_checkout_sha: None,
                update_available: false,
                detail: "not installed".into(),
                checked_at: Some(12),
            },
        );
        report.records.insert(
            "E".into(),
            UpdateCheckRecord {
                app_name: "E".into(),
                status: STATUS_UNSUPPORTED.into(),
                channel: "Flatpak".into(),
                branch: String::new(),
                repo_url: "flatpak://org.example".into(),
                source_label: "Flatpak".into(),
                is_custom: false,
                installed_sha: None,
                installed_branch: String::new(),
                installed_repo: String::new(),
                remote_sha: None,
                local_checkout_sha: None,
                update_available: false,
                detail: "flatpak".into(),
                checked_at: Some(12),
            },
        );
        report.recompute_summary();
        assert_eq!(
            report.summary,
            UpdateCheckSummary {
                eligible: 4,
                checked: 2,
                skipped: 1,
                updates_available: 1,
                errors: 1,
                unsupported: 1,
                total: 5,
                checking: 0,
                cancelled: false,
                finished: false,
            }
        );

        // Persistence between runs OUTSIDE Settings — Settings keys/format and app-sources.json untouched.
        let settings_before = paths.config.join("settings.json");
        fs::write(&settings_before, b"{\"custom\":true}").unwrap();
        let src_file = preferences_file(&paths.config);
        fs::write(&src_file, b"{\"entries\":{\"NexoraStudio\":{\"kind\":\"stable\"}},\"installed\":{},\"user_extra_field\":42}").unwrap();

        report.save(&paths.config).unwrap();
        let loaded = UpdateCheckReport::load(&paths.config);
        assert_eq!(loaded.records["A"].status, STATUS_AVAILABLE);
        assert_eq!(loaded.records["A"].channel, "Preview");
        assert_eq!(
            loaded.records["A"].installed_sha.as_deref(),
            Some(&*"1".repeat(40))
        );
        assert_eq!(
            loaded.records["A"].remote_sha.as_deref(),
            Some(&*"2".repeat(40))
        );
        assert_eq!(loaded.summary, report.summary);
        assert_eq!(
            fs::read_to_string(&src_file).unwrap(),
            "{\"entries\":{\"NexoraStudio\":{\"kind\":\"stable\"}},\"installed\":{},\"user_extra_field\":42}"
        );
        assert_eq!(
            fs::read_to_string(&settings_before).unwrap(),
            "{\"custom\":true}"
        );
        let default_settings = crate::Settings::default();
        assert_eq!(
            default_settings.apps.len(),
            16,
            "Settings default apps untouched"
        );
        assert!(default_settings.auto_check_updates);

        // Interrupted «Проверяется» never survives restart as a fake stuck status.
        report.records.get_mut("A").unwrap().status = STATUS_CHECKING.into();
        report.records.get_mut("A").unwrap().update_available = false;
        report.save(&paths.config).unwrap();
        let reloaded = UpdateCheckReport::load(&paths.config);
        assert_eq!(reloaded.records["A"].status, STATUS_SKIPPED);
        assert!(!reloaded.records["A"].update_available);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn b_eligibility_rules_never_guess_unknown_installed_sha_and_never_touch_packages_or_custom_for_packages(
    ) {
        let root = temp_dir("eligibility");
        let paths = make_paths(&root);
        let studio = app_named("NexoraStudio");
        let voice = app_named("NexoraVoice");
        let grab = app_named("NexoraGrab");
        let vlc = app_named("VLC");
        let obs = app_named("OBS Studio");
        let word = app_named("WordCraft");

        let prefs = AppSourcePreferences::load_for_paths(&paths);
        // Not installed -> skipped (even if a stray local checkout HEAD exists later, we never compare against checkout).
        assert!(skip_reason_for_git_app(&studio, &paths, &prefs)
            .unwrap()
            .contains("Bin/"));

        // Binary in Bin/ exists but NO installed SHA record -> still skipped with unknown SHA reason!
        install_fake_hub_binary(&studio, &paths);
        let reason_no_sha = skip_reason_for_git_app(&studio, &paths, &prefs).unwrap();
        assert!(reason_no_sha.contains("SHA установленной версии неизвестен"));
        assert!(reason_no_sha.contains("НЕ подставляет HEAD локального клона"));

        // Local checkout at some HEAD must not trick classification into saying «Обновлено» without prefs.installed.
        let sel = prefs.selection_for(&studio);
        assert_eq!(
            sel.branch,
            crate::STUDIO_BRANCH,
            "по умолчанию Studio проверяется на Stable main"
        );
        let rec_unknown = classify_remote_check(
            &studio,
            &sel,
            &prefs,
            Some("a".repeat(40)),
            true,
            Ok("a".repeat(40)),
            false,
        );
        assert_eq!(rec_unknown.status, STATUS_SKIPPED);
        assert!(!rec_unknown.update_available);

        // SHA-256 release, Flatpak, system package -> «Источник не поддерживается» with exact label and never Custom Git.
        for pkg_app in [&grab, &vlc, &obs, &word] {
            let r = unsupported_source_reason(pkg_app);
            assert!(
                r.is_some(),
                "{} must be unsupported for Git check",
                pkg_app.name
            );
            let ur = unsupported_record(pkg_app);
            assert_eq!(ur.status, STATUS_UNSUPPORTED);
            assert!(!ur.update_available);
            assert_eq!(skip_reason_for_git_app(pkg_app, &paths, &prefs), r);
            assert!(
                crate::app_sources::validate_custom_input("https://example.com/x.git", "main")
                    .is_ok(),
                "input validator validates syntax only"
            );
        }

        // Record installed SHA via successful record write -> compare against selected branch of selected repo.
        let rec_sha = "b".repeat(40);
        AppSourcePreferences::record_installed_for_app(
            &preferences_file(&paths.config),
            &studio.name,
            crate::app_sources::InstalledSourceRecord {
                repo_url: crate::STUDIO_REPO.into(),
                branch: crate::app_sources::STUDIO_PREVIEW_BRANCH.into(),
                commit_sha: rec_sha.clone(),
            },
        )
        .unwrap();
        let prefs2 = AppSourcePreferences::load_for_paths(&paths);
        assert!(skip_reason_for_git_app(&studio, &paths, &prefs2).is_none());
        let same = classify_remote_check(
            &studio,
            &sel,
            &prefs2,
            Some("c".repeat(40)), // checkout differs — must NOT affect comparison!
            true,
            Ok(rec_sha.clone()),
            false,
        );
        assert_eq!(same.status, STATUS_UP_TO_DATE);
        assert!(!same.update_available);

        let diff = classify_remote_check(
            &studio,
            &sel,
            &prefs2,
            Some(rec_sha.clone()), // even if local clone equals remote, installed SHA is what matters!
            true,
            Ok("d".repeat(40)),
            false,
        );
        assert_eq!(diff.status, STATUS_AVAILABLE);
        assert!(diff.update_available);
        assert_eq!(diff.installed_sha.as_deref(), Some(rec_sha.as_str()));

        // Network / branch error -> «Ошибка проверки», never «Обновлено», and installed SHA unchanged.
        let err_rec = classify_remote_check(
            &studio,
            &sel,
            &prefs2,
            None,
            true,
            Err("сервер недоступен".to_string()),
            false,
        );
        assert_eq!(err_rec.status, STATUS_ERROR);
        assert!(!err_rec.update_available);
        assert!(err_rec.detail.contains("сервер недоступен"));

        // Cancel -> «Пропущено», not «Обновлено» and not fake network error.
        let cancel_rec = classify_remote_check(
            &studio,
            &sel,
            &prefs2,
            None,
            true,
            Err("cancelled".into()),
            true,
        );
        assert_eq!(cancel_rec.status, STATUS_SKIPPED);
        assert!(!cancel_rec.update_available);

        // Voice independent from Studio: даже при явно включённом у Studio Preview-канале
        // Voice остаётся на своём main и не наследует ни ветку, ни репозиторий Studio.
        AppSourcePreferences::set_choice_for_app(
            &preferences_file(&paths.config),
            &studio.name,
            AppSourceChoice::Preview,
        )
        .unwrap();
        let prefs_voice_check = AppSourcePreferences::load_for_paths(&paths);
        let studio_prev_sel = prefs_voice_check.selection_for(&studio);
        assert_eq!(
            studio_prev_sel.branch,
            crate::app_sources::STUDIO_PREVIEW_BRANCH
        );
        let voice_sel = prefs_voice_check.selection_for(&voice);
        assert_eq!(voice_sel.branch, crate::STUDIO_BRANCH);
        assert_ne!(voice_sel.branch, studio_prev_sel.branch);
        assert_ne!(voice_sel.repo_url, studio_prev_sel.repo_url);

        // Custom choice on Studio keeps exact custom label and Custom forbidden on Grab/VLC (guard_selected_source_app).
        AppSourcePreferences::set_choice_for_app(
            &preferences_file(&paths.config),
            &studio.name,
            AppSourceChoice::Custom {
                repo_url: "https://example.invalid/custom-repo.git".into(),
                branch: "dev".into(),
            },
        )
        .unwrap();
        let custom_sel = AppSourcePreferences::load_for_paths(&paths).selection_for(&studio);
        assert_eq!(
            custom_sel.channel_name(),
            crate::app_sources::CUSTOM_SOURCE_LABEL
        );
        assert_eq!(
            custom_sel.source_label(),
            crate::app_sources::CUSTOM_SOURCE_LABEL
        );
        assert!(custom_sel.branch == "dev");

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn c_process_runner_timeout_cancel_and_ls_remote_against_local_git_remote() {
        let root = temp_dir("proc");
        let flag = AtomicBool::new(false);
        let cancel = crate::CancelSignal {
            shutdown: &flag,
            operation: None,
        };

        // 1) Hard timeout kills own process group quickly.
        let t0 = Instant::now();
        let err = run_capture_cancellable(
            "sleep",
            &["30"],
            None,
            Duration::from_millis(250),
            Some(&cancel),
        )
        .unwrap_err();
        assert!(err.contains("таймаут"), "{err}");
        assert!(
            t0.elapsed() < Duration::from_secs(8),
            "timeout took too long: {:?}",
            t0.elapsed()
        );

        // 2) Cancel flag from another thread stops `sleep 30` almost immediately and never touches others.
        let cancel_flag = Arc::new(AtomicBool::new(false));
        let cancel_ref_flag = Arc::clone(&cancel_flag);
        std::thread::spawn(move || {
            std::thread::sleep(Duration::from_millis(150));
            cancel_ref_flag.store(true, Ordering::Release);
        });
        let cs = crate::CancelSignal {
            shutdown: &flag,
            operation: Some(Arc::clone(&cancel_flag)),
        };
        let t1 = Instant::now();
        let cerr =
            run_capture_cancellable("sleep", &["30"], None, Duration::from_secs(60), Some(&cs))
                .unwrap_err();
        assert!(cerr.contains("отмен"), "{cerr}");
        assert!(
            t1.elapsed() < Duration::from_secs(8),
            "cancel took too long"
        );

        // 3) Real `git ls-remote` on local bare remote: exact branch SHA, missing branch error, nonexistent repo error, missing repo no main fallback.
        let bare = root.join("remote.git");
        let work = root.join("work");
        fs::create_dir_all(&bare).unwrap();
        fs::create_dir_all(&work).unwrap();
        git_ok(&root, &["init", "--bare", bare.to_str().unwrap()]);
        git_ok(&work, &["init", "-b", "main"]);
        fs::write(work.join("README"), b"v1").unwrap();
        git_ok(&work, &["add", "README"]);
        git_ok(&work, &["commit", "-m", "one"]);
        let preview_branch = crate::app_sources::STUDIO_PREVIEW_BRANCH;
        git_ok(&work, &["branch", preview_branch]);
        git_ok(&work, &["remote", "add", "origin", bare.to_str().unwrap()]);
        git_ok(&work, &["push", "origin", "main"]);
        git_ok(&work, &["push", "origin", preview_branch]);
        git_ok(&work, &["push", "origin", "main:refs/heads/some-other"]);

        let preview_sha = remote_branch_sha_cancellable(
            bare.to_str().unwrap(),
            preview_branch,
            Duration::from_secs(15),
            Some(&cancel),
        )
        .unwrap();
        let local_preview = git_ok(&work, &["rev-parse", preview_branch]);
        assert_eq!(preview_sha, local_preview);

        let missing_err = remote_branch_sha_cancellable(
            bare.to_str().unwrap(),
            "nonexistent-branch-xyz",
            Duration::from_secs(10),
            Some(&cancel),
        )
        .unwrap_err();
        assert!(missing_err.contains("nonexistent-branch-xyz"));
        assert!(missing_err.contains("fallback на main") || missing_err.contains("main"));

        let bad_repo_err = remote_branch_sha_cancellable(
            root.join("no-such-repo.git").to_str().unwrap(),
            "main",
            Duration::from_secs(10),
            Some(&cancel),
        )
        .unwrap_err();
        assert!(!bad_repo_err.trim().is_empty());
        assert!(bad_repo_err.contains("main"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn d_running_instances_detection_reads_proc_without_killing_anyone() {
        let root = temp_dir("proc-scan");
        let proc_root = root.join("proc");
        fs::create_dir_all(proc_root.join("4242")).unwrap();
        fs::write(proc_root.join("4242/comm"), b"my-fake-program\n").unwrap();
        fs::create_dir_all(proc_root.join("4243")).unwrap();
        fs::write(proc_root.join("4243/comm"), b"unrelated\n").unwrap();
        fs::create_dir_all(proc_root.join("self_dir")).unwrap();
        assert_eq!(
            running_instances_in(&proc_root, "my-fake-program"),
            vec![4242]
        );
        assert!(running_instances_in(&proc_root, "").is_empty());

        // Real live process started by us — detection never stops it, and we clean ONLY our own child group.
        // На Ubuntu 24.04 `/usr/bin/sleep` — multicall-бинарник uutils/cargo-coreutils, который при копировании
        // или запуске под чужим именем сам падает с exit(1) («unknown program» / «Security violation»), оставаясь
        // зомби. Вместо копирования coreutils запускаем `#!/bin/sh` скрипт под уникальным именем (по нему ядро
        // выставляет `comm` = `nx-live-detect-`), который запускает `sleep 15` и живёт всё это время без `exec`.
        // Своя process group позволяет убрать при очистке только наш скрипт и его дочерний `sleep`, не задевая
        // общую группу тестового раннера и чужие программы.
        #[cfg(target_os = "linux")]
        {
            let script_path = root.join("nx-live-detect-test-bin");
            fs::write(&script_path, b"#!/bin/sh\nsleep 15\n").unwrap();
            {
                use std::os::unix::fs::PermissionsExt;
                fs::set_permissions(&script_path, fs::Permissions::from_mode(0o755)).unwrap();
            }
            let stderr_log = root.join("proc-script-stderr.log");
            let stderr_file = fs::File::create(&stderr_log).unwrap();
            let mut proc_script = Command::new(&script_path);
            proc_script
                .stdin(Stdio::null())
                .stdout(Stdio::null())
                .stderr(Stdio::from(stderr_file));
            {
                use std::os::unix::process::CommandExt;
                proc_script.process_group(0);
            }
            let mut child = proc_script.spawn().unwrap();
            std::thread::sleep(Duration::from_millis(150));
            let found = running_instances("nx-live-detect-test-bin");
            assert!(
                found.contains(&child.id()),
                "expected to find own child {} in {:?}",
                child.id(),
                found
            );
            let child_status = child.try_wait();
            if !matches!(&child_status, Ok(None)) {
                let err_text = fs::read_to_string(&stderr_log).unwrap_or_default();
                panic!(
                    "running_instances must NOT kill or signal the process it detects; try_wait={child_status:?}; stderr={err_text:?}"
                );
            }
            let warn = running_warning_for_pids("TestApp", &found);
            assert!(warn.contains("НЕ закрывается принудительно"));
            assert!(warn.contains("при следующем запуске"));

            let pgid = format!("-{}", child.id());
            let _ = Command::new("kill").args(["-KILL", "--", &pgid]).status();
            let _ = child.kill();
            let _ = child.wait();
        }
        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn e_end_to_end_unified_check_against_local_git_remote_exact_counters_and_no_fallback() {
        let root = temp_dir("e2e-check");
        let paths = make_paths(&root.join("hub"));
        let bare = root.join("bare-remote.git");
        let work = root.join("work");
        fs::create_dir_all(&bare).unwrap();
        fs::create_dir_all(&work).unwrap();
        git_ok(&root, &["init", "--bare", bare.to_str().unwrap()]);
        git_ok(&work, &["init", "-b", "main"]);
        fs::write(
            work.join("Cargo.toml"),
            b"[package]\nname = \"kadrix-studio\"\nversion = \"0.1.0\"\n",
        )
        .unwrap();
        fs::create_dir_all(work.join("src")).unwrap();
        fs::write(work.join("src/main.rs"), b"fn main() {}\n").unwrap();
        git_ok(&work, &["add", "."]);
        git_ok(&work, &["commit", "-m", "initial"]);
        git_ok(
            &work,
            &["branch", crate::app_sources::STUDIO_PREVIEW_BRANCH],
        );
        git_ok(&work, &["remote", "add", "origin", bare.to_str().unwrap()]);
        git_ok(&work, &["push", "origin", "main"]);
        git_ok(
            &work,
            &["push", "origin", crate::app_sources::STUDIO_PREVIEW_BRANCH],
        );

        let remote_branch = crate::app_sources::STUDIO_PREVIEW_BRANCH;
        let sha1 = remote_branch_sha_cancellable(
            bare.to_str().unwrap(),
            remote_branch,
            Duration::from_secs(15),
            None,
        )
        .unwrap();

        let studio = app_named("NexoraStudio");
        install_fake_hub_binary(&studio, &paths);
        let src_file = preferences_file(&paths.config);
        // Custom source pointing to local bare git remote, branch = exact Preview-named branch in bare remote.
        AppSourcePreferences::set_choice_for_app(
            &src_file,
            &studio.name,
            AppSourceChoice::Custom {
                repo_url: bare.to_str().unwrap().to_string(),
                branch: remote_branch.to_string(),
            },
        )
        .unwrap();
        AppSourcePreferences::record_installed_for_app(
            &src_file,
            &studio.name,
            crate::app_sources::InstalledSourceRecord {
                repo_url: bare.to_str().unwrap().to_string(),
                branch: remote_branch.to_string(),
                commit_sha: sha1.clone(),
            },
        )
        .unwrap();

        // Put a fake user ~/.local/bin external guard in local_bin via HOME? No env changes: put an external-like file inside root and verify untouched.
        let external_guard = root.join("external-user-copy");
        fs::write(&external_guard, b"USER-EXTERNAL-KEEP").unwrap();

        let flag = AtomicBool::new(false);
        let cancel = crate::CancelSignal {
            shutdown: &flag,
            operation: None,
        };
        let (tx, rx) = crossbeam_channel::unbounded();
        let scope = crate::Settings::default().apps;
        assert_eq!(scope.len(), 16);

        // Run 1: installed SHA == remote HEAD -> Studio «Обновлено», Voice (uninstalled) «Пропущено», other 14 «Источник не поддерживается».
        let mut cache = HashMap::new();
        let r1 = perform_update_check(
            &scope,
            &paths,
            &tx,
            &cancel,
            Duration::from_secs(15),
            &mut cache,
        );
        assert_eq!(r1.summary.total, 16);
        assert_eq!(r1.summary.unsupported, 14);
        assert_eq!(r1.summary.eligible, 2);
        assert_eq!(r1.summary.checked, 1);
        assert_eq!(r1.summary.updates_available, 0);
        assert_eq!(r1.summary.skipped, 1);
        assert_eq!(r1.summary.errors, 0);
        assert_eq!(r1.summary.checking, 0);
        assert!(r1.summary.finished);
        assert_eq!(r1.records[&studio.name].status, STATUS_UP_TO_DATE);
        assert!(!r1.records[&studio.name].update_available);
        assert_eq!(r1.records["NexoraVoice"].status, STATUS_SKIPPED);
        assert_eq!(r1.records["NexoraGrab"].status, STATUS_UNSUPPORTED);
        assert_eq!(r1.records["VLC"].status, STATUS_UNSUPPORTED);
        assert_eq!(r1.records["OBS Studio"].status, STATUS_UNSUPPORTED);

        // Load again from disk (simulates restarting Hub).
        let disk1 = UpdateCheckReport::load(&paths.config);
        assert_eq!(disk1.records[&studio.name].status, STATUS_UP_TO_DATE);
        assert_eq!(disk1.records["NexoraVoice"].status, STATUS_SKIPPED);

        // Commit a NEW remote commit on the custom branch -> Studio «Доступно обновление».
        git_ok(&work, &["checkout", remote_branch]);
        fs::write(
            work.join("src/main.rs"),
            b"fn main() { println!(\"v2\"); }\n",
        )
        .unwrap();
        git_ok(&work, &["add", "."]);
        git_ok(&work, &["commit", "-m", "second"]);
        git_ok(&work, &["push", "origin", remote_branch]);
        let sha2 = remote_branch_sha_cancellable(
            bare.to_str().unwrap(),
            remote_branch,
            Duration::from_secs(15),
            None,
        )
        .unwrap();
        assert_ne!(sha1, sha2);

        let r2 = perform_update_check(
            &scope,
            &paths,
            &tx,
            &cancel,
            Duration::from_secs(15),
            &mut cache,
        );
        assert_eq!(r2.records[&studio.name].status, STATUS_AVAILABLE);
        assert!(r2.records[&studio.name].update_available);
        assert_eq!(r2.summary.checked, 1);
        assert_eq!(r2.summary.updates_available, 1);
        assert_eq!(r2.summary.skipped, 1);
        assert_eq!(r2.summary.errors, 0);
        assert!(cache.get(&studio.name) == Some(&true));
        assert!(!cache.contains_key("VLC") || cache.get("VLC") == Some(&false));

        // Missing selected branch -> «Ошибка проверки», never «Обновлено», no fallback to main!
        AppSourcePreferences::set_choice_for_app(
            &src_file,
            &studio.name,
            AppSourceChoice::Custom {
                repo_url: bare.to_str().unwrap().to_string(),
                branch: "branch-missing-999".to_string(),
            },
        )
        .unwrap();
        let r3 = perform_update_check(
            &scope,
            &paths,
            &tx,
            &cancel,
            Duration::from_secs(15),
            &mut cache,
        );
        assert_eq!(r3.records[&studio.name].status, STATUS_ERROR);
        assert!(!r3.records[&studio.name].update_available);
        assert_eq!(r3.summary.errors, 1);
        assert_eq!(r3.summary.checked, 0);
        assert_eq!(r3.summary.updates_available, 0);
        assert!(r3.records[&studio.name]
            .detail
            .contains("branch-missing-999"));
        assert!(r3.records[&studio.name].detail.contains("main"));
        // Saved single-record partial errors still show on other cards? Studio errored, Voice skipped:
        assert_eq!(r3.records["NexoraVoice"].status, STATUS_SKIPPED);

        // Single-app check of ONLY Voice does NOT wipe Studio's persisted result in `records` on disk,
        // while `summary` counters refer to single-app `last_scope` (Voice skipped, total=1).
        let voice_app = app_named("NexoraVoice");
        let r4 = perform_update_check(
            &[voice_app],
            &paths,
            &tx,
            &cancel,
            Duration::from_secs(15),
            &mut cache,
        );
        assert_eq!(r4.summary.total, 1);
        assert_eq!(r4.summary.skipped, 1);
        assert_eq!(r4.records["NexoraVoice"].status, STATUS_SKIPPED);
        let disk_after_single = UpdateCheckReport::load(&paths.config);
        assert_eq!(
            disk_after_single.records[&studio.name].status, STATUS_ERROR,
            "одиночная проверка другой программы не затирает сохранённый результат Studio на диске"
        );

        // Settings files never written or touched by update check.
        assert!(!paths.config.join("settings.json").exists());
        assert!(!paths.config.join("apps.json").exists());
        assert_eq!(fs::read(&external_guard).unwrap(), b"USER-EXTERNAL-KEEP");

        // Drain rx to ensure events flow and have UpdateReportUpdated / UpdateCheckFinished.
        let mut saw_report_ev = false;
        let mut saw_finished_ev = false;
        for ev in rx.try_iter() {
            match ev {
                crate::Event::UpdateReportUpdated(_) => saw_report_ev = true,
                crate::Event::UpdateCheckFinished { .. } => saw_finished_ev = true,
                _ => {}
            }
        }
        assert!(saw_report_ev && saw_finished_ev);

        // Cancellation during scope leaves NO «Проверяется» and marks unqueried as «Пропущено».
        let flag2 = AtomicBool::new(true);
        let cancel2 = crate::CancelSignal {
            shutdown: &flag2,
            operation: None,
        };
        // Re-enable Studio on an existing branch so it would normally be queried.
        AppSourcePreferences::set_choice_for_app(
            &src_file,
            &studio.name,
            AppSourceChoice::Custom {
                repo_url: bare.to_str().unwrap().to_string(),
                branch: remote_branch.to_string(),
            },
        )
        .unwrap();
        let r5 = perform_update_check(
            &[studio.clone()],
            &paths,
            &tx,
            &cancel2,
            Duration::from_secs(15),
            &mut cache,
        );
        assert_ne!(r5.records[&studio.name].status, STATUS_CHECKING);
        assert_ne!(r5.records[&studio.name].status, STATUS_UP_TO_DATE);
        assert_eq!(r5.records[&studio.name].status, STATUS_SKIPPED);
        assert!(r5.summary.cancelled);

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn f_card_badges_exact_and_restore_update_only_when_matching_and_hub_managed() {
        use std::os::unix::fs::PermissionsExt;
        let root = temp_dir("card-badge");
        let paths = make_paths(&root);
        let apps = crate::Settings::default().apps;
        let studio = apps.iter().find(|a| a.name == "NexoraStudio").unwrap();
        let grab = apps.iter().find(|a| a.name == "NexoraGrab").unwrap();
        let prefs_file = crate::app_sources::preferences_file(&paths.config);
        let prefs_empty = crate::app_sources::AppSourcePreferences::load(&prefs_file);
        let empty_report = UpdateCheckReport::load(&paths.config);

        let (b0, _) = card_check_badge(studio, &paths, &prefs_empty, &empty_report, false);
        assert_eq!(b0, STATUS_SKIPPED, "не установлена в Bin/ -> Пропущено");

        let bin_path = paths.binary(studio);
        fs::write(&bin_path, b"#!/bin/sh\nexit 0\n").unwrap();
        fs::set_permissions(&bin_path, fs::Permissions::from_mode(0o755)).unwrap();

        let (b1, reason1) = card_check_badge(studio, &paths, &prefs_empty, &empty_report, false);
        assert_eq!(
            b1, STATUS_SKIPPED,
            "неизвестный установленный SHA -> Пропущено"
        );
        assert!(reason1.contains("SHA установленной версии неизвестен"));

        let (bg, _) = card_check_badge(grab, &paths, &prefs_empty, &empty_report, false);
        assert_eq!(
            bg, STATUS_UNSUPPORTED,
            "Grab SHA-256 релиз -> Источник не поддерживается"
        );

        let sha_a = "1".repeat(40);
        let sha_b = "2".repeat(40);
        crate::app_sources::AppSourcePreferences::record_installed_for_app(
            &prefs_file,
            "NexoraStudio",
            crate::app_sources::InstalledSourceRecord {
                commit_sha: sha_a.clone(),
                branch: crate::STUDIO_BRANCH.to_string(),
                repo_url: crate::STUDIO_REPO.to_string(),
            },
        )
        .unwrap();
        let prefs_default = crate::app_sources::AppSourcePreferences::load(&prefs_file);
        assert_eq!(
            prefs_default.selection_for(studio).branch,
            crate::STUDIO_BRANCH,
            "до явного выбора канала Studio на Stable main"
        );
        crate::app_sources::AppSourcePreferences::set_choice_for_app(
            &prefs_file,
            &studio.name,
            crate::app_sources::AppSourceChoice::Preview,
        )
        .unwrap();
        let prefs = crate::app_sources::AppSourcePreferences::load(&prefs_file);
        let sel = prefs.selection_for(studio);
        assert_eq!(sel.branch, crate::app_sources::STUDIO_PREVIEW_BRANCH);
        assert_eq!(sel.channel_name(), "Preview");

        let mut report = UpdateCheckReport::default();
        report.upsert(UpdateCheckRecord {
            app_name: studio.name.clone(),
            status: STATUS_AVAILABLE.to_string(),
            channel: sel.channel_name(),
            branch: sel.branch.clone(),
            repo_url: sel.repo_url.clone(),
            source_label: sel.source_label(),
            is_custom: sel.is_custom,
            installed_sha: Some(sha_a.clone()),
            installed_branch: crate::STUDIO_BRANCH.to_string(),
            installed_repo: crate::STUDIO_REPO.to_string(),
            remote_sha: Some(sha_b.clone()),
            local_checkout_sha: None,
            update_available: true,
            detail: "Сервер ветки Preview отдал другой SHA".to_string(),
            checked_at: Some(10),
        });
        assert_eq!(
            card_check_badge(studio, &paths, &prefs, &report, false).0,
            STATUS_AVAILABLE
        );
        assert!(verified_update_available_from_report(
            studio, &paths, &prefs, &report
        ));

        crate::app_sources::AppSourcePreferences::set_choice_for_app(
            &prefs_file,
            "NexoraStudio",
            crate::app_sources::AppSourceChoice::Stable,
        )
        .unwrap();
        let prefs_stable = crate::app_sources::AppSourcePreferences::load(&prefs_file);
        assert_eq!(
            prefs_stable.selection_for(studio).branch,
            crate::STUDIO_BRANCH
        );
        assert_eq!(
            card_check_badge(studio, &paths, &prefs_stable, &report, false).0,
            STATUS_SKIPPED
        );
        assert!(!verified_update_available_from_report(
            studio,
            &paths,
            &prefs_stable,
            &report
        ));
        assert_eq!(
            card_check_badge(studio, &paths, &prefs_stable, &report, true).0,
            STATUS_CHECKING
        );

        let _ = fs::remove_dir_all(&root);
    }
}
