//! Per-card Git source/channel selection, isolated checkouts and verified builds for Hub.
//!
//! Stored in `Config/app-sources.json` (never inside `Settings`, so `Settings` serde layout and
//! `apps.json` migration records stay untouched). Custom Git sources never apply to Flatpak,
//! SHA-256-checked release downloads or system packages.

use crossbeam_channel::Sender;
use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    fs,
    path::{Path, PathBuf},
    process::{Command, Stdio},
};

pub(crate) const STUDIO_PREVIEW_BRANCH: &str = "arena/e94b1e65-nexorastudio";
pub(crate) const CUSTOM_SOURCE_LABEL: &str = "Источник пользователя / не проверен";
const APP_SOURCE_PREFS_VERSION: u32 = 1;

const STUDIO_PREVIEW_WARNING: &str = "Preview — не стабильный релиз: ветка arena/e94b1e65-nexorastudio не влита в main и использует формат проекта v6 (бины медиатеки). Старые сборки main без поддержки v6 откажутся открывать такие проекты с ошибкой версии, а сохранение проекта из старой сборки может потерять поля формата v5/v6 (настройки треков, флаги прокси, бины медиатеки) — проверяйте Preview только на копиях проектов. Сам Hub не открывает и не сохраняет проекты пользователя.";

pub(crate) fn studio_preview_warning() -> &'static str {
    STUDIO_PREVIEW_WARNING
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case")]
pub(crate) enum AppSourceChoice {
    Stable,
    Preview,
    Custom { repo_url: String, branch: String },
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub(crate) struct InstalledSourceRecord {
    #[serde(default)]
    pub repo_url: String,
    #[serde(default)]
    pub branch: String,
    #[serde(default)]
    pub commit_sha: String,
}

fn default_prefs_version() -> u32 {
    APP_SOURCE_PREFS_VERSION
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub(crate) struct AppSourcePreferences {
    #[serde(default = "default_prefs_version")]
    pub version: u32,
    #[serde(default)]
    pub entries: BTreeMap<String, AppSourceChoice>,
    #[serde(default)]
    pub installed: BTreeMap<String, InstalledSourceRecord>,
    #[serde(flatten)]
    pub extra: BTreeMap<String, serde_json::Value>,
}

impl Default for AppSourcePreferences {
    fn default() -> Self {
        Self {
            version: APP_SOURCE_PREFS_VERSION,
            entries: BTreeMap::new(),
            installed: BTreeMap::new(),
            extra: BTreeMap::new(),
        }
    }
}

impl AppSourcePreferences {
    pub(crate) fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<Self>(&text).ok())
            .map(|mut prefs| {
                if prefs.version == 0 {
                    prefs.version = APP_SOURCE_PREFS_VERSION;
                }
                prefs
            })
            .unwrap_or_default()
    }

    pub(crate) fn load_for_paths(paths: &crate::AppPaths) -> Self {
        Self::load(&preferences_file(&paths.config))
    }

    pub(crate) fn save_to(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)
                .map_err(|e| format!("Не удалось создать папку {}: {e}", parent.display()))?;
        }
        let data = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Не удалось сериализовать выбор источников: {e}"))?;
        crate::atomic_write_text(path, &data)
    }

    /// Migrates/initializes the stored file for Hub: Studio starts on the Stable preset (`main`)
    /// when no choice was stored yet (persisted on disk); an explicit Preview/Custom choice,
    /// every already-stored record for other cards and extra fields survive unchanged.
    pub(crate) fn initialize_defaults(path: &Path) -> Result<Self, String> {
        let mut prefs = Self::load(path);
        let mut changed = !path.is_file();
        if !prefs.entries.contains_key("NexoraStudio") {
            prefs
                .entries
                .insert("NexoraStudio".to_string(), AppSourceChoice::Stable);
            changed = true;
        }
        if prefs.version != APP_SOURCE_PREFS_VERSION {
            prefs.version = APP_SOURCE_PREFS_VERSION;
            changed = true;
        }
        if changed {
            prefs.save_to(path)?;
        }
        Ok(prefs)
    }

    /// Updates ONLY one card's choice on disk (read-modify-write so other cards' records survive).
    pub(crate) fn set_choice_for_app(
        path: &Path,
        app_name: &str,
        choice: AppSourceChoice,
    ) -> Result<(), String> {
        let _guard = prefs_file_lock().lock().unwrap_or_else(|p| p.into_inner());
        let mut prefs = Self::load(path);
        prefs.entries.insert(app_name.to_string(), choice);
        prefs.version = APP_SOURCE_PREFS_VERSION;
        prefs.save_to(path)
    }

    pub(crate) fn record_installed_for_app(
        path: &Path,
        app_name: &str,
        record: InstalledSourceRecord,
    ) -> Result<(), String> {
        let _guard = prefs_file_lock().lock().unwrap_or_else(|p| p.into_inner());
        let mut prefs = Self::load(path);
        prefs.installed.insert(app_name.to_string(), record);
        prefs.save_to(path)
    }

    /// Сбрасывает ТОЛЬКО запись установленного SHA программы (`installed`), не меняя выбранный канал/
    /// источник (`entries`), чужие записи и неизвестные дополнительные поля (`extra` сохраняются serde).
    pub(crate) fn clear_installed_for_app(path: &Path, app_name: &str) -> Result<(), String> {
        let _guard = prefs_file_lock().lock().unwrap_or_else(|p| p.into_inner());
        let mut prefs = Self::load(path);
        if prefs.installed.remove(app_name).is_some() {
            prefs.save_to(path)?;
        }
        Ok(())
    }

    pub(crate) fn selection_for(&self, app: &crate::AppEntry) -> GitSourceSelection {
        let stored = self.entries.get(&app.name);
        if supports_studio_presets(app) {
            return match stored {
                Some(AppSourceChoice::Preview) => GitSourceSelection {
                    repo_url: crate::STUDIO_REPO.to_string(),
                    branch: STUDIO_PREVIEW_BRANCH.to_string(),
                    channel: Some(crate::SourceChannel::Preview),
                    is_custom: false,
                },
                Some(AppSourceChoice::Custom { repo_url, branch }) => GitSourceSelection {
                    repo_url: repo_url.clone(),
                    branch: branch.clone(),
                    channel: None,
                    is_custom: true,
                },
                // Предустановленный выбор Studio для релиза — стабильный Stable (`main`);
                // Preview включается только явным выбором пользователя (`AppSourceChoice::Preview`).
                Some(AppSourceChoice::Stable) | None => GitSourceSelection {
                    repo_url: crate::STUDIO_REPO.to_string(),
                    branch: crate::STUDIO_BRANCH.to_string(),
                    channel: Some(crate::SourceChannel::Stable),
                    is_custom: false,
                },
            };
        }
        if supports_custom_git_source(app) {
            if let Some(AppSourceChoice::Custom { repo_url, branch }) = stored {
                return GitSourceSelection {
                    repo_url: repo_url.clone(),
                    branch: branch.clone(),
                    channel: None,
                    is_custom: true,
                };
            }
        }
        // Другие карточки никогда не наследуют выбор Studio.
        let repo_url = crate::source_git_repo(app).unwrap_or("").to_string();
        let branch = crate::source_branch(app)
            .unwrap_or(crate::STUDIO_BRANCH)
            .to_string();
        GitSourceSelection {
            repo_url,
            branch,
            channel: Some(crate::SourceChannel::Stable),
            is_custom: false,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct GitSourceSelection {
    pub repo_url: String,
    pub branch: String,
    pub channel: Option<crate::SourceChannel>,
    pub is_custom: bool,
}

impl GitSourceSelection {
    pub(crate) fn channel_name(&self) -> String {
        if self.is_custom {
            return CUSTOM_SOURCE_LABEL.to_string();
        }
        match &self.channel {
            Some(crate::SourceChannel::Preview) => "Preview".to_string(),
            _ => "Stable".to_string(),
        }
    }

    pub(crate) fn source_label(&self) -> String {
        if self.is_custom {
            CUSTOM_SOURCE_LABEL.to_string()
        } else {
            format!("Официальный Git-репозиторий {}", self.repo_url)
        }
    }

    pub(crate) fn is_preview_channel(&self) -> bool {
        !self.is_custom && matches!(&self.channel, Some(crate::SourceChannel::Preview))
    }

    pub(crate) fn card_channel_branch_text(&self) -> String {
        format!("{} · {}", self.channel_name(), self.branch)
    }

    /// Чистое вычисление папки клона (без сети и процессов):
    /// канонический Stable (`main`) использует прежний `paths.app(app)`, а Preview и любой
    /// пользовательский источник/ветка получают отдельную папку с хешем URL+ветки — старый клон
    /// при смене источника НЕ удаляется и НЕ перезаписывается.
    pub(crate) fn checkout_dir(&self, paths: &crate::AppPaths, app: &crate::AppEntry) -> PathBuf {
        let is_canonical_stable = !self.is_custom
            && self.branch == crate::source_branch(app).unwrap_or("")
            && crate::same_source_repo(&self.repo_url, crate::source_git_repo(app).unwrap_or(""));
        if is_canonical_stable {
            return paths.app(app);
        }
        let key = format!("{}\n{}\n{}", app.name, self.repo_url, self.branch);
        let hash = fnv1a_64(key.as_bytes());
        paths
            .apps
            .join(format!("{}-src-{hash:016x}", crate::safe_folder(&app.name)))
    }
}

fn fnv1a_64(bytes: &[u8]) -> u64 {
    let mut hash: u64 = 0xcbf29ce484222325;
    for &byte in bytes {
        hash ^= u64::from(byte);
        hash = hash.wrapping_mul(0x100000001b3);
    }
    hash
}

pub(crate) fn preferences_file(config_dir: &Path) -> PathBuf {
    config_dir.join("app-sources.json")
}

fn prefs_file_lock() -> &'static std::sync::Mutex<()> {
    static LOCK: std::sync::OnceLock<std::sync::Mutex<()>> = std::sync::OnceLock::new();
    LOCK.get_or_init(|| std::sync::Mutex::new(()))
}

/// Только Git-сборки из исходного кода (Studio/Voice с каноническим URL и без Flatpak/SHA256/system):
/// пользовательский Git URL никогда не обходит проверку официального Flatpak ID, SHA-256 релизного
/// файла или системного пакетного менеджера.
pub(crate) fn supports_custom_git_source(app: &crate::AppEntry) -> bool {
    crate::catalog_availability(app) == crate::CatalogAvailability::Available
        && crate::catalog_install_enabled(app)
        && !crate::is_archived_catalog_app(app)
        && !crate::is_external_catalog_app(app)
        && crate::source_git_repo(app).is_some_and(|repo| crate::same_source_repo(&app.repo, repo))
        && crate::source_package_name(app).is_some()
        && crate::flatpak_ref(app).is_none()
        && crate::flatpak_download(app).is_none()
        && crate::system_package(app).is_none()
        && crate::binary_release_download(app).is_none()
        && crate::is_safe_binary_name(&app.binary)
}

pub(crate) fn supports_studio_presets(app: &crate::AppEntry) -> bool {
    app.name == "NexoraStudio"
        && app.binary == "kadrix-studio"
        && crate::same_source_repo(&app.repo, crate::STUDIO_REPO)
        && crate::source_git_repo(app) == Some(crate::STUDIO_REPO)
        && crate::source_package_name(app) == Some("kadrix-studio")
        && supports_custom_git_source(app)
}

pub(crate) fn supports_source_choice(app: &crate::AppEntry) -> bool {
    supports_studio_presets(app) || supports_custom_git_source(app)
}

pub(crate) fn custom_git_source_explanation() -> &'static str {
    "Пользовательский Git-источник доступен только для сборок из Git-исходников с проверкой Cargo-пакета и бинарника (для NexoraStudio — kadrix-studio / kadrix-studio). Для карточек с официальным Flatpak ID/Flathub, файлом релиза с проверкой SHA-256 или системным пакетом пользовательский Git URL запрещён — их официальные проверки не ослабляются."
}

pub(crate) fn guard_selected_source_app(app: &crate::AppEntry) -> Result<(), String> {
    if crate::is_archived_catalog_app(app) {
        return Err(crate::catalog_block_reason(app));
    }
    if crate::system_package(app).is_some()
        || crate::flatpak_ref(app).is_some()
        || crate::flatpak_download(app).is_some()
        || crate::binary_release_download(app).is_some()
        || crate::is_external_catalog_app(app)
    {
        return Err(format!(
            "Карточка «{}» ставится из пакетного источника (Flatpak/SHA-256 релиз/системный пакет) — пользовательский Git URL и канал ветки здесь запрещены, чтобы не обходить проверку официального источника и контрольных сумм.",
            app.name
        ));
    }
    if crate::catalog_availability(app) != crate::CatalogAvailability::Available
        || !crate::catalog_install_enabled(app)
    {
        return Err(crate::catalog_block_reason(app));
    }
    if crate::source_package_name(app).is_none() || !crate::is_safe_binary_name(&app.binary) {
        return Err(format!(
            "Для карточки «{}» не определён проверенный Cargo-пакет или допустимое имя бинарника.",
            app.name
        ));
    }
    Ok(())
}

pub(crate) fn validate_repo_and_branch(repo_url: &str, branch: &str) -> Result<(), String> {
    let url = repo_url.trim();
    if url.is_empty() || url != repo_url || url.starts_with('-') {
        return Err(
            "URL Git-репозитория пуст или начинается с недопустимого символа/пробела".into(),
        );
    }
    if url.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err(
            "URL Git-репозитория не должен содержать пробелов или управляющих символов".into(),
        );
    }
    let allowed_prefix = url.starts_with("https://")
        || url.starts_with("http://")
        || url.starts_with("ssh://")
        || url.starts_with("git://")
        || url.starts_with("file://")
        || url.starts_with('/');
    if !allowed_prefix {
        return Err(format!(
            "Недопустимый формат URL Git-репозитория «{url}» (ожидается https://… или путь к локальному репозиторию)"
        ));
    }
    if branch != branch.trim() || !crate::is_safe_ref_name(branch) {
        return Err(format!(
            "Недопустимое имя ветки/ref «{branch}» (разрешены латиница, цифры, '.', '_', '-', '/' без '..', пробелов и начального '-')"
        ));
    }
    if branch.starts_with("refs/") || branch == "HEAD" {
        return Err(format!(
            "Укажите имя ветки (например {STUDIO_PREVIEW_BRANCH} или main), а не специальный ref «{branch}»"
        ));
    }
    Ok(())
}

pub(crate) fn validate_custom_input(repo_url: &str, branch: &str) -> Result<(), String> {
    validate_repo_and_branch(repo_url, branch)
}

/// Единый безопасный запуск процесса без shell: `stdout` возвращается отдельно от `stderr`
/// (важно для `git ls-remote` и `cargo metadata`, чтобы предупреждения в stderr не ломали парсинг).
fn run_capture(program: &str, args: &[&str], cwd: Option<&Path>) -> Result<String, String> {
    let mut command = Command::new(program);
    command
        .args(args)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if program == "git" {
        command
            .env("GIT_TERMINAL_PROMPT", "0")
            .env("GIT_HTTP_LOW_SPEED_LIMIT", "1000")
            .env("GIT_HTTP_LOW_SPEED_TIME", "30");
    }
    if let Some(dir) = cwd {
        command.current_dir(dir);
    }
    let output = command.output().map_err(|error| {
        format!("Не удалось запустить {program} (проверьте, что он установлен и доступен в PATH): {error}")
    })?;
    if output.status.success() {
        return Ok(String::from_utf8_lossy(&output.stdout).to_string());
    }
    let stderr = String::from_utf8_lossy(&output.stderr);
    let details = stderr
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .rev()
        .take(4)
        .collect::<Vec<_>>()
        .into_iter()
        .rev()
        .collect::<Vec<_>>()
        .join(" | ");
    let stdout_hint = String::from_utf8_lossy(&output.stdout)
        .trim()
        .chars()
        .take(240)
        .collect::<String>();
    Err(format!(
        "{program} завершился с кодом {}{}",
        output.status.code().unwrap_or(-1),
        if !details.is_empty() {
            format!(": {details}")
        } else if !stdout_hint.is_empty() {
            format!(": {stdout_hint}")
        } else {
            String::new()
        }
    ))
}

/// Актуальный remote HEAD ТОЛЬКО выбранной ветки (`git ls-remote` по серверу, без локального клона
/// и без поиска «самой новой» или случайной ветки). Никакого fallback на `main` при ошибке.
pub(crate) fn remote_head_sha(repo_url: &str, branch: &str) -> Result<String, String> {
    crate::update_state::remote_branch_sha_cancellable(
        repo_url,
        branch,
        std::time::Duration::from_secs(30),
        None,
    )
}

/// Отменяемый и ограниченный по времени запрос HEAD строго выбранной ветки из выбранного репозитория.
pub(crate) fn remote_head_sha_cancellable(
    repo_url: &str,
    branch: &str,
    cancel: &crate::CancelSignal<'_>,
) -> Result<String, String> {
    crate::update_state::remote_branch_sha_cancellable(
        repo_url,
        branch,
        std::time::Duration::from_secs(30),
        Some(cancel),
    )
}

pub(crate) fn local_head_sha(source_dir: &Path) -> Option<String> {
    if !source_dir.join(".git").exists() {
        return None;
    }
    run_capture("git", &["rev-parse", "HEAD"], Some(source_dir))
        .ok()
        .and_then(|text| {
            let sha = text.trim().to_ascii_lowercase();
            if crate::is_valid_commit_sha(&sha) {
                Some(sha)
            } else {
                None
            }
        })
}

pub(crate) fn update_available_for(remote_head: &str, local_sha: Option<&str>) -> bool {
    crate::is_valid_commit_sha(remote_head)
        && local_sha.is_none_or(|local| local.trim().to_ascii_lowercase() != remote_head)
}

/// Проверка обновления для Git-сборки с выбранным источником/каналом: сначала читается текущий
/// remote HEAD выбранного ref (`git ls-remote`), а не устаревший локальный клон.
#[derive(Clone, Debug)]
pub(crate) struct SelectedRemoteCheck {
    pub(crate) app_name: String,
    pub(crate) repo_url: String,
    pub(crate) branch: String,
    pub(crate) remote_sha: String,
    pub(crate) local_sha: Option<String>,
    pub(crate) update_available: bool,
}

pub(crate) fn check_selected_source_snapshot(
    app: &crate::AppEntry,
    paths: &crate::AppPaths,
) -> Result<SelectedRemoteCheck, String> {
    guard_selected_source_app(app)?;
    let prefs = AppSourcePreferences::load_for_paths(paths);
    let selection = prefs.selection_for(app);
    let remote_sha = remote_head_sha(&selection.repo_url, &selection.branch)?;
    let checkout = selection.checkout_dir(paths, app);
    let checkout_sha = local_head_sha(&checkout);
    let recorded_sha = prefs
        .installed
        .get(&app.name)
        .filter(|rec| {
            rec.branch == selection.branch
                && crate::same_source_repo(&rec.repo_url, &selection.repo_url)
                && crate::is_valid_commit_sha(&rec.commit_sha)
        })
        .map(|rec| rec.commit_sha.trim().to_ascii_lowercase());
    // Сравниваем с записанным SHA реально установленного в Bin/ бинарника Hub, а не с HEAD локального клона.
    // Неустановленная программа или неизвестный установленный SHA НИКОГДА не помечаются как update_available.
    let installed_now = crate::is_managed_hub_binary(app, paths);
    let update = installed_now
        && recorded_sha
            .as_deref()
            .is_some_and(|installed| update_available_for(&remote_sha, Some(installed)));
    Ok(SelectedRemoteCheck {
        app_name: app.name.clone(),
        repo_url: selection.repo_url.clone(),
        branch: selection.branch.clone(),
        remote_sha: remote_sha.clone(),
        local_sha: checkout_sha,
        update_available: update,
    })
}

pub(crate) fn check_selected_source_update(
    app: &crate::AppEntry,
    paths: &crate::AppPaths,
) -> Result<bool, String> {
    Ok(check_selected_source_snapshot(app, paths)?.update_available)
}

/// Чистая проверка Cargo metadata: существует пакет `package_name` И у ЭТОГО пакета есть
/// бинарная цель (`kind` содержит `bin`) с именем `binary`. Не путается в бинарниках соседних пакетов.
pub(crate) fn verify_cargo_package_and_binary(
    metadata_json: &str,
    package_name: &str,
    binary: &str,
) -> Result<(), String> {
    let value: serde_json::Value = serde_json::from_str(metadata_json)
        .map_err(|error| format!("cargo metadata вернул нечитаемый JSON: {error}"))?;
    let packages = value
        .get("packages")
        .and_then(|v| v.as_array())
        .ok_or_else(|| "В ответе cargo metadata отсутствует список packages".to_string())?;
    let names: Vec<&str> = packages
        .iter()
        .filter_map(|p| p.get("name").and_then(|n| n.as_str()))
        .collect();
    let package = packages
        .iter()
        .find(|p| p.get("name").and_then(|n| n.as_str()) == Some(package_name))
        .ok_or_else(|| {
            format!(
                "В источнике не найден ожидаемый Cargo-пакет «{package_name}» (пакеты в metadata: {}). Сборка отменена, подмена пакета запрещена.",
                if names.is_empty() {
                    "нет".to_string()
                } else {
                    names.join(", ")
                }
            )
        })?;
    let bin_targets: Vec<&str> = package
        .get("targets")
        .and_then(|t| t.as_array())
        .into_iter()
        .flatten()
        .filter(|t| {
            t.get("kind")
                .and_then(|k| k.as_array())
                .is_some_and(|kinds| kinds.iter().any(|k| k.as_str() == Some("bin")))
        })
        .filter_map(|t| t.get("name").and_then(|n| n.as_str()))
        .collect();
    if bin_targets.iter().any(|name| *name == binary) {
        Ok(())
    } else {
        Err(format!(
            "У пакета «{package_name}» нет бинарной цели «{binary}» (бинарные цели пакета: {}). Сборка и установка отменены.",
            if bin_targets.is_empty() {
                "нет".to_string()
            } else {
                bin_targets.join(", ")
            }
        ))
    }
}

fn cargo_metadata_json(source_dir: &Path) -> Result<String, String> {
    run_capture(
        "cargo",
        &["metadata", "--no-deps", "--format-version", "1"],
        Some(source_dir),
    )
}

fn ensure_clean_tracked_files(source_dir: &Path) -> Result<(), String> {
    let dirty = run_capture(
        "git",
        &["status", "--porcelain", "--untracked-files=no"],
        Some(source_dir),
    )
    .map_err(|error| {
        format!(
            "Не удалось проверить состояние клона {}: {error}",
            source_dir.display()
        )
    })?;
    if !dirty.trim().is_empty() {
        let summary = dirty.lines().take(5).collect::<Vec<_>>().join(", ");
        return Err(format!(
            "В папке исходников {} есть локальные изменения отслеживаемых файлов ({summary}). Клон НЕ очищается и НЕ сбрасывается — операция остановлена.",
            source_dir.display()
        ));
    }
    Ok(())
}

fn ensure_expected_origin(source_dir: &Path, repo_url: &str) -> Result<(), String> {
    let origin = run_capture("git", &["remote", "get-url", "origin"], Some(source_dir)).map_err(
        |error| {
            format!(
                "Не удалось прочитать origin в {}: {error}",
                source_dir.display()
            )
        },
    )?;
    if !crate::same_source_repo(origin.trim(), repo_url) {
        return Err(format!(
            "origin клона {} («{}») не совпадает с выбранным URL источника («{repo_url}»). Подмена репозитория запрещена; существующий клон не изменялся.",
            source_dir.display(),
            origin.trim()
        ));
    }
    Ok(())
}

fn fetch_exact_branch(
    source_dir: &Path,
    branch: &str,
    cancel: &crate::CancelSignal<'_>,
) -> Result<(), String> {
    let refspec = format!("+refs/heads/{branch}:refs/remotes/origin/{branch}");
    crate::update_state::run_capture_cancellable(
        "git",
        &["fetch", "--no-tags", "--prune", "origin", refspec.as_str()],
        Some(source_dir),
        std::time::Duration::from_secs(180),
        Some(cancel),
    )
    .map_err(|error| {
        format!(
            "Ошибка сети/получения ветки «{branch}» из origin (или отмена/таймаут): {error}. Операция остановлена, переход на main или другой ref не выполнялся."
        )
    })?;
    Ok(())
}

/// Готовит ОТДЕЛЬНЫЙ клон `source_dir` точно на ветке `selection.branch` и точном SHA `expected_sha`.
/// Никогда не удаляет существующие клоны, не очищает грязные файлы и не делает fallback на main.
pub(crate) fn ensure_selected_checkout(
    selection: &GitSourceSelection,
    source_dir: &Path,
    expected_sha: &str,
    cancel: &crate::CancelSignal<'_>,
) -> Result<String, String> {
    validate_repo_and_branch(&selection.repo_url, &selection.branch)?;
    if !crate::is_valid_commit_sha(expected_sha) {
        return Err(format!(
            "Целевой SHA «{expected_sha}» не является корректным 40-значным hex SHA коммита"
        ));
    }
    if cancel.is_cancelled() {
        return Err(cancel.reason().into());
    }

    if source_dir.join(".git").exists() {
        let meta = fs::symlink_metadata(source_dir)
            .map_err(|error| format!("Не удалось проверить {}: {error}", source_dir.display()))?;
        if meta.file_type().is_symlink() {
            return Err(format!(
                "Папка исходников {} является символической ссылкой — автоматическая работа с ней запрещена",
                source_dir.display()
            ));
        }
        ensure_expected_origin(source_dir, &selection.repo_url)?;
        ensure_clean_tracked_files(source_dir)?;
        fetch_exact_branch(source_dir, &selection.branch, cancel)?;
    } else if source_dir.exists() {
        return Err(format!(
            "Папка {} существует, но не является Git-клоном; Hub не удаляет и не перезаписывает такую папку",
            source_dir.display()
        ));
    } else {
        let parent = source_dir.parent().ok_or_else(|| {
            format!(
                "У пути исходников {} нет родительской папки",
                source_dir.display()
            )
        })?;
        fs::create_dir_all(parent)
            .map_err(|error| format!("Не удалось создать {}: {error}", parent.display()))?;
        let key = format!(
            "{}\n{}\n{}",
            selection.repo_url, selection.branch, expected_sha
        );
        let staging = parent.join(format!(
            ".nx-clone-{:016x}-{}",
            fnv1a_64(key.as_bytes()),
            std::process::id()
        ));
        if staging.exists() {
            return Err(format!(
                "Временная папка клонирования {} уже существует; Hub не удаляет чужие папки — повторите позже",
                staging.display()
            ));
        }
        let staging_str = staging
            .to_str()
            .ok_or_else(|| "Путь временного клона не является UTF-8".to_string())?;
        let clone_result = crate::update_state::run_capture_cancellable(
            "git",
            &[
                "clone",
                "--branch",
                selection.branch.as_str(),
                "--single-branch",
                "--",
                selection.repo_url.as_str(),
                staging_str,
            ],
            Some(parent),
            std::time::Duration::from_secs(300),
            Some(cancel),
        );
        if let Err(error) = clone_result {
            // Удаляем только нашу собственную только что созданную неполную staging-папку.
            let _ = fs::remove_dir_all(&staging);
            return Err(format!(
                "Не удалось склонировать ветку «{}» из {}: {error}. Переход на main или другую ветку запрещён.",
                selection.branch, selection.repo_url
            ));
        }
        if let Err(error) = fs::rename(&staging, source_dir) {
            let _ = fs::remove_dir_all(&staging);
            return Err(format!(
                "Не удалось разместить клон в отдельной папке {}: {error}",
                source_dir.display()
            ));
        }
        fetch_exact_branch(source_dir, &selection.branch, cancel)?;
    }

    ensure_expected_origin(source_dir, &selection.repo_url)?;
    ensure_clean_tracked_files(source_dir)?;

    let remote_tracking_ref = format!("refs/remotes/origin/{}", selection.branch);
    let fetched_sha = run_capture(
        "git",
        &["rev-parse", remote_tracking_ref.as_str()],
        Some(source_dir),
    )
    .map_err(|error| {
        format!(
            "Не удалось прочитать {remote_tracking_ref} в {}: {error}",
            source_dir.display()
        )
    })?
    .trim()
    .to_ascii_lowercase();
    if fetched_sha != expected_sha.to_ascii_lowercase() {
        return Err(format!(
            "Полученный ref {remote_tracking_ref} указывает на {fetched_sha}, а целевой SHA — {expected_sha}. Несовпадение ref/SHA — сборка остановлена без переключения на main."
        ));
    }

    let current_branch = run_capture("git", &["branch", "--show-current"], Some(source_dir))
        .map_err(|error| format!("Не удалось определить текущую ветку: {error}"))?;
    if current_branch.trim() != selection.branch {
        ensure_clean_tracked_files(source_dir)?;
        let local_ref = format!("refs/heads/{}", selection.branch);
        let exists = Command::new("git")
            .args(["show-ref", "--verify", "--quiet", local_ref.as_str()])
            .current_dir(source_dir)
            .stdin(Stdio::null())
            .stdout(Stdio::null())
            .stderr(Stdio::null())
            .status()
            .map(|status| status.success())
            .unwrap_or(false);
        if exists {
            run_capture(
                "git",
                &["switch", selection.branch.as_str()],
                Some(source_dir),
            )
            .map_err(|error| {
                format!(
                    "Не удалось перейти на ветку «{}»: {error}",
                    selection.branch
                )
            })?;
        } else {
            run_capture(
                "git",
                &[
                    "switch",
                    "--create",
                    selection.branch.as_str(),
                    remote_tracking_ref.as_str(),
                ],
                Some(source_dir),
            )
            .map_err(|error| {
                format!(
                    "Не удалось создать локальную ветку «{}» от {remote_tracking_ref}: {error}",
                    selection.branch
                )
            })?;
        }
    }

    let upstream_arg = format!("origin/{}", selection.branch);
    run_capture(
        "git",
        &[
            "branch",
            "--set-upstream-to",
            upstream_arg.as_str(),
            selection.branch.as_str(),
        ],
        Some(source_dir),
    )
    .map_err(|error| {
        format!(
            "Не удалось привязать ветку к origin/{}: {error}",
            selection.branch
        )
    })?;

    // Только --ff-only (fast-forward): никаких жёстких сбросов и никакой очистки рабочих файлов.
    let origin_ref = format!("refs/remotes/origin/{}", selection.branch);
    run_capture("git", &["merge", "--ff-only", origin_ref.as_str()], Some(source_dir))
        .map_err(|error| {
            format!(
                "Ветка «{}» в локальном клоне {} расходится с {remote_tracking_ref} (невозможен fast-forward): {error}. Автоматический сброс и очистка запрещены — установленная версия не тронута.",
                selection.branch,
                source_dir.display()
            )
        })?;

    crate::verify_git_source_refs(source_dir, &selection.repo_url, &selection.branch)
        .map_err(|error| format!("Проверка Git-источника не пройдена: {error}"))?;
    ensure_clean_tracked_files(source_dir)?;

    let head = local_head_sha(source_dir).ok_or_else(|| {
        format!(
            "Не удалось прочитать HEAD в папке исходников {}",
            source_dir.display()
        )
    })?;
    if head != expected_sha.to_ascii_lowercase() {
        return Err(format!(
            "HEAD локального клона ({head}) не совпадает с целевым SHA ({expected_sha}); сборка не запускается."
        ));
    }
    Ok(head)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum SourceRunMode {
    Normal,
    CleanRebuild,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct SourceInstallConfirmation {
    pub app_name: String,
    pub repo_url: String,
    pub branch: String,
    pub resolved_sha: String,
    pub local_sha: Option<String>,
    pub installed_sha: Option<String>,
    pub channel_name: String,
    pub source_label: String,
    pub is_custom: bool,
    pub package_name: String,
    pub binary: String,
    pub target_bin: PathBuf,
    pub clean_rebuild: bool,
}

pub(crate) fn build_source_confirmation(
    app: &crate::AppEntry,
    selection: &GitSourceSelection,
    paths: &crate::AppPaths,
    resolved_sha: String,
) -> SourceInstallConfirmation {
    let prefs = AppSourcePreferences::load_for_paths(paths);
    let checkout = selection.checkout_dir(paths, app);
    let installed_sha = if crate::is_managed_hub_binary(app, paths) {
        prefs
            .installed
            .get(&app.name)
            .map(|rec| rec.commit_sha.clone())
            .filter(|sha| crate::is_valid_commit_sha(sha))
    } else {
        None
    };
    SourceInstallConfirmation {
        app_name: app.name.clone(),
        repo_url: selection.repo_url.clone(),
        branch: selection.branch.clone(),
        resolved_sha,
        local_sha: local_head_sha(&checkout),
        installed_sha,
        channel_name: selection.channel_name(),
        source_label: selection.source_label(),
        is_custom: selection.is_custom,
        package_name: crate::source_package_name(app).unwrap_or("").to_string(),
        binary: app.binary.clone(),
        target_bin: paths.binary(app),
        clean_rebuild: false,
    }
}

/// Воркер готовит данные для модального окна подтверждения: резолвит актуальный remote HEAD выбранного ref.
pub(crate) fn prepare_source_confirmation_for(
    app: &crate::AppEntry,
    paths: &crate::AppPaths,
) -> Result<SourceInstallConfirmation, String> {
    prepare_source_confirmation_for_inner(app, paths, None)
}

pub(crate) fn prepare_source_confirmation_for_with_cancel(
    app: &crate::AppEntry,
    paths: &crate::AppPaths,
    cancel: &crate::CancelSignal<'_>,
) -> Result<SourceInstallConfirmation, String> {
    prepare_source_confirmation_for_inner(app, paths, Some(cancel))
}

fn prepare_source_confirmation_for_inner(
    app: &crate::AppEntry,
    paths: &crate::AppPaths,
    cancel: Option<&crate::CancelSignal<'_>>,
) -> Result<SourceInstallConfirmation, String> {
    guard_selected_source_app(app)?;
    let prefs = AppSourcePreferences::load_for_paths(paths);
    let selection = prefs.selection_for(app);
    if selection.is_custom {
        if !supports_custom_git_source(app) {
            return Err(format!(
                "Пользовательский Git-источник недоступен для карточки «{}». {CUSTOM_SOURCE_LABEL} не применяется к Flatpak, релизным файлам SHA-256 и системным пакетам.",
                app.name
            ));
        }
        validate_repo_and_branch(&selection.repo_url, &selection.branch)?;
    }
    let resolved_sha = match cancel {
        Some(c) => remote_head_sha_cancellable(&selection.repo_url, &selection.branch, c)?,
        None => remote_head_sha(&selection.repo_url, &selection.branch)?,
    };
    Ok(build_source_confirmation(
        app,
        &selection,
        paths,
        resolved_sha,
    ))
}

/// Чистая сверка окна подтверждения с ТЕКУЩИМ сохранённым выбором карточки: URL, ветка/ref, метка источника,
/// бинарник, целевой путь и корректный SHA должны совпадать. Если пользователь сменил источник после
/// открытия окна — подтверждение считается устаревшим и отклоняется.
pub(crate) fn validate_source_confirmation(
    confirm: &SourceInstallConfirmation,
    app: &crate::AppEntry,
    selection: &GitSourceSelection,
    paths: &crate::AppPaths,
) -> Result<(), String> {
    if confirm.app_name != app.name {
        return Err("Подтверждение относится к другой программе; операция отменена".into());
    }
    if confirm.repo_url != selection.repo_url {
        return Err(format!(
            "URL источника в подтверждении («{}») не совпадает с текущим выбранным источником («{}»). Откройте подтверждение заново — установка отменена.",
            confirm.repo_url, selection.repo_url
        ));
    }
    if confirm.branch != selection.branch {
        return Err(format!(
            "Ветка/ref в подтверждении («{}») не совпадает с текущим выбором («{}»). Установка отменена без переключения на main.",
            confirm.branch, selection.branch
        ));
    }
    if confirm.channel_name != selection.channel_name()
        || confirm.source_label != selection.source_label()
        || confirm.is_custom != selection.is_custom
    {
        return Err(format!(
            "Метка источника в подтверждении не соответствует выбранному источнику (для пользовательского источника обязана быть метка «{CUSTOM_SOURCE_LABEL}»). Установка отменена."
        ));
    }
    if !crate::is_valid_commit_sha(&confirm.resolved_sha) {
        return Err(format!(
            "В подтверждении нет точного SHA коммита («{}»); установка по SHA обязательна",
            confirm.resolved_sha
        ));
    }
    let expected_package = crate::source_package_name(app).unwrap_or("");
    if confirm.binary != app.binary || confirm.package_name != expected_package {
        return Err(format!(
            "Ожидаемый бинарник ({}) или Cargo-пакет ({}) не совпадают с подтверждением; подмена цели сборки запрещена.",
            app.binary, expected_package
        ));
    }
    let expected_target = paths.binary(app);
    if confirm.target_bin != expected_target
        || confirm.target_bin.parent() != Some(paths.bin.as_path())
    {
        return Err(format!(
            "Целевой путь установки в подтверждении ({}) не является управляемым бинарником Hub в Bin/ ({}) — запись разрешена только в Bin/ Hub.",
            confirm.target_bin.display(),
            expected_target.display()
        ));
    }
    if selection.is_custom && !supports_custom_git_source(app) {
        return Err(
            "Пользовательский Git-источник запрещён для карточек Flatpak / SHA-256 релиза / системного пакета — обход их официальной проверки не выполняется.".into(),
        );
    }
    Ok(())
}

fn cargo_in_path() -> bool {
    std::env::var_os("PATH")
        .map(|value| {
            std::env::split_paths(&value)
                .map(|dir| dir.join("cargo"))
                .any(|path| path.is_file())
        })
        .unwrap_or(false)
}

/// Сборка в явно заданной папке `source_dir` ТОЛЬКО после сверки origin URL, точной ветки/ref, текущего
/// удалённого HEAD, Cargo-пакета и бинарной цели. Установка — атомарная с бэкапом и только в
/// `paths.binary(app)` (`Bin/` Hub). Внешние `~/.local/bin`, проекты, медиа и настройки не трогаются.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_selected_source_app(
    app: &crate::AppEntry,
    paths: &crate::AppPaths,
    source_dir: &Path,
    selection: &GitSourceSelection,
    expected_sha: &str,
    native: bool,
    create_menu_shortcut: bool,
    events: &Sender<crate::Event>,
    cancel: &crate::CancelSignal<'_>,
) -> bool {
    let fail = |message: String| {
        crate::send_log(events, paths, &app.name, message.clone());
        let _ = events.send(crate::Event::Finished(app.name.clone(), false, message));
    };
    if cancel.is_cancelled() {
        fail(cancel.reason().to_string());
        return false;
    }
    if let Err(reason) = guard_selected_source_app(app) {
        fail(format!(
            "Сборка остановлена до начала: {reason} Прежняя версия не изменялась."
        ));
        return false;
    }
    let package_name = match crate::source_package_name(app) {
        Some(name) if crate::is_safe_binary_name(&app.binary) => name,
        _ => {
            fail("Не определён проверенный Cargo-пакет или имя бинарника карточки".to_string());
            return false;
        }
    };
    if app.name == "NexoraStudio"
        && (package_name != "kadrix-studio" || app.binary != "kadrix-studio")
    {
        fail(format!(
            "Для Studio ожидаются пакет kadrix-studio и бинарник kadrix-studio, получено {package_name}/{} — сборка отменена.",
            app.binary
        ));
        return false;
    }

    if !cargo_in_path() {
        fail(format!(
            "Не найден cargo в PATH; исходники {} ({}, ветка {}) не собраны, установленный бинарник оставлен как был. Системные зависимости сборки: {}.",
            app.name, selection.repo_url, selection.branch, crate::source_build_requirements(app)
        ));
        return false;
    }

    let repo_for_check = selection.repo_url.as_str();
    if let Err(error) = crate::verify_git_source_refs(source_dir, repo_for_check, &selection.branch)
    {
        fail(format!(
            "Проверка источника не пройдена (URL/ветка/корневой Cargo.toml): {error}. Сборка отменена, прежний бинарник не тронут."
        ));
        return false;
    }
    match local_head_sha(source_dir) {
        Some(head) if head == expected_sha.to_ascii_lowercase() => {}
        other => {
            fail(format!(
                "Локальный HEAD ({}) не равен целевому SHA ({expected_sha}); сборка отменена.",
                other.unwrap_or_else(|| "неизвестен".into())
            ));
            return false;
        }
    }

    // Повторно сверяем актуальный remote HEAD выбранного ref перед самим cargo build.
    match remote_head_sha_cancellable(&selection.repo_url, &selection.branch, cancel) {
        Ok(remote_now) if remote_now == expected_sha.to_ascii_lowercase() => {}
        Ok(remote_now) => {
            fail(format!(
                "Удалённый HEAD ветки «{}» изменился во время подготовки (ожидался {expected_sha}, на сервере уже {remote_now}). Сборка остановлена — запустите установку/обновление заново для нового SHA.",
                selection.branch
            ));
            return false;
        }
        Err(error) => {
            fail(format!("Сборка остановлена перед запуском cargo: {error}"));
            return false;
        }
    }

    let metadata = match cargo_metadata_json(source_dir) {
        Ok(text) => text,
        Err(error) => {
            fail(format!(
                "cargo metadata в источнике ({}, ветка {}) не выполнен: {error}. {}",
                selection.repo_url,
                selection.branch,
                crate::source_build_requirements(app)
            ));
            return false;
        }
    };
    if let Err(error) = verify_cargo_package_and_binary(&metadata, package_name, &app.binary) {
        fail(format!(
            "Проверка Cargo-манифеста в ветке «{}» ({}) не пройдена: {error}",
            selection.branch, selection.repo_url
        ));
        return false;
    }

    crate::send_log(
        events,
        paths,
        &app.name,
        format!(
            "Проверки перед сборкой пройдены: источник (URL)={}, метка={}, канал={}, ветка/ref={}, локальный и удалённый HEAD SHA={}, пакет {package_name}, бинарник {}. Запуск: cargo build --release -p {package_name} --bin {}",
            selection.repo_url,
            selection.source_label(),
            selection.channel_name(),
            selection.branch,
            expected_sha,
            app.binary,
            app.binary
        ),
    );
    let _ = events.send(crate::Event::Progress(
        app.name.clone(),
        0.2,
        format!(
            "Сборка {} ({}, ветка {}, SHA {})…",
            app.name,
            selection.channel_name(),
            selection.branch,
            &expected_sha[..12.min(expected_sha.len())]
        ),
    ));
    let build_result = run_streaming_cargo_build(
        source_dir,
        package_name,
        &app.binary,
        native,
        app,
        paths,
        events,
        cancel,
    );
    if let Err(error) = build_result {
        fail(format!(
            "Сборка {} не выполнена (канал {}, ветка {}, источник {}): {error}. Установка НЕ выполнялась — прежняя версия остаётся в {} и запускаемой. Переход на main не выполнялся.",
            app.name,
            selection.channel_name(),
            selection.branch,
            selection.repo_url,
            paths.binary(app).display()
        ));
        return false;
    }

    let built = match crate::find_built_binary(app, source_dir) {
        Ok(path) => path,
        Err(error) => {
            fail(format!("{error}. Прежняя версия в Bin/ не изменялась."));
            return false;
        }
    };
    let dependencies = crate::inspect_binary_dependencies(&built);
    let missing: Vec<String> = dependencies
        .components
        .iter()
        .filter(|d| d.status == crate::DependencyStatus::Missing)
        .map(|d| d.library.clone())
        .collect();
    if !missing.is_empty() {
        fail(format!(
            "У сборки отсутствуют необходимые системные библиотеки ELF: {}. Бинарник не скопирован в Bin/, прежняя версия оставлена на месте.",
            missing.join(", ")
        ));
        return false;
    }
    if cancel.is_cancelled() {
        fail(cancel.reason().to_string());
        return false;
    }

    let target = paths.binary(app);
    let _ = events.send(crate::Event::Progress(
        app.name.clone(),
        0.88,
        "Атомарная установка собранного бинарника в Bin/ (с бэкапом прежнего файла)…".to_string(),
    ));
    let warnings = match crate::install_executables_atomically_with(
        &built,
        std::slice::from_ref(&target),
        |_, _| {
            if cancel.is_cancelled() {
                Err(cancel.reason().to_string())
            } else {
                Ok(())
            }
        },
    ) {
        Ok(warnings) => warnings,
        Err(error) => {
            fail(format!(
                "Атомарная замена бинарника завершилась ошибкой (прежняя версия сохранена через бэкап/откат): {error}"
            ));
            return false;
        }
    };

    let record_error = AppSourcePreferences::record_installed_for_app(
        &preferences_file(&paths.config),
        &app.name,
        InstalledSourceRecord {
            repo_url: selection.repo_url.clone(),
            branch: selection.branch.clone(),
            commit_sha: expected_sha.to_ascii_lowercase(),
        },
    )
    .err();
    if let Some(error) = &record_error {
        crate::send_log(
            events,
            paths,
            &app.name,
            format!("Предупреждение: бинарник установлен в Bin/, но не удалось сохранить запись установленного SHA в app-sources.json: {error}. Hub будет считать установленный SHA неизвестным, а не выдумывать его."),
        );
    }

    crate::send_log(
        events,
        paths,
        &app.name,
        format!(
            "Установлен бинарник {} → {} | источник={} | метка={} | канал={} | ветка/ref={} | установленный SHA={}",
            app.binary,
            target.display(),
            selection.repo_url,
            selection.source_label(),
            selection.channel_name(),
            selection.branch,
            expected_sha
        ),
    );

    let shortcut_warning = if create_menu_shortcut {
        crate::create_shortcut(app, paths).err()
    } else {
        None
    };
    let mut status = format!(
        "Готово: {} собран из источника {} (метка: {}, канал: {}, ветка/ref: {}) и атомарно установлен в {} с бэкапом прежнего файла. Установленный SHA: {}. Внешние копии (~/.local/bin), проекты и данные пользователя не менялись, работающие экземпляры не закрывались (новая версия откроется при следующем запуске).",
        app.name,
        selection.repo_url,
        selection.source_label(),
        selection.channel_name(),
        selection.branch,
        target.display(),
        expected_sha
    );
    if selection.is_preview_channel() || selection.branch == STUDIO_PREVIEW_BRANCH {
        if !status.contains("Preview") {
            status.push_str(" Канал/ветка помечена как Preview (не стабильный релиз).");
        }
        status.push_str("\n");
        status.push_str(STUDIO_PREVIEW_WARNING);
    }
    if app.name == "NexoraStudio" {
        let ffmpeg_dir = std::env::var_os("PATH")
            .map(|p| std::env::split_paths(&p).any(|d| d.join("ffmpeg").is_file()));
        if !ffmpeg_dir.unwrap_or(false) {
            status.push_str(" Для монтажа, превью и экспорта NexoraStudio нужен системный ffmpeg (пакет ffmpeg дистрибутива CachyOS).");
        }
    }
    if let Some(warning) = &shortcut_warning {
        status.push_str(&format!(
            " Предупреждение ярлыка меню (сам бинарник в Bin/ установлен и запускается): {warning}"
        ));
    }
    if let Some(error) = &record_error {
        status.push_str(&format!(
            " Внимание: бинарник в Bin/ новый, но SHA установленной версии НЕ записан из-за ошибки диска/конфига ({error}) — проверка обновлений не будет считать SHA известным."
        ));
    }
    if !warnings.is_empty() {
        status.push_str(&format!(
            " Предупреждения очистки старых бэкапов: {}",
            warnings.join("; ")
        ));
    }
    // Бинарник уже атомарно установлен в Bin/ (либо ошибка записи ярлыка/SHA вынесена в явное предупреждение
    // в тексте статуса); проверка известного SHA при записи успешна — state.update сбрасывается по факту записи.
    let ok = true;
    let _ = events.send(crate::Event::Finished(app.name.clone(), ok, status));
    true
}

/// Запуск `cargo build --release -p … --bin …` с потоковой передачей stdout/stderr в журнал Hub
/// и поддержкой отмены. Никакого shell — только `std::process::Command` с явными аргументами.
fn run_streaming_cargo_build(
    source_dir: &Path,
    package_name: &str,
    binary: &str,
    native: bool,
    app: &crate::AppEntry,
    paths: &crate::AppPaths,
    events: &Sender<crate::Event>,
    cancel: &crate::CancelSignal<'_>,
) -> Result<(), String> {
    use std::collections::VecDeque;
    use std::io::{BufRead, BufReader};

    let mut command = Command::new("cargo");
    command
        .args(["build", "--release", "-p", package_name, "--bin", binary])
        .current_dir(source_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    if native {
        command.env("RUSTFLAGS", "-C target-cpu=native");
    }
    #[cfg(unix)]
    {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command
        .spawn()
        .map_err(|error| format!("Не удалось запустить cargo build: {error}"))?;

    let (line_tx, line_rx) = std::sync::mpsc::channel::<String>();
    let spawn_reader = |pipe: Box<dyn std::io::Read + Send>,
                        tx: std::sync::mpsc::Sender<String>| {
        std::thread::spawn(move || {
            for line in BufReader::new(pipe).lines() {
                match line {
                    Ok(text) => {
                        if tx.send(text).is_err() {
                            break;
                        }
                    }
                    Err(_) => break,
                }
            }
        })
    };
    let stdout_pipe = child
        .stdout
        .take()
        .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>);
    let stderr_pipe = child
        .stderr
        .take()
        .map(|s| Box::new(s) as Box<dyn std::io::Read + Send>);
    let mut readers = Vec::new();
    if let Some(pipe) = stdout_pipe {
        readers.push(spawn_reader(pipe, line_tx.clone()));
    }
    if let Some(pipe) = stderr_pipe {
        readers.push(spawn_reader(pipe, line_tx.clone()));
    }
    drop(line_tx);

    let mut tail = VecDeque::new();
    let push_line = |line: String, tail: &mut VecDeque<String>| {
        let compact: String = line.chars().take(1200).collect();
        crate::send_log(events, paths, &app.name, format!("[cargo] {compact}"));
        if tail.len() >= 30 {
            tail.pop_front();
        }
        tail.push_back(compact);
    };

    let mut exit_status: Option<std::process::ExitStatus> = None;
    loop {
        let mut disconnected = false;
        loop {
            match line_rx.try_recv() {
                Ok(line) => push_line(line, &mut tail),
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    disconnected = true;
                    break;
                }
            }
        }
        if exit_status.is_none() {
            match child.try_wait() {
                Ok(Some(status)) => exit_status = Some(status),
                Ok(None) => {
                    if cancel.is_cancelled() {
                        crate::terminate_child_tree(&mut child);
                        let _ = child.wait();
                        for reader in readers {
                            let _ = reader.join();
                        }
                        return Err(cancel.reason().to_string());
                    }
                }
                Err(error) => return Err(format!("Ошибка ожидания процесса cargo build: {error}")),
            }
        }
        if exit_status.is_some() && disconnected {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(60));
    }

    for reader in readers {
        let _ = reader.join();
    }

    match exit_status {
        Some(status) if status.success() => Ok(()),
        other => {
            let code = other
                .map(|s| s.code().unwrap_or(-1).to_string())
                .unwrap_or_else(|| "неизвестен".into());
            let tail_text = tail.into_iter().collect::<Vec<_>>().join(" | ");
            Err(format!(
                "cargo build --release завершился с кодом {code}: {}",
                if tail_text.is_empty() {
                    "rustc не вывел диагностику".to_string()
                } else {
                    tail_text
                }
            ))
        }
    }
}

fn emit_flow_error(
    app: &crate::AppEntry,
    paths: &crate::AppPaths,
    events: &Sender<crate::Event>,
    reason: &str,
) {
    crate::send_log(events, paths, &app.name, reason.to_string());
    let _ = events.send(crate::Event::Finished(
        app.name.clone(),
        false,
        reason.to_string(),
    ));
}

/// Общий путь установки/обновления/сборки для карточек с поддержкой выбора источника (`supports_source_choice`).
/// Для пользовательского источника (`selection.is_custom`) без валидного окна подтверждения (URL, ветка/ref, SHA)
/// операция отклоняется. Перед работой всегда читается текущий remote HEAD выбранного ref.
#[allow(clippy::too_many_arguments)]
pub(crate) fn run_selected_source_flow(
    app: &crate::AppEntry,
    confirmed: Option<&SourceInstallConfirmation>,
    mode: SourceRunMode,
    native_cpu: bool,
    create_menu_shortcut: bool,
    paths: &crate::AppPaths,
    events: &Sender<crate::Event>,
    cancel: &crate::CancelSignal<'_>,
) -> bool {
    if let Err(reason) = guard_selected_source_app(app) {
        emit_flow_error(app, paths, events, &reason);
        return false;
    }
    let prefs = AppSourcePreferences::load_for_paths(paths);
    let selection = prefs.selection_for(app);
    if selection.is_custom {
        if !supports_custom_git_source(app) {
            emit_flow_error(
                app,
                paths,
                events,
                "Пользовательский Git-источник запрещён для карточки Flatpak / релизного файла SHA-256 / системного пакета.",
            );
            return false;
        }
        if let Err(reason) = validate_repo_and_branch(&selection.repo_url, &selection.branch) {
            emit_flow_error(
                app,
                paths,
                events,
                &format!("Некорректные параметры пользовательского источника: {reason}"),
            );
            return false;
        }
        let Some(confirm) = confirmed else {
            emit_flow_error(
                app,
                paths,
                events,
                &format!(
                    "Источник «{CUSTOM_SOURCE_LABEL}» ({}, ветка {}) требует явного подтверждения с URL, веткой/ref и точным SHA перед установкой. Нажмите кнопку установки/обновления на карточке или странице программы и подтвердите окно с этими данными. Установка не запускалась.",
                    selection.repo_url, selection.branch
                ),
            );
            return false;
        };
        if let Err(reason) = validate_source_confirmation(confirm, app, &selection, paths) {
            emit_flow_error(app, paths, events, &reason);
            return false;
        }
    }

    // Сначала получаем текущий remote HEAD выбранного ref — старый локальный клон не используется как источник истины.
    let target_sha = match remote_head_sha_cancellable(
        &selection.repo_url,
        &selection.branch,
        cancel,
    ) {
        Ok(sha) => sha,
        Err(error) => {
            emit_flow_error(
                app,
                paths,
                events,
                &format!(
                    "Не выполнено для выбранного источника (метка: {}): {error} Прежняя версия в {} не изменялась, переход на main запрещён.",
                    selection.channel_name(),
                    paths.binary(app).display()
                ),
            );
            return false;
        }
    };
    if let Some(confirm) = confirmed {
        if !confirm.resolved_sha.eq_ignore_ascii_case(&target_sha) {
            emit_flow_error(
                app,
                paths,
                events,
                &format!(
                    "Удалённый HEAD ветки «{}» изменился после подтверждения: подтверждали {}, сейчас на сервере {}. Подтвердите новый SHA в открытом заново окне — установка не запускалась, прежняя версия не тронута.",
                    selection.branch, confirm.resolved_sha, target_sha
                ),
            );
            return false;
        }
    }

    let source_dir = selection.checkout_dir(paths, app);
    let local_before = local_head_sha(&source_dir).unwrap_or_else(|| {
        "клон этой ветки ещё не создан (прежний клон другой ветки сохраняется нетронутым)".into()
    });
    let installed_before = prefs
        .installed
        .get(&app.name)
        .map(|r| r.commit_sha.as_str())
        .filter(|s| !s.trim().is_empty())
        .unwrap_or("не записан");
    crate::send_log(
        events,
        paths,
        &app.name,
        format!(
            "ПЛАН перед установкой/обновлением: источник (URL)={} | метка={} | канал={} | ветка/ref={} | локальный SHA клона={} | установленный SHA={} | целевой SHA (HEAD ветки на сервере)={} | папка сборки={} | бинарник назначения={} (только Bin/ Hub; внешние ~/.local/bin не трогаются)",
            selection.repo_url,
            selection.source_label(),
            selection.channel_name(),
            selection.branch,
            local_before,
            installed_before,
            target_sha,
            source_dir.display(),
            paths.binary(app).display()
        ),
    );
    if selection.is_preview_channel() {
        crate::send_log(events, paths, &app.name, STUDIO_PREVIEW_WARNING.to_string());
    }
    let _ = events.send(crate::Event::Progress(
        app.name.clone(),
        0.06,
        format!(
            "Получение выбранной ветки {} (канал: {}) из {}…",
            selection.branch,
            selection.channel_name(),
            selection.repo_url
        ),
    ));

    if let Err(error) = ensure_selected_checkout(&selection, &source_dir, &target_sha, cancel) {
        emit_flow_error(
            app,
            paths,
            events,
            &format!(
                "Синхронизация выбранного источника остановлена (URL {}, канал {}, ветка/ref {}, целевой SHA {}): {error}. Сборка не запускалась, переход на main и удаление старого клона не выполнялись, прежний бинарник в {} остаётся на месте.",
                selection.repo_url,
                selection.channel_name(),
                selection.branch,
                target_sha,
                paths.binary(app).display()
            ),
        );
        return false;
    }

    if mode == SourceRunMode::CleanRebuild {
        let _ = events.send(crate::Event::Progress(
            app.name.clone(),
            0.14,
            "Очистка артефактов сборки cargo clean только в выбранной папке исходников…".into(),
        ));
        if let Err(error) = run_capture("cargo", &["clean"], Some(&source_dir)) {
            emit_flow_error(
                app,
                paths,
                events,
                &format!(
                    "cargo clean в выбранной папке {} не выполнен: {error}. Исходники и прежний бинарник в Bin/ не тронуты.",
                    source_dir.display()
                ),
            );
            return false;
        }
    }

    build_selected_source_app(
        app,
        paths,
        &source_dir,
        &selection,
        &target_sha,
        native_cpu,
        create_menu_shortcut,
        events,
        cancel,
    )
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) struct BatchUpdatePlanRow {
    pub app_name: String,
    pub channel_name: String,
    pub source_label: String,
    pub repo_url: String,
    pub branch: String,
    pub is_custom: bool,
    pub target_bin: PathBuf,
    pub installed_sha: Option<String>,
    pub installed_branch: String,
    pub local_sha: Option<String>,
    pub remote_sha: Option<String>,
    pub confirm: Option<SourceInstallConfirmation>,
    pub will_update: bool,
    pub plan_text: String,
    pub block_reason: Option<String>,
}

/// Чистый расчёт одной строки плана «Обновить всё» (без сети, клонов и изменений на диске).
/// `will_update == true` ТОЛЬКО когда:
/// • карточка поддерживает выбранный Git-источник (`supports_source_choice`: Studio / Voice);
/// • её управляемый бинарник реально стоит в `Bin/` Hub (`is_hub_managed`); внешние копии не считаются;
/// • известен записанный SHA установленного бинарника;
/// • сервер выбранного репозитория ответил на `ls-remote` в выбранной ветке и этот SHA отличается от установленного.
#[allow(clippy::too_many_arguments)]
pub(crate) fn build_batch_plan_row(
    app: &crate::AppEntry,
    paths: &crate::AppPaths,
    selection: &GitSourceSelection,
    is_hub_managed: bool,
    installed: Option<&InstalledSourceRecord>,
    local_sha: Option<String>,
    remote: Option<Result<String, String>>,
) -> BatchUpdatePlanRow {
    let installed_sha = installed
        .map(|rec| rec.commit_sha.trim().to_ascii_lowercase())
        .filter(|sha| crate::is_valid_commit_sha(sha));
    let installed_branch = installed.map(|r| r.branch.clone()).unwrap_or_default();
    let valid_installed = installed.filter(|rec| crate::is_valid_commit_sha(&rec.commit_sha));
    let target_bin = paths.binary(app);

    let make_base = |will_update: bool,
                     confirm: Option<SourceInstallConfirmation>,
                     plan_text: String,
                     block_reason: Option<String>,
                     remote_sha: Option<String>|
     -> BatchUpdatePlanRow {
        BatchUpdatePlanRow {
            app_name: app.name.clone(),
            channel_name: selection.channel_name(),
            source_label: selection.source_label(),
            repo_url: selection.repo_url.clone(),
            branch: selection.branch.clone(),
            is_custom: selection.is_custom,
            target_bin: target_bin.clone(),
            installed_sha: installed_sha.clone(),
            installed_branch: installed_branch.clone(),
            local_sha: local_sha.clone(),
            remote_sha,
            confirm,
            will_update,
            plan_text,
            block_reason,
        }
    };

    if !supports_source_choice(app) {
        let reason = crate::update_state::unsupported_source_reason(app).unwrap_or_else(|| {
            "Источник карточки не поддерживается для обновления через Git в Bin/".to_string()
        });
        return make_base(
            false,
            None,
            format!("Пропустить «{}»: {reason}", app.name),
            Some(reason),
            None,
        );
    }
    if !is_hub_managed {
        let reason = format!(
            "Управляемая версия Hub для «{}» не установлена в Bin/ ({}). «Обновить всё» не выполняет первую установку и не трогает внешние копии ~/.local/bin.",
            app.name,
            target_bin.display()
        );
        return make_base(false, None, reason.clone(), Some(reason), None);
    }
    let Some(inst) = valid_installed else {
        let reason = format!(
            "SHA установленной версии «{}» неизвестен (нет записи в app-sources.json для текущего бинарника в Bin/). Обновление пропускается — Hub не сравнивает с HEAD локального клона и не угадывает SHA.",
            app.name
        );
        return make_base(false, None, reason.clone(), Some(reason), None);
    };
    let Some(remote_res) = remote else {
        let reason = format!(
            "Для «{}» запрос целевого SHA не выполнялся (отмена до проверки) — программа пропускается.",
            app.name
        );
        return make_base(false, None, reason.clone(), Some(reason), None);
    };
    let remote_sha = match remote_res {
        Ok(sha) if crate::is_valid_commit_sha(&sha) => sha.trim().to_ascii_lowercase(),
        Ok(sha) => {
            let reason = format!(
                "Сервер вернул некорректный SHA «{sha}» для ветки «{}» — «{}» пропускается, ничего не меняется.",
                selection.branch, app.name
            );
            return make_base(false, None, reason.clone(), Some(reason), None);
        }
        Err(err) => {
            let reason = format!(
                "Не удалось получить актуальный HEAD ветки «{}» из источника {}: {err}. «{}» пропускается с этой точной причиной, остальные строки плана продолжают работать; переход на main запрещён.",
                selection.branch, selection.repo_url, app.name
            );
            return make_base(false, None, reason.clone(), Some(reason), None);
        }
    };

    if remote_sha.eq_ignore_ascii_case(&inst.commit_sha) {
        let plan_text = format!(
            "Версия актуальна — пропустить: установленный SHA {} совпадает с текущим HEAD выбранной ветки «{}» (канал «{}», источник {}).",
            inst.commit_sha, selection.branch, selection.channel_name(), selection.repo_url
        );
        return make_base(false, None, plan_text, None, Some(remote_sha));
    }

    let confirm = SourceInstallConfirmation {
        app_name: app.name.clone(),
        repo_url: selection.repo_url.clone(),
        branch: selection.branch.clone(),
        resolved_sha: remote_sha.clone(),
        local_sha: local_sha.clone(),
        installed_sha: Some(inst.commit_sha.clone()),
        channel_name: selection.channel_name(),
        source_label: selection.source_label(),
        is_custom: selection.is_custom,
        package_name: crate::source_package_name(app).unwrap_or("").to_string(),
        binary: app.binary.clone(),
        target_bin: target_bin.clone(),
        clean_rebuild: false,
    };
    let switch_note = if inst.branch != selection.branch
        || !crate::same_source_repo(&inst.repo_url, &selection.repo_url)
    {
        format!(
            " Переводит копию Hub с источника установки (ветка «{}», URL {}) на явно выбранный вами канал «{}» (ветка «{}»).",
            inst.branch, inst.repo_url, selection.channel_name(), selection.branch
        )
    } else {
        String::new()
    };
    let custom_note = if selection.is_custom {
        format!(" Метка источника: {CUSTOM_SOURCE_LABEL} — источник пользователя, не проверен Hub.")
    } else {
        String::new()
    };
    let plan_text = format!(
        "Обновить {} в {}: установленный SHA {} → целевой SHA {} (канал «{}», ветка/ref {}, источник {}). Перед сборкой проверяются origin URL, ветка, SHA, Cargo-пакет «{}» и бинарник «{}»; установка атомарная с бэкапом и откатом при ошибке только в {}. Грязный клон не сбрасывается, старый клон другого источника не удаляется.{}{}",
        app.name,
        target_bin.display(),
        inst.commit_sha,
        remote_sha,
        selection.channel_name(),
        selection.branch,
        selection.repo_url,
        confirm.package_name,
        app.binary,
        target_bin.display(),
        switch_note,
        custom_note
    );
    make_base(true, Some(confirm), plan_text, None, Some(remote_sha))
}

/// Готовит построчный план «Обновить всё» с реальными целевыми SHA выбранных веток (с отменой и таймаутом
/// `git ls-remote`). Не меняет выбранные каналы и не запускает ни сборки, ни установки.
pub(crate) fn prepare_batch_update_plan(
    apps: &[crate::AppEntry],
    paths: &crate::AppPaths,
    cancel: &crate::CancelSignal<'_>,
) -> Vec<BatchUpdatePlanRow> {
    let prefs = AppSourcePreferences::load_for_paths(paths);
    let mut seen = std::collections::HashSet::new();
    let mut rows = Vec::new();
    for app in apps {
        if !seen.insert(app.name.clone()) {
            continue;
        }
        let selection = prefs.selection_for(app);
        let is_hub = crate::is_managed_hub_binary(app, paths);
        let local_sha = if supports_source_choice(app) && is_hub {
            local_head_sha(&selection.checkout_dir(paths, app))
        } else {
            None
        };
        let can_query = supports_source_choice(app)
            && is_hub
            && !is_archived_for_row(app)
            && prefs
                .installed
                .get(&app.name)
                .is_some_and(|rec| crate::is_valid_commit_sha(&rec.commit_sha))
            && !cancel.is_cancelled();
        let remote = if can_query {
            Some(remote_head_sha_cancellable(
                &selection.repo_url,
                &selection.branch,
                cancel,
            ))
        } else {
            None
        };
        rows.push(build_batch_plan_row(
            app,
            paths,
            &selection,
            is_hub,
            prefs.installed.get(&app.name),
            local_sha,
            remote,
        ));
    }
    rows
}

fn is_archived_for_row(app: &crate::AppEntry) -> bool {
    crate::is_archived_catalog_app(app)
}

/// Чистый текст «План источника и канала» на странице программы (без сети и процессов в кадре UI).
/// SHA локального клона передаётся из `AppState` (прочитан воркером при сканировании).
pub(crate) fn selected_channel_plan_text(
    app: &crate::AppEntry,
    paths: &crate::AppPaths,
    prefs: &AppSourcePreferences,
    local_checkout_sha: &str,
    is_hub_managed: bool,
) -> String {
    let selection = prefs.selection_for(app);
    let source_dir = selection.checkout_dir(paths, app);
    let target_word = if is_hub_managed {
        "Обновление управляемой версии Hub в Bin/ (после вашего нажатия и подтверждения плана)"
    } else {
        "Установка управляемой версии Hub в Bin/ (после вашего нажатия и подтверждения плана)"
    };
    let pkg = crate::source_package_name(app).unwrap_or(app.binary.as_str());
    let installed_line = prefs
        .installed
        .get(&app.name)
        .filter(|rec| crate::is_valid_commit_sha(&rec.commit_sha))
        .map(|rec| format!("Установленный SHA: {} (ветка/ref {}, источник {})", rec.commit_sha, rec.branch, rec.repo_url))
        .unwrap_or_else(|| "Установленный SHA: точная запись для текущего бинарника ещё не сохранена (появится после установки из выбранного источника)".to_string());
    let local_line = if local_checkout_sha.trim().is_empty() {
        "Локальный SHA клона выбранного источника: клон этой ветки ещё не создан (будет скачан отдельно)".to_string()
    } else {
        format!(
            "Локальный SHA клона выбранного источника: {}",
            local_checkout_sha.trim()
        )
    };
    let confirm_rule = if selection.is_custom {
        format!("Перед установкой ОБЯЗАТЕЛЬНО открывается окно явного подтверждения с меткой «{CUSTOM_SOURCE_LABEL}», URL, веткой/ref и точным SHA коммита — пользовательский источник никогда не подменяется main.")
    } else {
        "Перед установкой/обновлением открывается окно плана с URL, каналом, веткой, локальным SHA клона и целевым remote HEAD SHA; установка идёт только в выбранный ref.".to_string()
    };
    let mut text = format!(
        "План источника и канала ({target_word}):\n\
         • Метка источника: {}\n\
         • Канал: {}\n\
         • Источник (URL): {}\n\
         • Ветка / ref: {} (только выбранная ветка; «самая новая» ветка не выбирается, fallback на main запрещён)\n\
         • Cargo-пакет и бинарник: {pkg} / {} (оба проверяются через cargo metadata до сборки)\n\
         • {} — папка клона {}; старый клон при смене источника не удаляется\n\
         • {}\n\
         • Целевой путь бинарника (только Bin/ Hub, только атомарная установка с бэкапом ПОСЛЕ успешной сборки): {}\n\
         • Целевой SHA: текущий HEAD ветки {} получается командой git ls-remote по серверу в момент проверки/подтверждения (не из устаревшего локального клона)\n\
         • Правило окна подтверждения: {confirm_rule}\n\
         • Не трогаем: внешние копии (~/.local/bin и др.), папки проектов (legacy и Hub), пользовательские проекты, медиа и настройки (~/.config).",
        selection.source_label(),
        selection.channel_name(),
        selection.repo_url,
        selection.branch,
        app.binary,
        local_line,
        source_dir.display(),
        installed_line,
        paths.binary(app).display(),
        selection.branch,
    );
    if selection.is_preview_channel() {
        text.push_str(&format!(
            "\n• Предупреждение Preview: {STUDIO_PREVIEW_WARNING}"
        ));
    }
    text
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(tag: &str) -> PathBuf {
        let n = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("nx-app-src-{tag}-{}-{n}", std::process::id()));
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
        for dir in [
            &paths.apps,
            &paths.bin,
            &paths.projects,
            &paths.media,
            &paths.config,
            &paths.logs,
        ] {
            fs::create_dir_all(dir).unwrap();
        }
        paths
    }

    fn git(dir: &Path, args: &[&str]) -> String {
        let mut cmd = Command::new("git");
        cmd.current_dir(dir)
            .args([
                "-c",
                "user.name=Nexora Test",
                "-c",
                "user.email=nexora-test@example.invalid",
                "-c",
                "commit.gpgsign=false",
                "-c",
                "init.defaultBranch=main",
            ])
            .args(args)
            .env("GIT_TERMINAL_PROMPT", "0");
        let out = cmd.output().expect("запуск локального git");
        assert!(
            out.status.success(),
            "git {:?} failed: {}",
            args,
            String::from_utf8_lossy(&out.stderr)
        );
        String::from_utf8_lossy(&out.stdout).trim().to_string()
    }

    fn studio_entry() -> crate::AppEntry {
        crate::Settings::default()
            .apps
            .into_iter()
            .find(|a| a.name == "NexoraStudio")
            .expect("каталог содержит NexoraStudio")
    }

    fn catalog_entry(name: &str) -> crate::AppEntry {
        crate::Settings::default()
            .apps
            .into_iter()
            .find(|a| a.name == name)
            .unwrap_or_else(|| panic!("каталог содержит {name}"))
    }

    fn write_cargo_repo(dir: &Path, package: &str, binary: &str, main_body: &str) {
        fs::create_dir_all(dir.join("src")).unwrap();
        fs::write(
            dir.join("Cargo.toml"),
            format!(
                "[package]\nname = \"{package}\"\nversion = \"0.1.0\"\nedition = \"2021\"\n\n[[bin]]\nname = \"{binary}\"\npath = \"src/main.rs\"\n\n[dependencies]\n"
            ),
        )
        .unwrap();
        fs::write(
            dir.join("src/main.rs"),
            format!("fn main() {{ {main_body} }}\n"),
        )
        .unwrap();
    }

    struct LocalRemoteFixture {
        root: PathBuf,
        work: PathBuf,
        bare: PathBuf,
        url: String,
    }

    fn local_remote_fixture(
        tag: &str,
        preview_branch: &str,
        main_body: &str,
    ) -> LocalRemoteFixture {
        let root = temp_root(tag);
        let bare = root.join("studio-remote.git");
        let work = root.join("work");
        git(&root, &["init", "--bare", bare.to_str().unwrap()]);
        fs::create_dir_all(&work).unwrap();
        git(&work, &["init", "-b", "main"]);
        write_cargo_repo(
            &work,
            "kadrix-studio",
            "kadrix-studio",
            "println!(\"stable-main\");",
        );
        git(&work, &["add", "Cargo.toml", "src/main.rs"]);
        git(&work, &["commit", "-m", "stable main commit"]);
        git(&work, &["branch", preview_branch]);
        git(&work, &["switch", preview_branch]);
        write_cargo_repo(&work, "kadrix-studio", "kadrix-studio", main_body);
        git(&work, &["add", "src/main.rs"]);
        git(&work, &["commit", "-m", "preview branch commit"]);
        git(&work, &["remote", "add", "origin", bare.to_str().unwrap()]);
        git(&work, &["push", "origin", "main"]);
        git(&work, &["push", "origin", preview_branch]);
        let url = bare.to_str().unwrap().to_string();
        LocalRemoteFixture {
            root,
            work,
            bare,
            url,
        }
    }

    fn commit_and_push_branch(fixture: &LocalRemoteFixture, branch: &str, body: &str) -> String {
        git(&fixture.work, &["switch", branch]);
        write_cargo_repo(&fixture.work, "kadrix-studio", "kadrix-studio", body);
        git(&fixture.work, &["add", "src/main.rs", "Cargo.toml"]);
        git(&fixture.work, &["commit", "-m", "update branch"]);
        git(&fixture.work, &["push", "origin", branch]);
        git(
            &fixture.bare,
            &["rev-parse", &format!("refs/heads/{branch}")],
        )
    }

    #[test]
    fn a_studio_presets_select_exact_main_vs_preview_ref_not_newest_branch() {
        let root = temp_root("presets");
        let paths = make_paths(&root);
        let studio = studio_entry();
        let prefs = AppSourcePreferences::default();

        // По умолчанию Studio на Stable main и в канонической папке клона.
        let default_sel = prefs.selection_for(&studio);
        assert_eq!(default_sel.repo_url, crate::STUDIO_REPO);
        assert_eq!(default_sel.branch, "main");
        assert_eq!(default_sel.channel_name(), "Stable");
        assert!(!default_sel.is_preview_channel() && !default_sel.is_custom);
        assert_eq!(
            default_sel.checkout_dir(&paths, &studio),
            paths.app(&studio)
        );

        // Явный Stable совпадает с дефолтом.
        let mut stable_prefs = prefs.clone();
        stable_prefs
            .entries
            .insert("NexoraStudio".into(), AppSourceChoice::Stable);
        assert_eq!(stable_prefs.selection_for(&studio), default_sel);

        // Явный Preview выбирает точный Preview ref и отдельную папку клона (не трогая клон main).
        let mut preview_prefs = prefs.clone();
        preview_prefs
            .entries
            .insert("NexoraStudio".into(), AppSourceChoice::Preview);
        let preview_sel = preview_prefs.selection_for(&studio);
        assert_eq!(preview_sel.repo_url, crate::STUDIO_REPO);
        assert_eq!(preview_sel.branch, STUDIO_PREVIEW_BRANCH);
        assert_eq!(preview_sel.channel_name(), "Preview");
        assert!(preview_sel.is_preview_channel() && !preview_sel.is_custom);
        assert_ne!(
            preview_sel.checkout_dir(&paths, &studio),
            default_sel.checkout_dir(&paths, &studio)
        );

        let voice = catalog_entry("NexoraVoice");
        let studio_preview_in_voice_slot = AppSourcePreferences {
            entries: BTreeMap::from([
                ("NexoraStudio".into(), AppSourceChoice::Preview),
                ("NexoraVoice".into(), AppSourceChoice::Preview),
            ]),
            ..Default::default()
        };
        let voice_sel = studio_preview_in_voice_slot.selection_for(&voice);
        assert_eq!(voice_sel.repo_url, crate::VOICE_REPO);
        assert_eq!(voice_sel.branch, crate::VOICE_BRANCH);
        assert_ne!(voice_sel.branch, STUDIO_PREVIEW_BRANCH);

        // Реальный локальный remote: есть main, выбранная ветка Preview и более свежая по дате другая ветка.
        let branch_name = "arena/e94b1e65-nexorastudio";
        let fixture =
            local_remote_fixture("exact-refs", branch_name, "println!(\"preview-branch\");");
        git(&fixture.work, &["switch", "-c", "zzz-newest-other", "main"]);
        std::thread::sleep(std::time::Duration::from_millis(50));
        fs::write(fixture.work.join("README.marker"), "newest other branch").unwrap();
        git(&fixture.work, &["add", "README.marker"]);
        git(&fixture.work, &["commit", "-m", "other newest branch"]);
        git(&fixture.work, &["push", "origin", "zzz-newest-other"]);

        let stable_head = remote_head_sha(&fixture.url, "main").unwrap();
        let preview_head = remote_head_sha(&fixture.url, branch_name).unwrap();
        let other_head = remote_head_sha(&fixture.url, "zzz-newest-other").unwrap();
        assert_ne!(stable_head, preview_head);
        assert_ne!(
            preview_head, other_head,
            "выбирается точный ref, а не «самая новая» ветка"
        );
        assert_eq!(
            preview_head,
            git(
                &fixture.bare,
                &["rev-parse", &format!("refs/heads/{branch_name}")]
            )
        );

        let _ = fs::remove_dir_all(&root);
        let _ = fs::remove_dir_all(&fixture.root);
    }

    #[test]
    fn b_detects_new_remote_head_with_outdated_local_clone_and_updates() {
        let branch = STUDIO_PREVIEW_BRANCH;
        let fixture = local_remote_fixture("detect-new", branch, "println!(\"preview-v1\");");
        let paths = make_paths(&fixture.root.join("hub"));
        let studio = studio_entry();
        let sel = GitSourceSelection {
            repo_url: fixture.url.clone(),
            branch: branch.to_string(),
            channel: Some(crate::SourceChannel::Preview),
            is_custom: false,
        };
        let dir = sel.checkout_dir(&paths, &studio);
        assert_ne!(
            dir,
            paths.app(&studio),
            "Preview собирается в отдельной папке, старый путь main не занимается"
        );
        assert!(dir.starts_with(&paths.apps));

        let flag = AtomicBool::new(false);
        let cancel = crate::CancelSignal {
            shutdown: &flag,
            operation: None,
        };

        // Клонируем выбранную ветку ТОЧНО с флагом --branch (не bare clone main).
        let sha1 = remote_head_sha(&fixture.url, branch).unwrap();
        let synced1 = ensure_selected_checkout(&sel, &dir, &sha1, &cancel)
            .expect("первичный клон выбранной ветки");
        assert_eq!(synced1, sha1);
        assert_eq!(git(&dir, &["branch", "--show-current"]), branch);

        let sha2 = commit_and_push_branch(&fixture, branch, "println!(\"preview-v2\");");
        assert_ne!(sha1, sha2);
        assert_eq!(
            local_head_sha(&dir).as_deref(),
            Some(sha1.as_str()),
            "локальный клон пока на старом SHA"
        );
        assert_eq!(
            remote_head_sha(&fixture.url, branch).unwrap(),
            sha2,
            "ls-remote видит актуальный remote HEAD"
        );
        assert!(update_available_for(&sha2, local_head_sha(&dir).as_deref()));

        let synced2 = ensure_selected_checkout(&sel, &dir, &sha2, &cancel)
            .expect("обновление до нового SHA выбранного ref");
        assert_eq!(synced2, sha2);
        assert_eq!(git(&dir, &["branch", "--show-current"]), branch);
        assert!(!update_available_for(
            &sha2,
            local_head_sha(&dir).as_deref()
        ));

        // Грязные файлы клона НЕ очищаются и не сбрасываются.
        fs::write(dir.join("src/main.rs"), "dirty local change\n").unwrap();
        let dirty_err = ensure_selected_checkout(&sel, &dir, &sha2, &cancel)
            .expect_err("грязный клон не перезаписывается");
        assert!(
            dirty_err.contains("локальные изменения") && dirty_err.contains("НЕ очищается"),
            "{dirty_err}"
        );
        assert_eq!(
            fs::read_to_string(dir.join("src/main.rs")).unwrap(),
            "dirty local change\n"
        );

        let _ = fs::remove_dir_all(&fixture.root);
    }

    #[test]
    fn c_no_silent_fallback_to_main_on_network_or_missing_branch_error() {
        let fixture = local_remote_fixture(
            "no-fallback",
            STUDIO_PREVIEW_BRANCH,
            "println!(\"preview\");",
        );
        let paths = make_paths(&fixture.root.join("hub"));
        let studio = studio_entry();
        let target = paths.binary(&studio);
        fs::write(&target, b"PREVIOUS-INSTALLED-BINARY\n").unwrap();
        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();
        }

        let selection = GitSourceSelection {
            repo_url: fixture.url.clone(),
            branch: "branch-that-does-not-exist".to_string(),
            channel: None,
            is_custom: true,
        };
        let err = remote_head_sha(&selection.repo_url, &selection.branch)
            .expect_err("несуществующая ветка → ошибка");
        assert!(err.contains("branch-that-does-not-exist"), "{err}");

        // Через полный путь `run_selected_source_flow` при ошибке выбранного ref бинарник не меняется и main не клонируется.
        AppSourcePreferences::set_choice_for_app(
            &preferences_file(&paths.config),
            &studio.name,
            AppSourceChoice::Custom {
                repo_url: fixture.url.clone(),
                branch: "branch-that-does-not-exist".to_string(),
            },
        )
        .unwrap();
        // Пользовательский источник без окна подтверждения отклоняется с точной меткой источника.
        let (tx, rx) = crossbeam_channel::unbounded();
        let flag = AtomicBool::new(false);
        let cancel = crate::CancelSignal {
            shutdown: &flag,
            operation: None,
        };
        assert!(!run_selected_source_flow(
            &studio,
            None,
            SourceRunMode::Normal,
            false,
            false,
            &paths,
            &tx,
            &cancel,
        ));
        let status_texts: Vec<String> = rx
            .try_iter()
            .filter_map(|ev| match ev {
                crate::Event::Finished(_, _, status) => Some(status),
                _ => None,
            })
            .collect();
        assert!(
            status_texts.iter().any(|s| s.contains(CUSTOM_SOURCE_LABEL)),
            "{status_texts:?}"
        );

        // При ошибке `ls-remote` (сеть/отсутствие URL) тоже никакого main.
        AppSourcePreferences::set_choice_for_app(
            &preferences_file(&paths.config),
            &studio.name,
            AppSourceChoice::Custom {
                repo_url: fixture
                    .root
                    .join("nonexistent-network-path")
                    .to_str()
                    .unwrap()
                    .into(),
                branch: "some-branch".to_string(),
            },
        )
        .unwrap();
        let sel_now = AppSourcePreferences::load_for_paths(&paths).selection_for(&studio);
        assert_eq!(
            sel_now.branch, "some-branch",
            "при ошибке ветка в выборе НЕ подменяется на main"
        );
        assert_eq!(fs::read(&target).unwrap(), b"PREVIOUS-INSTALLED-BINARY\n");
        assert!(
            !paths.app(&studio).exists(),
            "старый клон paths.app НЕ создавался/не переключался при ошибке"
        );

        let _ = fs::remove_dir_all(&fixture.root);
    }

    #[test]
    fn d_rejects_wrong_origin_url_branch_and_cargo_package_or_bin() {
        let wrong_pkg_fixture =
            local_remote_fixture("wrong-pkg", STUDIO_PREVIEW_BRANCH, "println!(\"x\");");
        write_cargo_repo(
            &wrong_pkg_fixture.work,
            "other-editor",
            "kadrix-studio",
            "println!(\"x\");",
        );
        git(&wrong_pkg_fixture.work, &["add", "Cargo.toml"]);
        git(&wrong_pkg_fixture.work, &["commit", "-m", "rename package"]);
        git(
            &wrong_pkg_fixture.work,
            &["push", "origin", STUDIO_PREVIEW_BRANCH],
        );
        let wrong_sha = git(
            &wrong_pkg_fixture.bare,
            &["rev-parse", &format!("refs/heads/{STUDIO_PREVIEW_BRANCH}")],
        );

        let paths = make_paths(&wrong_pkg_fixture.root.join("hub"));
        let studio = studio_entry();
        let source_dir = paths.apps.join("manual-wrong-pkg-clone");
        let sel = GitSourceSelection {
            repo_url: wrong_pkg_fixture.url.clone(),
            branch: STUDIO_PREVIEW_BRANCH.into(),
            channel: None,
            is_custom: true,
        };
        let flag = AtomicBool::new(false);
        let cancel = crate::CancelSignal {
            shutdown: &flag,
            operation: None,
        };
        ensure_selected_checkout(&sel, &source_dir, &wrong_sha, &cancel).unwrap();

        // Бинарник «kadrix-studio» объявлен у ДРУГОГО пакета — это обязано отклоняться.
        let (tx, rx) = crossbeam_channel::unbounded();
        assert!(!build_selected_source_app(
            &studio,
            &paths,
            &source_dir,
            &sel,
            &wrong_sha,
            false,
            false,
            &tx,
            &cancel,
        ));
        let reason = rx
            .try_iter()
            .filter_map(|ev| match ev {
                crate::Event::Finished(_, false, s) => Some(s),
                _ => None,
            })
            .collect::<Vec<_>>()
            .join("\n");
        assert!(
            reason.contains("Cargo-пакет") && reason.contains("other-editor"),
            "{reason}"
        );
        assert!(!paths.binary(&studio).exists());

        // Pure проверка: бинарник от другого пакета не засчитывается.
        let meta_two_pkgs = r#"{"packages":[
            {"name":"kadrix-studio","targets":[{"name":"library_only","kind":["lib"]}]},
            {"name":"helper","targets":[{"name":"kadrix-studio","kind":["bin"]}]}
        ]}"#;
        assert!(
            verify_cargo_package_and_binary(meta_two_pkgs, "kadrix-studio", "kadrix-studio")
                .is_err()
        );
        assert!(verify_cargo_package_and_binary(meta_two_pkgs, "helper", "kadrix-studio").is_ok());
        let meta_good_studio = r#"{"packages":[{"name":"kadrix-studio","targets":[{"name":"kadrix-studio","kind":["bin"]}]}]}"#;
        assert!(verify_cargo_package_and_binary(
            meta_good_studio,
            "kadrix-studio",
            "kadrix-studio"
        )
        .is_ok());

        // Несовпадение URL (origin клона относится к ДРУГОМУ источнику): менять/переиспользовать чужой клон запрещено.
        let other_url = "https://github.com/example/different-repo.git";
        let wrong_origin_sel = GitSourceSelection {
            repo_url: other_url.into(),
            branch: STUDIO_PREVIEW_BRANCH.into(),
            channel: None,
            is_custom: true,
        };
        let origin_err =
            ensure_selected_checkout(&wrong_origin_sel, &source_dir, &wrong_sha, &cancel)
                .expect_err("клон с другим origin URL должен отклоняться");
        assert!(
            origin_err.contains("origin") && origin_err.contains("не совпадает"),
            "{origin_err}"
        );
        assert_eq!(
            git(&source_dir, &["remote", "get-url", "origin"]),
            wrong_pkg_fixture.url
        );

        // Неверная ветка: валидатор отклоняет опасные и небезопасные ref, а сверка проверяет точную ветку.
        for bad_branch in ["", "-rf", "../main", "with space", "refs/pull/1/head"] {
            assert!(
                validate_repo_and_branch(&wrong_pkg_fixture.url, bad_branch).is_err(),
                "{bad_branch} должен быть отклонён"
            );
        }
        assert!(validate_repo_and_branch("https://example.invalid/a b", "main").is_err());
        // Существующий клон на Preview ветке не проходит проверку под видом `main`:
        assert!(crate::verify_git_source_refs(&source_dir, &sel.repo_url, "main").is_err());
        assert_eq!(
            git(&source_dir, &["branch", "--show-current"]),
            STUDIO_PREVIEW_BRANCH
        );

        let _ = fs::remove_dir_all(&wrong_pkg_fixture.root);
    }

    #[test]
    fn e_failed_build_keeps_previous_binary_runnable_and_backups_are_atomic() {
        let branch = STUDIO_PREVIEW_BRANCH;
        let fixture =
            local_remote_fixture("failed-build", branch, "println!(\"GOOD_VERSION_ONE\");");
        let paths = make_paths(&fixture.root.join("hub"));
        let studio = studio_entry();

        // Пользовательская внешняя копия и файлы проекта/медиа — контрольные стражи: они не должны меняться.
        let external_copy = fixture.root.join("fake-home/.local/bin/kadrix-studio");
        fs::create_dir_all(external_copy.parent().unwrap()).unwrap();
        fs::write(&external_copy, b"EXTERNAL-USER-COPY-KEEP").unwrap();
        fs::create_dir_all(fixture.root.join("user-projects")).unwrap();
        fs::write(
            fixture.root.join("user-projects/proj.kadrix.json"),
            b"{\"version\":6}",
        )
        .unwrap();

        // Сохраняем выбор пользовательского источника в конфиг этого теста (не глобального HOME!).
        AppSourcePreferences::set_choice_for_app(
            &preferences_file(&paths.config),
            &studio.name,
            AppSourceChoice::Custom {
                repo_url: fixture.url.clone(),
                branch: branch.to_string(),
            },
        )
        .unwrap();

        let flag = AtomicBool::new(false);
        let cancel = crate::CancelSignal {
            shutdown: &flag,
            operation: None,
        };

        // 1) Успешная установка из Custom источника с явным подтверждением URL/ref/SHA.
        let (tx1, rx1) = crossbeam_channel::unbounded();
        let confirm1 = prepare_source_confirmation_for(&studio, &paths)
            .expect("подготовка подтверждения из локального источника");
        assert_eq!(confirm1.repo_url, fixture.url);
        assert_eq!(confirm1.branch, branch);
        assert!(crate::is_valid_commit_sha(&confirm1.resolved_sha));
        assert_eq!(confirm1.source_label, CUSTOM_SOURCE_LABEL);
        assert_eq!(confirm1.channel_name, CUSTOM_SOURCE_LABEL);
        let ok1 = run_selected_source_flow(
            &studio,
            Some(&confirm1),
            SourceRunMode::Normal,
            false,
            false,
            &paths,
            &tx1,
            &cancel,
        );
        assert!(
            ok1,
            "ожидалась успешная установка из Custom источника: {}",
            rx1.try_iter()
                .filter_map(|ev| match ev {
                    crate::Event::Finished(_, _, s) => Some(s),
                    crate::Event::Log(_, l) => Some(l),
                    _ => None,
                })
                .collect::<Vec<_>>()
                .join(" | ")
        );
        drop(rx1);

        let target = paths.binary(&studio);
        assert_eq!(confirm1.resolved_sha, sha_of_remote(&fixture, branch));
        assert_installed_record(&paths, branch, &fixture.url, &confirm1.resolved_sha);

        // Запускаем реально установленный бинарник и убеждаемся, что это сборка из выбранной ветки.
        let run1 = Command::new(&target)
            .output()
            .expect("запуск установленного бинарника");
        assert!(
            String::from_utf8_lossy(&run1.stdout).contains("GOOD_VERSION_ONE"),
            "{:?}",
            run1
        );

        // 2) Ломаем сборку нового коммита в ТОЙ ЖЕ ветке Preview (`compile_error!`).
        let broken_sha = commit_and_push_branch(
            &fixture,
            branch,
            "compile_error!(\"broken build in test\");",
        );
        let (tx2, rx2) = crossbeam_channel::unbounded();
        let confirm2 = prepare_source_confirmation_for(&studio, &paths).unwrap();
        assert_eq!(
            confirm2.resolved_sha, broken_sha,
            "окно подтверждения получило НОВЫЙ remote HEAD, а не SHA старого локального клона"
        );
        assert_eq!(
            confirm2.local_sha.as_deref(),
            Some(confirm1.resolved_sha.as_str())
        );
        let ok2 = run_selected_source_flow(
            &studio,
            Some(&confirm2),
            SourceRunMode::Normal,
            false,
            false,
            &paths,
            &tx2,
            &cancel,
        );
        let all_events2: Vec<String> = rx2
            .try_iter()
            .filter_map(|ev| match ev {
                crate::Event::Finished(_, _, s) => Some(s),
                crate::Event::Log(_, l) => Some(l),
                _ => None,
            })
            .collect();
        assert!(!ok2, "сломанная сборка не должна завершаться успехом");
        assert!(
            all_events2.iter().any(|line| line.contains("Остаётся в")
                || line.contains("остаётся")
                || line.contains("Бинарник")),
            "{all_events2:?}"
        );

        // Прежняя версия в Bin/ стоит на месте и РЕАЛЬНО запускается (та же GOOD_VERSION_ONE, а не сломанная сборка).
        assert!(target.is_file());
        let run2 = Command::new(&target)
            .output()
            .expect("прежняя версия остаётся запускаемой после неудачной сборки");
        assert!(
            String::from_utf8_lossy(&run2.stdout).contains("GOOD_VERSION_ONE"),
            "bin stdout: {:?}",
            run2
        );
        assert_installed_record(&paths, branch, &fixture.url, &confirm1.resolved_sha);

        // Внешний файл ~/.local/bin, проекты и данные пользователя не тронуты; auto-open/auto-save не вызывался.
        assert_eq!(
            fs::read(&external_copy).unwrap(),
            b"EXTERNAL-USER-COPY-KEEP"
        );
        assert_eq!(
            fs::read(fixture.root.join("user-projects/proj.kadrix.json")).unwrap(),
            b"{\"version\":6}"
        );

        let _ = fs::remove_dir_all(&fixture.root);
    }

    fn sha_of_remote(fixture: &LocalRemoteFixture, branch: &str) -> String {
        git(
            &fixture.bare,
            &["rev-parse", &format!("refs/heads/{branch}")],
        )
    }

    fn assert_installed_record(paths: &crate::AppPaths, branch: &str, url: &str, sha: &str) {
        let prefs = AppSourcePreferences::load_for_paths(paths);
        let rec = prefs
            .installed
            .get("NexoraStudio")
            .expect("запись об установленном источнике сохранена");
        assert_eq!(rec.branch, branch);
        assert_eq!(rec.repo_url, url);
        assert_eq!(rec.commit_sha, sha);
    }

    #[test]
    fn f_source_choice_persists_per_card_and_migrates_without_losing_records() {
        let root = temp_root("persist-migrate");
        let paths = make_paths(&root);
        let studio = studio_entry();
        let voice = catalog_entry("NexoraVoice");
        let file = preferences_file(&paths.config);

        // Существующий файл старого формата с записями других карточек и дополнительными полями.
        fs::write(
            &file,
            r#"{
                "version": 0,
                "entries": { "NexoraVoice": { "kind": "custom", "repo_url": "https://example.invalid/voice-mine.git", "branch": "voice-custom-branch" } },
                "installed": { "NexoraVoice": { "repo_url": "https://example.invalid/voice-mine.git", "branch": "voice-custom-branch", "commit_sha": "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa" } },
                "preserved_note_from_old_version": { "ids": [1, 2, 3] }
            }"#,
        )
        .unwrap();
        let settings_json_before = "{\"auto_check_seconds\":777,\"saved_marker\":\"KEEP_ME\"}";
        fs::write(paths.config.join("settings.json"), settings_json_before).unwrap();
        fs::write(paths.config.join("apps.json"), "[{\"name\":\"CustomApp\"}]").unwrap();

        let init = AppSourcePreferences::initialize_defaults(&file)
            .expect("инициализация ставит дефолт Stable для Studio и сохраняет остальное");
        let v_sel = init.selection_for(&voice);
        assert_eq!(v_sel.repo_url, "https://example.invalid/voice-mine.git");
        assert_eq!(v_sel.branch, "voice-custom-branch");
        assert!(v_sel.is_custom);
        assert_eq!(v_sel.channel_name(), CUSTOM_SOURCE_LABEL);
        assert_eq!(
            init.extra.get("preserved_note_from_old_version").unwrap()["ids"][1],
            2
        );

        let s_sel = init.selection_for(&studio);
        assert_eq!(s_sel.branch, crate::STUDIO_BRANCH);
        assert_eq!(s_sel.channel_name(), "Stable");
        assert_eq!(
            init.entries.get("NexoraStudio"),
            Some(&AppSourceChoice::Stable)
        );

        // «Перезапуск Hub» — загрузка с диска заново оставляет Stable main.
        let reloaded = AppSourcePreferences::load(&file);
        assert_eq!(reloaded.selection_for(&studio).branch, crate::STUDIO_BRANCH);
        assert_eq!(reloaded.selection_for(&studio).channel_name(), "Stable");

        // Явный выбор Preview работает, переживает перезагрузку и не влияет на Voice и клон main.
        AppSourcePreferences::set_choice_for_app(&file, &studio.name, AppSourceChoice::Preview)
            .unwrap();
        let after_preview = AppSourcePreferences::load(&file);
        assert_eq!(
            after_preview.selection_for(&studio).branch,
            STUDIO_PREVIEW_BRANCH
        );
        assert_eq!(
            after_preview.selection_for(&studio).channel_name(),
            "Preview"
        );
        assert_ne!(
            after_preview
                .selection_for(&studio)
                .checkout_dir(&paths, &studio),
            s_sel.checkout_dir(&paths, &studio)
        );
        assert_eq!(after_preview.selection_for(&voice), v_sel);

        // Возврат Studio в Stable main оставляет Voice без изменений.
        AppSourcePreferences::set_choice_for_app(&file, &studio.name, AppSourceChoice::Stable)
            .unwrap();
        let after_stable = AppSourcePreferences::load(&file);
        assert_eq!(after_stable.selection_for(&studio).branch, "main");
        assert_eq!(after_stable.selection_for(&voice), v_sel);

        // Пользовательский источник для Studio: точная метка и отдельная папка от Stable/Preview.
        AppSourcePreferences::set_choice_for_app(
            &file,
            &studio.name,
            AppSourceChoice::Custom {
                repo_url: "https://example.invalid/studio-fork.git".into(),
                branch: "custom-branch-x".into(),
            },
        )
        .unwrap();
        let after_custom = AppSourcePreferences::load(&file);
        let cs = after_custom.selection_for(&studio);
        assert!(cs.is_custom);
        assert_eq!(cs.channel_name(), CUSTOM_SOURCE_LABEL);
        assert_eq!(cs.source_label(), CUSTOM_SOURCE_LABEL);
        assert_ne!(cs.channel_name(), "Stable");
        assert_ne!(cs.channel_name(), "Preview");
        assert_ne!(cs.checkout_dir(&paths, &studio), paths.app(&studio));
        assert_eq!(after_custom.selection_for(&voice), v_sel);

        // Файлы Settings / apps.json и записи других карточек в app-sources.json НЕ потеряны и НЕ перезаписаны.
        assert_eq!(
            fs::read_to_string(paths.config.join("settings.json")).unwrap(),
            settings_json_before
        );
        assert_eq!(
            fs::read_to_string(paths.config.join("apps.json")).unwrap(),
            "[{\"name\":\"CustomApp\"}]"
        );
        assert!(after_custom.installed.contains_key("NexoraVoice"));
        assert!(after_custom
            .extra
            .contains_key("preserved_note_from_old_version"));

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn source_labels_refs_and_plan_expose_selected_channel_full_ref_and_shas() {
        let root = temp_root("labels_refs");
        let paths = make_paths(&root);
        let studio = studio_entry();
        let prefs = AppSourcePreferences::default();
        let sel_def = prefs.selection_for(&studio);
        assert_eq!(sel_def.channel_name(), "Stable");
        assert_eq!(sel_def.branch, crate::STUDIO_BRANCH);
        assert_eq!(sel_def.card_channel_branch_text(), "Stable · main");

        let mut preview_prefs = prefs.clone();
        preview_prefs
            .entries
            .insert(studio.name.clone(), AppSourceChoice::Preview);
        let sel_prev = preview_prefs.selection_for(&studio);
        assert_eq!(sel_prev.channel_name(), "Preview");
        assert_eq!(sel_prev.branch, STUDIO_PREVIEW_BRANCH);
        assert_eq!(
            sel_prev.card_channel_branch_text(),
            format!("Preview · {STUDIO_PREVIEW_BRANCH}")
        );
        assert!(sel_prev.source_label().contains(crate::STUDIO_REPO));
        let sel_stable = GitSourceSelection {
            repo_url: crate::STUDIO_REPO.to_string(),
            branch: "main".to_string(),
            channel: Some(crate::SourceChannel::Stable),
            is_custom: false,
        };
        assert_eq!(sel_stable.card_channel_branch_text(), "Stable · main");
        let sel_custom = GitSourceSelection {
            repo_url: "https://example.invalid/u/r.git".to_string(),
            branch: "my/feature-ref".to_string(),
            channel: None,
            is_custom: true,
        };
        assert_eq!(sel_custom.source_label(), CUSTOM_SOURCE_LABEL);
        assert_eq!(sel_custom.channel_name(), CUSTOM_SOURCE_LABEL);
        assert!(sel_custom
            .card_channel_branch_text()
            .contains("my/feature-ref"));

        let plan_stable = selected_channel_plan_text(
            &studio,
            &paths,
            &prefs,
            "0123456789abcdef0123456789abcdef01234567",
            false,
        );
        assert!(plan_stable.contains(crate::STUDIO_REPO), "{plan_stable}");
        assert!(plan_stable.contains("• Канал: Stable"), "{plan_stable}");
        assert!(
            plan_stable.contains(&format!("• Ветка / ref: {} ", crate::STUDIO_BRANCH)),
            "{plan_stable}"
        );
        assert!(
            !plan_stable.contains(STUDIO_PREVIEW_BRANCH),
            "план Stable по умолчанию не должен содержать ветку Preview: {plan_stable}"
        );

        let plan = selected_channel_plan_text(
            &studio,
            &paths,
            &preview_prefs,
            "0123456789abcdef0123456789abcdef01234567",
            false,
        );
        assert!(plan.contains(crate::STUDIO_REPO), "{plan}");
        assert!(plan.contains("• Канал: Preview"), "{plan}");
        assert!(plan.contains(STUDIO_PREVIEW_BRANCH), "{plan}");
        assert!(plan.contains(STUDIO_PREVIEW_WARNING), "{plan}");
        assert!(
            plan.contains("0123456789abcdef0123456789abcdef01234567"),
            "{plan}"
        );
        assert!(plan.contains("HEAD"), "{plan}");
    }

    #[test]
    fn flatpak_sha256_release_and_system_cards_refuse_custom_git_source() {
        let word = catalog_entry("WordCraft");
        let obs = catalog_entry("OBS Studio");
        let vlc = catalog_entry("VLC");
        let grab = catalog_entry("NexoraGrab");
        for app in [&word, &obs, &vlc, &grab] {
            assert!(
                !supports_custom_git_source(app),
                "{} не должен допускать custom git",
                app.name
            );
            assert!(!supports_source_choice(app));
            assert!(
                guard_selected_source_app(app).is_err(),
                "guard обязан отклонить {}",
                app.name
            );
        }
        // Даже при ручной записи Custom в JSON исполнитель отклоняет путь до Flatpak/SHA-256 логики.
        let mut prefs = AppSourcePreferences::default();
        prefs.entries.insert(
            word.name.clone(),
            AppSourceChoice::Custom {
                repo_url: "https://evil.example/repo.git".into(),
                branch: "main".into(),
            },
        );
        assert!(
            !prefs.selection_for(&word).is_custom,
            "для Flatpak SHA-256 карточки custom из JSON не превращается в git-сборку"
        );

        // Studio поддерживает оба пресета и Custom; Custom у Studio не меняет `app.repo` карточки.
        let studio = studio_entry();
        assert!(supports_studio_presets(&studio));
        assert!(supports_custom_git_source(&studio));
        assert_eq!(studio.repo, crate::STUDIO_REPO);

        // Сохранённый `custom` в плане текста карточки несёт точную метку и не называется Stable/Preview.
        let root = temp_root("plan-custom");
        let paths = make_paths(&root);
        let mut s_prefs = AppSourcePreferences::default();
        s_prefs.entries.insert(
            studio.name.clone(),
            AppSourceChoice::Custom {
                repo_url: "https://example.invalid/fork.git".into(),
                branch: "custom/ref".into(),
            },
        );
        let plan = selected_channel_plan_text(&studio, &paths, &s_prefs, "", false);
        assert!(plan.contains(CUSTOM_SOURCE_LABEL));
        assert!(plan.contains("custom/ref") && plan.contains("https://example.invalid/fork.git"));
        assert!(plan.contains("атомарн"));
        assert!(plan.contains("не влита в main") == false);

        let mut p_prefs = AppSourcePreferences::default();
        p_prefs
            .entries
            .insert(studio.name.clone(), AppSourceChoice::Preview);
        let p_text = selected_channel_plan_text(&studio, &paths, &p_prefs, "", true);
        assert!(p_text.contains("Preview") && p_text.contains(STUDIO_PREVIEW_BRANCH));
        assert!(p_text.contains("не влита в main") && p_text.contains("формат проекта v6"));
        assert!(p_text.contains("не открывает и не сохраняет проекты"));

        let _ = fs::remove_dir_all(&root);
    }
}

#[cfg(test)]
mod batch_plan_and_installed_record_tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_root(tag: &str) -> PathBuf {
        let n = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir =
            std::env::temp_dir().join(format!("nx-batch-plan-{tag}-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_paths(root: &Path) -> crate::AppPaths {
        crate::AppPaths {
            root: root.to_path_buf(),
            apps: root.join("Apps"),
            bin: root.join("Bin"),
            projects: root.join("Projects"),
            media: root.join("Media"),
            config: root.join("Config"),
            logs: root.join("Logs"),
        }
    }

    fn cat_app(name: &str) -> crate::AppEntry {
        crate::Settings::default()
            .apps
            .into_iter()
            .find(|a| a.name == name)
            .unwrap()
    }

    #[test]
    fn batch_plan_rows_are_postrochno_exact_and_skip_non_updates_with_honest_reasons() {
        let root = temp_root("rows");
        let paths = make_paths(&root);
        let default_prefs = AppSourcePreferences::default();
        let studio = cat_app("NexoraStudio");
        let voice = cat_app("NexoraVoice");
        let grab = cat_app("NexoraGrab");
        let obs = cat_app("OBS Studio");
        assert_eq!(
            default_prefs.selection_for(&studio).branch,
            crate::STUDIO_BRANCH,
            "по умолчанию Studio в плане обновлений на Stable main"
        );
        let mut prefs = default_prefs;
        prefs
            .entries
            .insert(studio.name.clone(), AppSourceChoice::Preview);

        let sel_stable = GitSourceSelection {
            repo_url: crate::STUDIO_REPO.into(),
            branch: "main".into(),
            channel: Some(crate::SourceChannel::Stable),
            is_custom: false,
        };
        let sel_preview = prefs.selection_for(&studio);
        assert_eq!(sel_preview.branch, STUDIO_PREVIEW_BRANCH);

        let inst = InstalledSourceRecord {
            repo_url: crate::STUDIO_REPO.into(),
            branch: "main".into(),
            commit_sha: "1".repeat(40),
        };

        // Stable selection with newer remote SHA while installed was main -> update to explicit choice.
        let row_upd = build_batch_plan_row(
            &studio,
            &paths,
            &sel_preview,
            true,
            Some(&inst),
            Some("1".repeat(40)),
            Some(Ok("2".repeat(40))),
        );
        assert!(row_upd.will_update && row_upd.block_reason.is_none());
        assert_eq!(row_upd.channel_name, "Preview");
        assert_eq!(row_upd.branch, STUDIO_PREVIEW_BRANCH);
        assert_eq!(row_upd.target_bin, paths.binary(&studio));
        assert!(row_upd.target_bin.starts_with(&paths.bin));
        let conf = row_upd.confirm.as_ref().unwrap();
        assert_eq!(conf.resolved_sha, "2".repeat(40));
        assert_eq!(conf.installed_sha.as_deref(), Some("1".repeat(40).as_str()));
        assert!(row_upd.plan_text.contains("перевод") || row_upd.plan_text.contains("Перевод"));

        // Same remote SHA as installed -> no update, reason explicit.
        let row_same = build_batch_plan_row(
            &studio,
            &paths,
            &sel_stable,
            true,
            Some(&inst),
            None,
            Some(Ok("1".repeat(40))),
        );
        assert!(!row_same.will_update && row_same.confirm.is_none());
        assert!(row_same.plan_text.contains("актуальна"));

        // Network error on Voice row -> will_update=false with exact reason, does NOT affect Studio row!
        let vsel = GitSourceSelection {
            repo_url: crate::VOICE_REPO.into(),
            branch: "main".into(),
            channel: Some(crate::SourceChannel::Stable),
            is_custom: false,
        };
        let row_voice_err = build_batch_plan_row(
            &voice,
            &paths,
            &vsel,
            true,
            Some(&inst),
            None,
            Some(Err("таймаут сети: сервер не ответил".into())),
        );
        assert!(!row_voice_err.will_update);
        assert!(row_voice_err
            .block_reason
            .as_deref()
            .unwrap()
            .contains("таймаут сети"));
        assert!(row_voice_err.confirm.is_none());

        // Package cards never get confirm/Custom Git.
        for pkg in [&grab, &obs] {
            let r = build_batch_plan_row(
                pkg,
                &paths,
                &prefs.selection_for(pkg),
                true,
                Some(&inst),
                None,
                Some(Ok("3".repeat(40))),
            );
            assert!(!r.will_update && r.confirm.is_none());
            assert!(r.block_reason.is_some());
        }

        let _ = fs::remove_dir_all(&root);
    }

    #[test]
    fn remove_clears_only_installed_sha_and_preserves_user_choice_and_extra_fields() {
        let root = temp_root("clear");
        let cfg = root.join("Config");
        let paths = crate::AppPaths {
            root: root.clone(),
            apps: root.join("Apps"),
            bin: root.join("Bin"),
            projects: root.join("Projects"),
            media: root.join("Media"),
            config: cfg.clone(),
            logs: root.join("Logs"),
        };
        fs::create_dir_all(&cfg).unwrap();
        let file = preferences_file(&cfg);
        // Seed extra field and two cards' choices + two installed records.
        fs::write(&file, r#"{"version":1,"entries":{"NexoraStudio":{"kind":"stable"}},"installed":{"NexoraStudio":{"repo_url":"https://x","branch":"main","commit_sha":"aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa"},"NexoraVoice":{"repo_url":"https://y","branch":"main","commit_sha":"bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb"}},"user_custom_extra":"сохрани-меня"}"#).unwrap();

        AppSourcePreferences::clear_installed_for_app(&file, "NexoraStudio").unwrap();
        let loaded = AppSourcePreferences::load(&file);
        assert!(!loaded.installed.contains_key("NexoraStudio"));
        assert!(loaded.installed.contains_key("NexoraVoice"));
        assert_eq!(
            loaded.entries.get("NexoraStudio"),
            Some(&AppSourceChoice::Stable)
        );
        assert_eq!(
            loaded
                .extra
                .get("user_custom_extra")
                .and_then(|v| v.as_str()),
            Some("сохрани-меня")
        );

        let _ = paths;
        let _ = fs::remove_dir_all(&root);
    }
}
