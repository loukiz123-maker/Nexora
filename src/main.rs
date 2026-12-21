mod launcher_ui;

use crossbeam_channel::{bounded, Receiver, Sender};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, OpenOptions},
    io::{BufRead, BufReader, Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex, OnceLock},
    thread,
    time::Duration,
};

const NEXORA_REPO: &str = "https://github.com/loukiz123-maker/Nexora.git";
const STUDIO_REPO: &str = "https://github.com/loukiz123-maker/NexoraStudio.git";
const STUDIO_BRANCH: &str = "main";
const VOICE_REPO: &str = "https://github.com/loukiz123-maker/NexoraVoice.git";
const VOICE_BRANCH: &str = "main";
const GRAB_REPO: &str = "https://github.com/loukiz123-maker/NexoraGrab.git";
const GRAB_RELEASE_TAG: &str = "v0.2.0";
const GRAB_RELEASE_URL: &str = "https://github.com/loukiz123-maker/NexoraGrab/releases/download/v0.2.0/nexoragrab-v0.2.0-linux-x86_64";
const GRAB_RELEASE_SHA256: &str = "b1bbc367ebf9fd0a26b6d48d0b484e5f57d28cc0db1bcd34ca6cf29f08052a0a";
const RUSTSTUDIO_REPO: &str = "https://github.com/loukiz123-maker/RUSTSTUDIO-IDE.git";
const RUSTSTUDIO_BINARY: &str = "ruststudio";
const RUSTSTUDIO_BRANCH: &str = "arena/c73f8233-ruststudio-ide";
const RUSTSTUDIO_BROKEN_COMMIT: &str = "f76901a2c05db6e9bfffbd0d8db8f9f29c1f06cd";
const RUSTSTUDIO_VERIFIED_COMMIT: &str = "05ad30d62dc66d83b993ac2ba00663a01b766e06";
const HUB_ICON_PNG: &[u8] = include_bytes!("../assets/brand/nexora-hub.png");
fn bundled_icon_bytes(app: &AppEntry) -> Option<&'static [u8]> {
    // Card icons shown inside Nexora Hub.
    // Third-party apps use byte-identical official brand icons from their upstream tags/releases
    // (assets/brand/, provenance and licenses documented in assets/brand/README.md and docs/ICONS.md).
    // Flatpak/system packages keep installing their own menu icons and shortcuts — Hub never replaces them.
    match app.name.as_str() {
        "OBS Studio" => Some(&include_bytes!("../assets/brand/obs-studio.png")[..]),
        "VLC" => Some(&include_bytes!("../assets/brand/vlc.png")[..]),
        "WordCraft" => Some(&include_bytes!("../assets/brand/wordcraft.png")[..]),
        "PdfCraft" => Some(&include_bytes!("../assets/brand/pdfcraft.png")[..]),
        "GridCraft" => Some(&include_bytes!("../assets/brand/gridcraft.png")[..]),
        "DeckCraft" => Some(&include_bytes!("../assets/brand/deckcraft.png")[..]),
        "EasyEffects" => Some(&include_bytes!("../assets/brand/easyeffects.png")[..]),
        // Nexora ecosystem cards use family colored squircle tiles with unique initials.
        "NexoraStudio" => Some(&include_bytes!("../assets/brand/nexora-studio.png")[..]),
        "NexoraMusic" => Some(&include_bytes!("../assets/brand/nexora-music.png")[..]),
        "NexoraGrab" => Some(&include_bytes!("../assets/brand/nexora-grab.png")[..]),
        "NexoraVoice" => Some(&include_bytes!("../assets/brand/nexora-voice.png")[..]),
        "NexoraBrowser" => Some(&include_bytes!("../assets/brand/nexora-browser.png")[..]),
        "NexoraAudio" => Some(&include_bytes!("../assets/brand/nexora-audio.png")[..]),
        "NexoraFonts" => Some(&include_bytes!("../assets/brand/nexora-fonts.png")[..]),
        "NexoraColor" => Some(&include_bytes!("../assets/brand/nexora-color.png")[..]),
        "RUSTSTUDIO-IDE" => Some(&include_bytes!("../assets/brand/ruststudio-ide.png")[..]),
        // Historical bundled icons of legacy records preserved from old settings (source files kept untouched).
        "NexoraRec" => Some(&include_bytes!("../assets/icons/nexora-rec.png")[..]),
        "NexoraFX" => Some(&include_bytes!("../assets/icons/nexora-fx.png")[..]),
        "NexoraPlay" => Some(&include_bytes!("../assets/icons/nexora-play.png")[..]),
        "NexoraShot" => Some(&include_bytes!("../assets/icons/nexora-shot.png")[..]),
        "NexoraConvert" => Some(&include_bytes!("../assets/icons/nexora-convert.png")[..]),
        _ => None,
    }
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
enum CatalogAvailability {
    #[default]
    SourceUnverified,
    Available,
    InDevelopment,
    Planned,
    BrokenUpstream,
    UnsupportedArchitecture,
}
#[derive(Clone, Debug, Serialize, Deserialize)]
struct AppEntry {
    name: String,
    repo: String,
    binary: String,
    #[serde(default)]
    availability: CatalogAvailability,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum PackageManager { Pacman, Apt, Dnf, Zypper }
impl PackageManager {
    fn label(self) -> &'static str { match self { Self::Pacman => "pacman", Self::Apt => "APT", Self::Dnf => "DNF", Self::Zypper => "zypper" } }
}
#[derive(Clone)]
struct PackageInstallConfirmation { manager: PackageManager, package: String, app_name: String, plan: String }

fn system_package(app: &AppEntry) -> Option<&str> {
    app.repo.strip_prefix("system://").or_else(|| app.repo.strip_prefix("pacman://"))
}
fn flatpak_ref(app: &AppEntry) -> Option<&str> { app.repo.strip_prefix("flatpakref://") }

// SHA-256 values verified against the GitHub API `digest` field of official storytold release assets.
fn flatpak_download(app: &AppEntry) -> Option<(&str, &str)> {
    let value = app.repo.strip_prefix("flatpak://")?;
    let (url, checksum) = value.split_once('|')?;
    if cfg!(target_arch = "aarch64") {
        return match app.name.as_str() {
            "WordCraft" => Some(("https://github.com/storytold/wordcraft/releases/download/v0.21.0/wordcraft-0.21.0-linux-aarch64.flatpak", "4688258aec5609a78a6bc4eb30c8e68ed61e5b55ef132c5d229d512c36731b83")),
            "PdfCraft" => Some(("https://github.com/storytold/pdfcraft/releases/download/v0.23.2/pdfcraft-0.23.2-linux-aarch64.flatpak", "88d4e8b44480738f242aeeaecc47e0235159599704b7d346697bba7171cf3906")),
            "GridCraft" => Some(("https://github.com/storytold/gridcraft/releases/download/v0.20.0/gridcraft-0.20.0-linux-aarch64.flatpak", "b17a12bc82a1f0d0d208ac40f4bc3d4f00c2982e429d58f954347eacda055e2e")),
            "DeckCraft" => Some(("https://github.com/storytold/deckcraft/releases/download/v0.20.0/deckcraft-0.20.0-linux-aarch64.flatpak", "a11f309a7466707b1c65aa966a18d5bff687689d6f863a778cccaef1ee06a754")),
            _ => None,
        };
    }
    if cfg!(target_arch = "x86_64") { Some((url, checksum)) } else { None }
}

fn same_source_repo(left: &str, right: &str) -> bool {
    fn normalized(value: &str) -> &str {
        let trimmed = value.trim().trim_end_matches('/');
        trimmed.strip_suffix(".git").unwrap_or(trimmed)
    }
    !left.trim().is_empty() && !right.trim().is_empty() && normalized(left) == normalized(right)
}

fn is_external_catalog_app(app: &AppEntry) -> bool { system_package(app).is_some() || flatpak_ref(app).is_some() || app.repo.starts_with("flatpak://") }
fn is_archived_catalog_app(app: &AppEntry) -> bool {
    matches!(app.name.as_str(), "NexoraRec" | "NexoraPlay" | "NexoraFX" | "NexoraConvert" | "NexoraShot")
}

fn canonical_catalog_entry(app: &AppEntry) -> Option<AppEntry> {
    bundled_catalog_entries().iter().find(|entry| entry.name == app.name).cloned()
}

fn source_package_name(app: &AppEntry) -> Option<&'static str> {
    match app.name.as_str() {
        "NexoraStudio" if app.binary == "kadrix-studio" && same_source_repo(&app.repo, STUDIO_REPO) => Some("kadrix-studio"),
        "NexoraVoice" if app.binary == "nexoravoice" && same_source_repo(&app.repo, VOICE_REPO) => Some("nexoravoice"),
        _ => None,
    }
}
fn source_branch(app: &AppEntry) -> Option<&'static str> {
    if source_package_name(app).is_none() { return None; }
    match app.name.as_str() {
        "NexoraStudio" => Some(STUDIO_BRANCH),
        "NexoraVoice" => Some(VOICE_BRANCH),
        _ => None,
    }
}
fn pinned_branch(app: &AppEntry) -> Option<&'static str> { source_branch(app) }

// Official prebuilt release asset from loukiz123-maker/NexoraGrab v0.2.0 (only x86_64 is published upstream).
fn binary_release_download(app: &AppEntry) -> Option<(&'static str, &'static str)> {
    if app.name == "NexoraGrab" && app.binary == "nexoragrab" && same_source_repo(&app.repo, GRAB_REPO) && cfg!(target_arch = "x86_64") {
        Some((GRAB_RELEASE_URL, GRAB_RELEASE_SHA256))
    } else { None }
}

// Exact Flatpak application IDs from upstream manifests (not localized display names).
fn external_flatpak_id(app: &AppEntry) -> Option<&str> {
    if let Some(id) = flatpak_ref(app) {
        return matches!((app.name.as_str(), id),
            ("OBS Studio", "com.obsproject.Studio") | ("EasyEffects", "com.github.wwmm.easyeffects")).then_some(id);
    }
    if app.repo.starts_with("flatpak://") {
        let canonical = canonical_catalog_entry(app)?;
        if canonical.repo != app.repo || canonical.availability != CatalogAvailability::Available { return None; }
        return match app.name.as_str() {
            "WordCraft" => Some("ai.storyteller.wordcraft"),
            "PdfCraft" => Some("ai.storyteller.pdfcraft"),
            "GridCraft" => Some("ai.storyteller.gridcraft"),
            "DeckCraft" => Some("ai.storyteller.deckcraft"),
            _ => None,
        };
    }
    None
}

fn catalog_availability(app: &AppEntry) -> CatalogAvailability {
    if is_archived_catalog_app(app) { return CatalogAvailability::SourceUnverified; }
    let Some(canonical) = canonical_catalog_entry(app) else { return CatalogAvailability::SourceUnverified; };
    if canonical.name == "NexoraBrowser" {
        return if app.repo.trim().is_empty() { canonical.availability } else { CatalogAvailability::SourceUnverified };
    }
    if !same_source_repo(&app.repo, &canonical.repo) || app.binary != canonical.binary {
        return CatalogAvailability::SourceUnverified;
    }
    match canonical.availability {
        CatalogAvailability::Available => {
            if canonical.repo.starts_with("flatpak://") {
                if flatpak_download(&canonical).is_some() { CatalogAvailability::Available } else { CatalogAvailability::UnsupportedArchitecture }
            } else if canonical.name == "NexoraGrab" && binary_release_download(&canonical).is_none() {
                CatalogAvailability::UnsupportedArchitecture
            } else {
                CatalogAvailability::Available
            }
        }
        other => other,
    }
}

fn catalog_install_enabled(app: &AppEntry) -> bool {
    if catalog_availability(app) != CatalogAvailability::Available { return false; }
    if system_package(app).is_some() { return true; }
    if flatpak_ref(app).is_some() { return external_flatpak_id(app).is_some(); }
    if app.repo.starts_with("flatpak://") { return flatpak_download(app).is_some(); }
    if binary_release_download(app).is_some() { return true; }
    source_branch(app).is_some() && !app.binary.trim().is_empty()
}
fn catalog_launch_enabled(app: &AppEntry) -> bool { catalog_availability(app) == CatalogAvailability::Available }

fn catalog_status_label(app: &AppEntry, installed: bool) -> &'static str {
    if is_archived_catalog_app(app) { return "Прежняя карточка"; }
    match catalog_availability(app) {
        CatalogAvailability::Planned => "Планируется",
        CatalogAvailability::InDevelopment => "В разработке",
        CatalogAvailability::BrokenUpstream => "Сборка ветки сломана",
        CatalogAvailability::SourceUnverified if installed => "Установлено",
        CatalogAvailability::SourceUnverified => "Источник не проверен",
        CatalogAvailability::UnsupportedArchitecture if installed => "Установлено",
        CatalogAvailability::UnsupportedArchitecture => "Недоступно для этой архитектуры",
        CatalogAvailability::Available if installed => "Установлено",
        CatalogAvailability::Available => "Доступно",
    }
}

fn archived_repo_target(name: &str) -> Option<&'static str> {
    match name {
        "NexoraRec" => Some("NexoraAssets"),
        "NexoraFX" => Some("NexoraAudio"),
        "NexoraPlay" => Some("NexoraColor"),
        "NexoraShot" => Some("NexoraVoice"),
        "NexoraConvert" => Some("NexoraFonts"),
        _ => None,
    }
}

fn catalog_block_reason(app: &AppEntry) -> String {
    if is_archived_catalog_app(app) {
        if let Some(target) = archived_repo_target(&app.name) {
            return format!("Прежняя запись из ваших настроек сохранена. Репозиторий {} переименован на GitHub в loukiz123-maker/{target} (тот же GitHub ID), а старый код удалён из main коммитом «Start {target} as a new project». Запись не ставится и не удаляется из списка.", app.name);
        }
        return "Прежняя запись из старых настроек сохранена; установка и запуск заблокированы.".into();
    }
    match catalog_availability(app) {
        CatalogAvailability::Available => String::new(),
        CatalogAvailability::Planned => match app.name.as_str() {
            "NexoraBrowser" => "Планируемый standalone Gecko-браузер (основа — Firefox ESR). Рабочей программы ещё нет: репозитория NexoraBrowser на GitHub нет, а подготовка исходников в ветке arena/aa7eac35-nexorarec репозитория NexoraAssets прямо помечена как «работающего NexoraBrowser ещё нет».".into(),
            "NexoraColor" => "Будущее назначение NexoraColor ещё не решено. Репозиторий loukiz123-maker/NexoraColor существует (бывший NexoraPlay), но в его main лежит только README-заглушка «В разработке». Карточка сохранена как планируемая.".into(),
            _ => "Планируемое приложение; установка и запуск отключены до появления проверенной версии.".into(),
        },
        CatalogAvailability::InDevelopment => match app.name.as_str() {
            "NexoraMusic" => "Репозиторий loukiz123-maker/NexoraMusic подтверждён, но в ветке main лежит только README.md (коммит 0fa4a1d). Плеер на GTK4/GStreamer (бинарник nexoramusic, не nexora-music) находится в ветке arena/11d7579d-nexoramusic; её README сам требует ручной проверки на CachyOS и говорит об отсутствии эквалайзера. До слияния в main сборка не предлагается.".into(),
            "NexoraAudio" => "Назначение — редактирование существующих аудиофайлов. Репозиторий loukiz123-maker/NexoraAudio подтверждён (бывший NexoraFX), но в main только README «В разработке» (коммит 705ac776). Неразрушающий редактор (пакет/бинарник nexora-audio) готовится в открытом PR #2 (ветка arena/e2a60363-nexorafx, CI проходил); до слияния в main установка закрыта.".into(),
            "NexoraFonts" => "Назначение — изучение шрифтов. Репозиторий loukiz123-maker/NexoraFonts подтверждён (бывший NexoraConvert), но в main только заглушка README (коммит a780c6a). Просмотр шрифтов (бинарник nexorafonts) находится в открытом PR #1 (ветка arena/9ba3c3ff-nexoraconvert, CI проходил), лицензия в репозитории не указана. До слияния в main установка закрыта.".into(),
            _ => "Код приложения пока находится в разработке и не влит в основную ветку; установка закрыта.".into(),
        },
        CatalogAvailability::BrokenUpstream => match app.name.as_str() {
            "RUSTSTUDIO-IDE" => format!("Репозиторий, ветка {RUSTSTUDIO_BRANCH} и бинарник {RUSTSTUDIO_BINARY} подтверждены, но код ветки сейчас не компилируется. В коммите {broken} rustc выдаёт 4 ошибки: E0062 (повторное поле build_profile), две E0599 (нет методов on_hover_text и clicked у InnerResponse) и E0061 (2 аргумента вместо 1). Проверено по CI самого RUSTSTUDIO-IDE (runs 50742492968 и 50742486558); код 101 — просто код выхода Cargo при ошибках rustc. Последний проверенно прошедший build+test+release коммит этой ветки — {verified} (run 50732319290). Nexora не откатывает ветку молча.", broken = RUSTSTUDIO_BROKEN_COMMIT, verified = RUSTSTUDIO_VERIFIED_COMMIT),
            _ => "Сборка исходников верхнего коммита ветки сейчас сломана в upstream; установка заблокирована до исправления.".into(),
        },
        CatalogAvailability::UnsupportedArchitecture => "Для архитектуры этой системы нет проверенного пакета официального источника (для NexoraGrab v0.2.0 upstream публикует только x86_64).".into(),
        CatalogAvailability::SourceUnverified => {
            if canonical_catalog_entry(app).is_some() {
                "Сохранённый репозиторий или имя исполняемого файла в настройках отличаются от проверенной записи каталога. Автоматическая установка из изменённых источников не выполняется; исходный адрес из каталога можно увидеть в README.".into()
            } else {
                "Эта карточка добавлена вручную или осталась из старых настроек и не входит в список проверенных источников. Клонирование, сборка и запуск из непроверенных адресов отключены.".into()
            }
        }
    }
}

fn catalog_source_kind_label(app: &AppEntry) -> &'static str {
    if system_package(app).is_some() { return "Пакет дистрибутива"; }
    if flatpak_ref(app).is_some() { return "Flathub (официальный)"; }
    if app.repo.starts_with("flatpak://") { return "Flatpak релиз · SHA-256"; }
    if app.name == "NexoraGrab" && same_source_repo(&app.repo, GRAB_REPO) { return "GitHub Release v0.2.0 · SHA-256"; }
    if is_archived_catalog_app(app) { return "Переименованный репозиторий"; }
    if source_branch(app).is_some() { return "Сборка из main (GitHub)"; }
    match catalog_availability(app) {
        CatalogAvailability::InDevelopment => "Источник известен · в разработке",
        CatalogAvailability::BrokenUpstream => "Источник проверен · ошибка сборки",
        CatalogAvailability::Planned => "Планируется · без установки",
        _ => "Источник не подтверждён",
    }
}

fn official_source_url(app: &AppEntry) -> Option<&'static str> {
    if let Some(target) = archived_repo_target(&app.name).filter(|_| is_archived_catalog_app(app)) {
        return match target {
            "NexoraAssets" => Some("https://github.com/loukiz123-maker/NexoraAssets"),
            "NexoraAudio" => Some("https://github.com/loukiz123-maker/NexoraAudio"),
            "NexoraColor" => Some("https://github.com/loukiz123-maker/NexoraColor"),
            "NexoraVoice" => Some("https://github.com/loukiz123-maker/NexoraVoice"),
            "NexoraFonts" => Some("https://github.com/loukiz123-maker/NexoraFonts"),
            _ => None,
        };
    }
    match app.name.as_str() {
        "OBS Studio" => Some("https://obsproject.com/download"),
        "VLC" => Some("https://www.videolan.org/vlc/"),
        "WordCraft" => Some("https://github.com/storytold/wordcraft"),
        "PdfCraft" => Some("https://github.com/storytold/pdfcraft"),
        "GridCraft" => Some("https://github.com/storytold/gridcraft"),
        "DeckCraft" => Some("https://github.com/storytold/deckcraft"),
        "EasyEffects" => Some("https://github.com/wwmm/easyeffects"),
        "NexoraStudio" => Some("https://github.com/loukiz123-maker/NexoraStudio"),
        "NexoraMusic" => Some("https://github.com/loukiz123-maker/NexoraMusic"),
        "NexoraGrab" => Some("https://github.com/loukiz123-maker/NexoraGrab"),
        "RUSTSTUDIO-IDE" => Some("https://github.com/loukiz123-maker/RUSTSTUDIO-IDE"),
        "NexoraAudio" => Some("https://github.com/loukiz123-maker/NexoraAudio"),
        "NexoraFonts" => Some("https://github.com/loukiz123-maker/NexoraFonts"),
        "NexoraVoice" => Some("https://github.com/loukiz123-maker/NexoraVoice"),
        "NexoraColor" => Some("https://github.com/loukiz123-maker/NexoraColor"),
        _ => None,
    }
}

fn official_install_guide(app: &AppEntry) -> Option<&'static str> {
    if flatpak_download(app).is_some() {
        return match app.name.as_str() {
            "WordCraft" => Some("https://github.com/storytold/wordcraft/releases/tag/v0.21.0"),
            "PdfCraft" => Some("https://github.com/storytold/pdfcraft/releases/tag/v0.23.2"),
            "GridCraft" => Some("https://github.com/storytold/gridcraft/releases/tag/v0.20.0"),
            "DeckCraft" => Some("https://github.com/storytold/deckcraft/releases/tag/v0.20.0"),
            _ => None,
        };
    }
    match app.name.as_str() {
        "OBS Studio" => Some("https://flathub.org/apps/com.obsproject.Studio"),
        "EasyEffects" => Some("https://flathub.org/apps/com.github.wwmm.easyeffects"),
        "NexoraGrab" if same_source_repo(&app.repo, GRAB_REPO) => Some("https://github.com/loukiz123-maker/NexoraGrab/releases/tag/v0.2.0"),
        "RUSTSTUDIO-IDE" => Some("https://github.com/loukiz123-maker/RUSTSTUDIO-IDE/actions/runs/50742492968"),
        _ => None,
    }
}

fn official_license(app: &AppEntry) -> Option<&'static str> {
    match app.name.as_str() {
        "OBS Studio" => Some("GPL-2.0"),
        "VLC" => Some("GPL-2.0"),
        "WordCraft" | "PdfCraft" | "GridCraft" | "DeckCraft" => Some("MIT OR Apache-2.0"),
        "EasyEffects" => Some("GPL-3.0"),
        _ => None,
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    auto_check_seconds: u64,
    auto_check_updates: bool,
    last_update_check: Option<u64>,
    native_cpu: bool,
    apps: Vec<AppEntry>,
}
fn bundled_catalog_entries() -> &'static [AppEntry] {
    static CATALOG: OnceLock<Vec<AppEntry>> = OnceLock::new();
    CATALOG.get_or_init(|| serde_json::from_str(include_str!("../catalog/apps.json"))
        .expect("catalog/apps.json must contain valid app entries"))
}
fn bundled_catalog_apps() -> Vec<AppEntry> { bundled_catalog_entries().to_vec() }
impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_check_seconds: 900,
            auto_check_updates: true,
            last_update_check: None,
            native_cpu: true,
            apps: bundled_catalog_apps(),
        }
    }
}

#[derive(Clone, Default)]
struct UpdateCheckUi {
    running: bool,
    completed: usize,
    total: usize,
    current: String,
}

#[derive(Clone, Default)]
struct SizeMeasure {
    bytes: Option<u64>,
    reason: Option<String>,
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum DependencyStatus {
    Available,
    Missing,
    Unknown,
}

#[derive(Clone)]
struct RuntimeDependency {
    library: String,
    component: String,
    purpose: String,
    status: DependencyStatus,
    package: Option<String>,
}

#[derive(Clone)]
struct SystemPackageInfo {
    name: String,
    installed: bool,
    checked: bool,
    installed_size: Option<String>,
}

#[derive(Clone, Default)]
struct DependencyInspection {
    components: Vec<RuntimeDependency>,
    packages: Vec<SystemPackageInfo>,
    note: Option<String>,
}

#[derive(Clone)]
struct AppInfo {
    app: AppEntry,
    executable: SizeMeasure,
    installed_files: SizeMeasure,
    source_files: SizeMeasure,
    git_metadata: SizeMeasure,
    build_output: SizeMeasure,
    dependencies: DependencyInspection,
}

#[derive(Clone, Default)]
struct AppState {
    installed: bool,
    update: bool,
    update_checking: bool,
    update_error: Option<String>,
    busy: bool,
    progress: f32,
    status: String,
    error: bool,
    last_commit: String,
}

#[derive(Clone)]
struct AppPaths {
    root: PathBuf,
    apps: PathBuf,
    bin: PathBuf,
    projects: PathBuf,
    media: PathBuf,
    config: PathBuf,
    logs: PathBuf,
}
impl AppPaths {
    fn new() -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let root = dirs::data_local_dir().unwrap_or_else(|| home.join(".local/share")).join("nexora");
        Self {
            apps: root.join("Apps"), bin: root.join("Bin"), projects: root.join("Projects"), media: root.join("Media"),
            config: root.join("Config"), logs: root.join("Logs"), root,
        }
    }
    fn ensure(&self) {
        // Non-destructive: create only Nexora's own directories. Legacy folders such as ~/Nexora,
        // ~/NexoraApps, ~/KadrixStudio and ~/NexoraStudio are never moved, renamed or symlinked.
        for dir in [&self.apps, &self.bin, &self.projects, &self.media, &self.config, &self.logs] { let _ = fs::create_dir_all(dir); }
        let _ = fs::create_dir_all(self.media.join("Recordings"));
        let _ = fs::create_dir_all(self.media.join("Audio"));
    }
    fn app(&self, entry: &AppEntry) -> PathBuf { self.apps.join(safe_folder(&entry.name)) }
    fn project(&self, entry: &AppEntry) -> PathBuf { self.projects.join(safe_folder(&entry.name)) }
    fn binary(&self, entry: &AppEntry) -> PathBuf { self.bin.join(&entry.binary) }
    fn launch_binary(&self, entry: &AppEntry) -> PathBuf {
        if entry.binary.trim().is_empty() { return self.bin.join(".unassigned-binary"); }
        if system_package(entry).is_some() { return PathBuf::from("/usr/bin").join(&entry.binary); }
        if entry.name == "OBS Studio" && is_executable_file(Path::new("/usr/bin/obs")) { return PathBuf::from("/usr/bin/obs"); }
        let preferred = self.binary(entry);
        if is_executable_file(&preferred) { return preferred; }
        let local_bin = dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".local/bin").join(&entry.binary);
        if is_executable_file(&local_bin) { return local_bin; }
        if entry.name != "NexoraStudio" { return preferred; }
        for alias in [self.bin.join("kadrix-studio"), dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".local/bin/kadrix-studio")] {
            if is_executable_file(&alias) { return alias; }
        }
        let source = self.app(entry);
        for name in ["nexora-studio", "kadrix-studio"] {
            let candidate = source.join("target/release").join(name);
            if is_executable_file(&candidate) { return candidate; }
        }
        preferred
    }
}

#[derive(Default)]
struct OperationRegistry {
    active: Mutex<HashMap<String, Arc<AtomicBool>>>,
}
impl OperationRegistry {
    fn begin(&self, app: &str) -> Option<Arc<AtomicBool>> {
        let mut active = self.active.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
        if active.contains_key(app) { return None; }
        let cancellation = Arc::new(AtomicBool::new(false));
        active.insert(app.to_string(), cancellation.clone());
        Some(cancellation)
    }
    fn token(&self, app: &str) -> Option<Arc<AtomicBool>> {
        self.active.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).get(app).cloned()
    }
    fn cancel(&self, app: &str) -> bool {
        self.token(app).is_some_and(|token| { token.store(true, Ordering::Release); true })
    }
    fn finish(&self, app: &str) {
        self.active.lock().unwrap_or_else(|poisoned| poisoned.into_inner()).remove(app);
    }
}
static NEVER_CANCELLED: AtomicBool = AtomicBool::new(false);
struct CancelSignal<'a> {
    shutdown: &'a AtomicBool,
    operation: Option<Arc<AtomicBool>>,
}
impl CancelSignal<'_> {
    fn is_cancelled(&self) -> bool {
        self.shutdown.load(Ordering::Acquire) || self.operation.as_ref().is_some_and(|token| token.load(Ordering::Acquire))
    }
    fn reason(&self) -> &'static str {
        if self.shutdown.load(Ordering::Acquire) { "Операция остановлена при закрытии Nexora" }
        else { "Операция отменена пользователем; установленная версия не изменена" }
    }
}
enum Job {
    Scan,
    SaveSettings(Settings),
    CheckUpdates,
    CheckUpdate(AppEntry),
    InspectApp(AppEntry),
    Install(AppEntry),
    Update(AppEntry),
    Build(AppEntry),
    CleanBuild(AppEntry),
    Remove(AppEntry),
    Launch(AppEntry),
    LaunchFile(AppEntry, PathBuf),
    OpenPath(PathBuf),
    PlanPackage(String, String),
    InstallPackage(PackageInstallConfirmation),
    ScanWorkspace,
    CheckSystem,
    OpenApp(AppEntry),
    OpenProject(AppEntry),
    Shortcut(AppEntry),
    SelfUpdate,
}
impl Job {
    fn operation_app_name(&self) -> Option<&str> {
        match self {
            Job::Install(app) | Job::Update(app) | Job::Build(app) | Job::CleanBuild(app) | Job::Remove(app) => Some(&app.name),
            _ => None,
        }
    }
}
enum Event {
    Scanned(HashMap<String, AppState>),
    UpdateCheckStarted { apps: Vec<String>, total: usize },
    UpdateCheckProgress { app: String, completed: usize, total: usize },
    UpdateCheckResult { app: String, update: Option<bool>, error: Option<String> },
    UpdateCheckFinished { timestamp: u64, checked: usize, total: usize, errors: usize },
    AppInfoReady(AppInfo),
    Log(String, String),
    Progress(String, f32, String),
    Finished(String, bool, String),
    SelfUpdateChecked(bool),
    SelfUpdateCheckCompleted,
    SelfUpdateCompleted(bool),
    WorkspaceScanned(Vec<WorkspaceItem>),
    SystemChecked(SystemInfo),
    PackageFinished(String, bool, String),
    PackagePlanReady(String, Result<PackageInstallConfirmation, String>),
    Notice(String),
}

fn safe_folder(name: &str) -> String {
    let mut slug = String::with_capacity(name.len());
    let mut last_was_separator = false;
    for character in name.chars() {
        if character.is_alphanumeric() || character == '-' || character == '_' {
            slug.push(character);
            last_was_separator = false;
        } else if !last_was_separator {
            slug.push('-');
            last_was_separator = true;
        }
    }
    let slug = slug.trim_matches('-').to_string();
    if !slug.is_empty() { return slug; }
    if name.is_empty() { return "app-unnamed".into(); }
    let encoded = name.as_bytes().iter().map(|byte| format!("{byte:02x}")).collect::<String>();
    format!("app-{encoded}")
}
fn apps_config(paths: &AppPaths) -> PathBuf { paths.config.join("apps.json") }
fn preferences_config(paths: &AppPaths) -> PathBuf { paths.config.join("settings.json") }
#[derive(Deserialize)]
struct LegacySettings { apps: Option<Vec<AppEntry>> }
fn legacy_config_file(name: &str) -> Option<PathBuf> {
    dirs::home_dir().map(|home| home.join("Nexora").join("Config").join(name))
}
fn read_saved_apps_text(data: &str) -> Option<Vec<AppEntry>> {
    if let Ok(apps) = serde_json::from_str::<Vec<AppEntry>>(data) { Some(apps) }
    else { serde_json::from_str::<LegacySettings>(data).ok().and_then(|old| old.apps) }
}
fn is_known_previous_binary(name: &str, value: &str) -> bool {
    value.is_empty() || matches!((name, value),
        ("NexoraStudio", "nexora-studio") | ("NexoraStudio", "kadrix-studio")
        | ("NexoraMusic", "nexora-music") | ("NexoraMusic", "nexoramusic")
        | ("NexoraGrab", "nexora-grab") | ("NexoraGrab", "nexoragrab")
        | ("NexoraAudio", "nexora-audio") | ("NexoraFonts", "nexorafonts"))
}
fn migrate_saved_apps(apps: Vec<AppEntry>) -> Vec<AppEntry> {
    let built_ins = Settings::default().apps;
    let mut result: Vec<AppEntry> = Vec::new();
    for mut app in apps {
        if app.name == "OBS Studio" && app.repo == "pacman://obs-studio" {
            app.repo = "flatpakref://com.obsproject.Studio".into();
            app.binary = "obs".into();
        }
        if app.name == "VLC" && app.repo == "pacman://vlc" { app.repo = "system://vlc".into(); }
        if same_source_repo(&app.repo, RUSTSTUDIO_REPO) {
            app.name = "RUSTSTUDIO-IDE".into();
            app.repo = RUSTSTUDIO_REPO.into();
            app.binary = RUSTSTUDIO_BINARY.into();
        }

        let official_studio_url = same_source_repo(&app.repo, STUDIO_REPO)
            || same_source_repo(&app.repo, "https://github.com/loukiz123-maker/KadrixStudio.git");
        let mut merged_studio_duplicate = false;
        if official_studio_url && matches!(app.name.as_str(), "KadrixStudio" | "KadrixStudio-Pro" | "NexoraStudio") {
            app.name = "NexoraStudio".into();
            app.repo = STUDIO_REPO.into();
            if app.binary.is_empty() || app.binary == "nexora-studio" { app.binary = "kadrix-studio".into(); }
        }

        if let Some(canonical) = built_ins.iter().find(|b| b.name == app.name) {
            let repo_matches = if canonical.repo.is_empty() { app.repo.trim().is_empty() } else { same_source_repo(&app.repo, &canonical.repo) };
            let binary_ok = app.binary == canonical.binary || is_known_previous_binary(&app.name, &app.binary);
            if repo_matches && binary_ok {
                // Upgrade known previous catalog defaults to current verified repo/binary values.
                // Custom URLs or custom binary names are deliberately left untouched and stay SourceUnverified.
                app.repo = canonical.repo.clone();
                app.binary = canonical.binary.clone();
            }
            app.availability = canonical.availability;
        }

        if app.name == "NexoraStudio" && official_studio_url && result.iter().any(|e| e.name == "NexoraStudio") {
            merged_studio_duplicate = true;
        }
        if !merged_studio_duplicate { result.push(app); }
    }
    for built_in in built_ins {
        if !result.iter().any(|app| app.name == built_in.name) {
            result.push(built_in);
        }
    }
    result
}
fn load_settings(paths: &AppPaths) -> Settings {
    let mut settings = Settings::default();
    let prefs_data = [Some(preferences_config(paths)), legacy_config_file("settings.json")]
        .into_iter().flatten().find_map(|path| fs::read_to_string(path).ok());
    if let Some(data) = prefs_data {
        if let Ok(saved) = serde_json::from_str::<Settings>(&data) {
            settings.auto_check_seconds = saved.auto_check_seconds.clamp(300, 3600);
            settings.auto_check_updates = saved.auto_check_updates;
            settings.last_update_check = saved.last_update_check;
            settings.native_cpu = saved.native_cpu;
        }
    }
    let app_candidates = [
        Some(apps_config(paths)),
        legacy_config_file("apps.json"),
        dirs::config_dir().map(|dir| dir.join("nexora/apps.json")),
    ];
    let saved_apps = app_candidates.into_iter().flatten().find_map(|path| fs::read_to_string(path).ok()).and_then(|data| read_saved_apps_text(&data));
    if let Some(apps) = saved_apps { settings.apps = migrate_saved_apps(apps); }
    settings
}
fn save_settings(settings: &Settings, paths: &AppPaths) {
    let _ = fs::create_dir_all(&paths.config);
    if let Ok(data) = serde_json::to_string_pretty(&settings.apps) { let _ = fs::write(apps_config(paths), data); }
    #[derive(Serialize)]
    struct Preferences { auto_check_seconds: u64, auto_check_updates: bool, last_update_check: Option<u64>, native_cpu: bool }
    let prefs = Preferences { auto_check_seconds: settings.auto_check_seconds, auto_check_updates: settings.auto_check_updates, last_update_check: settings.last_update_check, native_cpu: settings.native_cpu };
    if let Ok(data) = serde_json::to_string_pretty(&prefs) { let _ = fs::write(preferences_config(paths), data); }
}
fn spawn_reaped(mut command: Command) -> std::io::Result<()> {
    let mut child = command.spawn()?;
    thread::spawn(move || { let _ = child.wait(); });
    Ok(())
}
fn run_cmd(program: &str, args: &[&str], cwd: Option<&Path>) -> Result<String, String> {
    let mut cmd = Command::new(program);
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    if program == "git" {
        cmd.env("GIT_TERMINAL_PROMPT", "0").env("GIT_HTTP_LOW_SPEED_LIMIT", "1000").env("GIT_HTTP_LOW_SPEED_TIME", "30");
    }
    if let Some(dir) = cwd { cmd.current_dir(dir); }
    let output = cmd.output().map_err(|e| format!("Не удалось запустить процесс: {e}"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    if output.status.success() { Ok(text) } else { Err(text) }
}
fn redact_git_credentials(line: &str) -> String {
    let mut safe = line.to_string();
    if let Some(scheme_end) = safe.find("://") {
        let authority_start = scheme_end + 3;
        let authority_end = safe[authority_start..].find(|character: char| character.is_whitespace() || matches!(character, '/' | '\'' | '"'))
            .map(|offset| authority_start + offset).unwrap_or(safe.len());
        if let Some(credentials_end) = safe[authority_start..authority_end].rfind('@') {
            safe.replace_range(authority_start..authority_start + credentials_end, "[данные скрыты]");
        }
    }
    safe
}
fn explain_git_fetch_error(detail: &str, code: i32) -> String {
    let lower = detail.to_lowercase();
    if ["could not resolve host", "could not resolve proxy", "failed to connect", "network is unreachable", "connection timed out", "operation timed out"].iter().any(|needle| lower.contains(*needle)) {
        return "Нет соединения с GitHub. Проверьте интернет и повторите проверку.".into();
    }
    if ["authentication failed", "could not read username", "repository not found", "permission denied", "access denied", "http 401", "http 403", "error: 401", "error: 403", "error: 404", "404 not found"].iter().any(|needle| lower.contains(*needle)) {
        return "GitHub не предоставил доступ: проверьте URL репозитория, авторизацию и права на приватный репозиторий.".into();
    }
    let summary = detail.lines().map(str::trim).filter(|line| !line.is_empty()).take(2).map(redact_git_credentials).collect::<Vec<_>>().join(" · ");
    if summary.is_empty() { format!("git fetch завершился с кодом {code}; проверьте подключение к GitHub и доступ к репозиторию.") }
    else { format!("git fetch завершился с кодом {code}: {summary}") }
}
fn fetch_all_branches(path: &Path, cancel: &CancelSignal<'_>) -> Result<(), String> {
    if cancel.is_cancelled() { return Err(cancel.reason().into()); }
    let mut command = Command::new("git");
    command.args(["fetch", "--no-tags", "origin", "+refs/heads/*:refs/remotes/origin/*", "--prune"])
        .current_dir(path).env("GIT_TERMINAL_PROMPT", "0")
        .env("GIT_HTTP_LOW_SPEED_LIMIT", "1000").env("GIT_HTTP_LOW_SPEED_TIME", "30")
        .stdout(Stdio::null()).stderr(Stdio::piped());
    #[cfg(unix)] {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    let mut child = command.spawn().map_err(|error| format!("Не удалось запустить git fetch: {error}"))?;
    let stderr = child.stderr.take().ok_or_else(|| "Не удалось прочитать ответ git fetch".to_string())?;
    let stderr_reader = thread::spawn(move || {
        let mut stderr = stderr;
        let mut bytes = Vec::new();
        let mut buffer = [0u8; 4096];
        loop {
            match stderr.read(&mut buffer) {
                Ok(0) | Err(_) => break,
                Ok(count) => {
                    let remaining = (64 * 1024usize).saturating_sub(bytes.len());
                    bytes.extend_from_slice(&buffer[..count.min(remaining)]);
                }
            }
        }
        String::from_utf8_lossy(&bytes).into_owned()
    });
    let started = std::time::Instant::now();
    loop {
        if cancel.is_cancelled() || started.elapsed() >= Duration::from_secs(90) {
            terminate_child_tree(&mut child);
            let _ = child.wait();
            let detail = stderr_reader.join().unwrap_or_default();
            return Err(if cancel.is_cancelled() { cancel.reason().into() }
                else if detail.trim().is_empty() { "GitHub не ответил за 90 секунд. Проверьте интернет и доступ к репозиторию.".into() }
                else { explain_git_fetch_error(&detail, -1) });
        }
        match child.try_wait() {
            Ok(Some(status)) => {
                let detail = stderr_reader.join().unwrap_or_default();
                if status.success() { return Ok(()); }
                return Err(explain_git_fetch_error(&detail, status.code().unwrap_or(-1)));
            }
            Ok(None) => thread::sleep(Duration::from_millis(100)),
            Err(error) => { terminate_child_tree(&mut child); let _ = child.wait(); let _ = stderr_reader.join(); return Err(format!("Не удалось дождаться git fetch: {error}")); }
        }
    }
}
fn remote_has_cargo_manifest(path: &Path, remote_ref: &str) -> bool {
    let tree_path = format!("{remote_ref}:Cargo.toml");
    Command::new("git").arg("cat-file").arg("-e").arg(tree_path).current_dir(path)
        .stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success())
}
fn tracked_remote_cargo_branch(path: &Path, pinned: Option<&str>) -> Option<(String, String)> {
    if let Some(branch) = pinned {
        let remote_ref = format!("origin/{branch}");
        if !remote_has_cargo_manifest(path, &remote_ref) { return None; }
        let revision = run_cmd("git", &["rev-parse", remote_ref.as_str()], Some(path)).ok()?;
        return Some((remote_ref, revision.trim().to_string()));
    }
    let branch = run_cmd("git", &["branch", "--show-current"], Some(path)).ok()?;
    let branch = branch.trim();
    if branch.is_empty() { return None; }
    let local_ref = format!("refs/heads/{branch}");
    let upstream = run_cmd("git", &["for-each-ref", "--format=%(upstream:short)", local_ref.as_str()], Some(path)).ok()?;
    let remote_ref = upstream.trim();
    if !remote_ref.starts_with("origin/") || !remote_has_cargo_manifest(path, remote_ref) { return None; }
    let revision = run_cmd("git", &["rev-parse", remote_ref], Some(path)).ok()?;
    Some((remote_ref.to_string(), revision.trim().to_string()))
}
fn remote_is_fast_forward_ahead(path: &Path, local_revision: &str, remote_ref: &str, remote_revision: &str) -> bool {
    if local_revision.trim() == remote_revision.trim() { return false; }
    Command::new("git").args(["merge-base", "--is-ancestor", local_revision.trim(), remote_ref])
        .current_dir(path).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success())
}
fn latest_remote_cargo_branch(path: &Path, pinned: Option<&str>) -> Result<(String, String), String> {
    if let Some(branch) = pinned {
        let remote_ref = format!("origin/{branch}");
        if !remote_has_cargo_manifest(path, &remote_ref) { return Err(format!("В проверенной ветке {branch} не найден Cargo.toml")); }
        let revision = run_cmd("git", &["rev-parse", remote_ref.as_str()], Some(path))?;
        return Ok((remote_ref, revision.trim().to_string()));
    }
    if let Some(tracked) = tracked_remote_cargo_branch(path, None) { return Ok(tracked); }
    let default_ref = run_cmd("git", &["symbolic-ref", "--quiet", "--short", "refs/remotes/origin/HEAD"], Some(path)).ok()
        .map(|value| value.trim().to_string()).filter(|value| value.starts_with("origin/"));
    if let Some(remote_ref) = default_ref.as_deref().filter(|remote_ref| remote_has_cargo_manifest(path, remote_ref)) {
        let revision = run_cmd("git", &["rev-parse", remote_ref], Some(path))?;
        return Ok((remote_ref.to_string(), revision.trim().to_string()));
    }
    let refs = run_cmd("git", &["branch", "-r"], Some(path))?;
    let cargo_branches = refs.lines().map(str::trim)
        .filter(|name| !name.is_empty() && *name != "origin/HEAD" && !name.contains(" -> "))
        .filter(|name| remote_has_cargo_manifest(path, name)).collect::<Vec<_>>();
    if cargo_branches.is_empty() { return Err("В текущей и основной ветках origin не найден Cargo.toml; автоматический выбор другой ветки отменён".into()); }
    Err(format!("Не удалось определить ветку приложения автоматически. Ветки с Cargo.toml: {}. Выберите и настройте нужную ветку вручную; Nexora не переключала исходники.", cargo_branches.join(", ")))
}
fn checkout_latest_cargo_branch(path: &Path, cancel: &CancelSignal<'_>, allow_managed_branch: bool, pinned: Option<&str>) -> Result<(String, String), String> {
    fetch_all_branches(path, cancel)?;
    if cancel.is_cancelled() { return Err(cancel.reason().into()); }
    let (remote_ref, _) = latest_remote_cargo_branch(path, pinned)?;
    let dirty = run_cmd("git", &["status", "--porcelain", "--untracked-files=no"], Some(path))?;
    if !dirty.trim().is_empty() { return Err("Есть изменённые отслеживаемые файлы; безопасное обновление отменено".into()); }

    let branch = run_cmd("git", &["branch", "--show-current"], Some(path))?;
    let branch = branch.trim();
    if let Some(pinned_branch) = pinned {
        let expected_remote = format!("origin/{pinned_branch}");
        if remote_ref != expected_remote { return Err(format!("Получена неожиданная ветка {remote_ref}; ожидалась {expected_remote}")); }
        if branch != pinned_branch {
            if !allow_managed_branch { return Err(format!("Исходники находятся в ветке «{branch}»; автоматическое переключение на выбранную ветку запрещено")); }
            let local_ref = format!("refs/heads/{pinned_branch}");
            let exists = Command::new("git").args(["show-ref", "--verify", "--quiet", local_ref.as_str()])
                .current_dir(path).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success());
            if exists { run_cmd("git", &["switch", pinned_branch], Some(path))?; }
            else { run_cmd("git", &["switch", "--create", pinned_branch, remote_ref.as_str()], Some(path))?; }
        }
        run_cmd("git", &["branch", "--set-upstream-to", remote_ref.as_str(), pinned_branch], Some(path))?;
        run_cmd("git", &["merge", "--ff-only", remote_ref.as_str()], Some(path))?;
        let revision = run_cmd("git", &["rev-parse", "HEAD"], Some(path))?;
        return Ok((remote_ref, revision.trim().to_string()));
    }
    if branch.is_empty() {
        if !allow_managed_branch { return Err("Исходники находятся в detached HEAD; безопасное обновление отменено".into()); }
        let managed_ref_exists = Command::new("git").args(["show-ref", "--verify", "--quiet", "refs/heads/nexora-managed"])
            .current_dir(path).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success());
        if managed_ref_exists { return Err("Ветка nexora-managed уже существует; автоматическое переключение не выполнено".into()); }
        run_cmd("git", &["switch", "--create", "nexora-managed", remote_ref.as_str()], Some(path))?;
        run_cmd("git", &["branch", "--set-upstream-to", remote_ref.as_str(), "nexora-managed"], Some(path))?;
    } else {
        let local_ref = format!("refs/heads/{branch}");
        let upstream = run_cmd("git", &["for-each-ref", "--format=%(upstream:short)", local_ref.as_str()], Some(path))?;
        if upstream.trim() != remote_ref {
            if !allow_managed_branch { return Err(format!("Обновление отменено: текущая ветка «{branch}» не отслеживает {remote_ref}; ветки не переключались")); }
            let managed_ref_exists = Command::new("git").args(["show-ref", "--verify", "--quiet", "refs/heads/nexora-managed"])
                .current_dir(path).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success());
            if managed_ref_exists { return Err("Обновление отменено: ветка nexora-managed уже существует, исходники не изменены".into()); }
            run_cmd("git", &["switch", "--create", "nexora-managed", remote_ref.as_str()], Some(path))?;
            run_cmd("git", &["branch", "--set-upstream-to", remote_ref.as_str(), "nexora-managed"], Some(path))?;
        } else {
            run_cmd("git", &["merge", "--ff-only", remote_ref.as_str()], Some(path))?;
        }
    }
    let revision = run_cmd("git", &["rev-parse", "HEAD"], Some(path))?;
    Ok((remote_ref, revision.trim().to_string()))
}
const MAX_LOG_FILE_BYTES: u64 = 2 * 1024 * 1024;
const MAX_LOG_LINE_BYTES: usize = 16 * 1024;
fn send_log_batch(events: &Sender<Event>, paths: &AppPaths, app: &str, lines: Vec<String>) {
    if lines.is_empty() { return; }
    let log = paths.logs.join(safe_folder(app)).join("build.log");
    if let Some(parent) = log.parent() { let _ = fs::create_dir_all(parent); }
    let lines: Vec<String> = lines.into_iter().map(|mut line| {
        if line.len() > MAX_LOG_LINE_BYTES {
            let mut end = MAX_LOG_LINE_BYTES;
            while !line.is_char_boundary(end) { end -= 1; }
            line.truncate(end);
            line.push_str(" … [строка сокращена]");
        }
        line
    }).collect();
    let mut data = lines.join("\n");
    data.push('\n');
    if fs::metadata(&log).map(|meta| meta.len().saturating_add(data.len() as u64) > MAX_LOG_FILE_BYTES).unwrap_or(false) {
        let backup = log.with_extension("log.1");
        let _ = fs::remove_file(&backup);
        if fs::rename(&log, &backup).is_err() { let _ = OpenOptions::new().write(true).truncate(true).open(&log); }
    }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(&log) { let _ = file.write_all(data.as_bytes()); }
    for line in lines { let _ = events.try_send(Event::Log(app.to_string(), line)); }
}
fn send_log(events: &Sender<Event>, paths: &AppPaths, app: &str, line: String) {
    send_log_batch(events, paths, app, vec![line]);
}
fn terminate_child_tree(child: &mut Child) {
    #[cfg(unix)] {
        // Only called for cancellable processes that were started in their own process group (process_group(0)).
        // Package managers are never passed here (they use NEVER_CANCELLED).
        let group = format!("-{}", child.id());
        let terminated = Command::new("kill").args(["-TERM", "--", group.as_str()]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success());
        if !terminated { let _ = child.kill(); }
        for _ in 0..30 {
            if matches!(child.try_wait(), Ok(Some(_))) { return; }
            thread::sleep(Duration::from_millis(100));
        }
        let killed = Command::new("kill").args(["-KILL", "--", group.as_str()]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success());
        if !killed { let _ = child.kill(); }
    }
    #[cfg(not(unix))]
    { let _ = child.kill(); }
}
fn command_display(command: &Command) -> String {
    let mut parts = vec![command.get_program().to_string_lossy().into_owned()];
    for arg in command.get_args() { parts.push(arg.to_string_lossy().into_owned()); }
    parts.join(" ")
}
fn truncate_chars(value: &str, max_chars: usize) -> String {
    if value.chars().count() <= max_chars { return value.to_string(); }
    let mut out: String = value.chars().take(max_chars.saturating_sub(1)).collect();
    out.push('…');
    out
}
fn keep_suffix_chars(value: &str, max_chars: usize) -> String {
    let count = value.chars().count();
    if count <= max_chars { return value.to_string(); }
    let tail: String = value.chars().skip(count - max_chars.saturating_sub(2)).collect();
    format!("…\n{tail}")
}
fn build_process_error_summary(label: &str, code: i32, log_path: &Path, recent: &[String]) -> String {
    let non_empty: Vec<String> = recent.iter()
        .map(|line| line.trim())
        .filter(|line| !line.is_empty())
        .map(|line| truncate_chars(line, 180))
        .collect();
    let tail: Vec<String> = non_empty.iter().rev().take(14).rev().cloned().collect();
    // Compiler failure lines that scrolled out of the small tail are appended at the end of the excerpt.
    let mut missing_errors: Vec<String> = Vec::new();
    for line in non_empty.iter().filter(|l| l.contains("error") || l.contains("FAILED") || l.contains("panicked")) {
        if missing_errors.len() >= 4 { break; }
        if !tail.contains(line) && !missing_errors.contains(line) { missing_errors.push(line.clone()); }
    }
    let mut lines = tail;
    lines.extend(missing_errors);
    let mut excerpt = lines.join("\n");
    // Always keep the END of the excerpt (that is where compiler/test failures are reported), never its noise front.
    if excerpt.chars().count() > 1350 {
        excerpt = keep_suffix_chars(&excerpt, 1350);
    }
    if excerpt.trim().is_empty() { excerpt = "Подробный вывод отсутствует (процесс не написал строк в stdout/stderr).".into(); }
    format!("{label}: процесс завершился с кодом {code}.\nПоследние строки вывода:\n{excerpt}\nПолный журнал: {}", log_path.display())
}
fn stream_command(mut command: Command, app: &str, paths: &AppPaths, events: &Sender<Event>, label: &str, cancel: &CancelSignal<'_>) -> Result<(), String> {
    let cmd_line = command_display(&command);
    if cancel.is_cancelled() { return Err(cancel.reason().into()); }
    #[cfg(unix)] {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| format!("Не удалось запустить «{cmd_line}»: {e}"))?;
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let streams: Vec<Box<dyn Read + Send>> = [stdout.map(|s| Box::new(s) as Box<dyn Read + Send>), stderr.map(|s| Box::new(s) as Box<dyn Read + Send>)].into_iter().flatten().collect();
    let mut readers = Vec::new();
    for stream in streams {
        let sender = tx.clone();
        readers.push(thread::spawn(move || {
            // BufReader keeps whole logical lines intact across arbitrary chunk boundaries.
            let reader = BufReader::new(stream);
            for line in reader.lines() {
                match line {
                    Ok(line) => { let clean = line.trim_end_matches('\r').to_string(); if sender.send(clean).is_err() { break; } }
                    Err(_) => break,
                }
            }
        }));
    }
    drop(tx);
    let log_path = paths.logs.join(safe_folder(app)).join("build.log");
    let mut recent: VecDeque<String> = VecDeque::with_capacity(120);
    let mut pending: Vec<String> = Vec::with_capacity(40);
    let mut chunks = 0usize;
    let mut cancelled = false;
    loop {
        if cancel.is_cancelled() {
            cancelled = true;
            terminate_child_tree(&mut child);
            break;
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(line) => {
                recent.push_back(line.clone());
                if recent.len() > 120 { recent.pop_front(); }
                pending.push(line);
                chunks += 1;
                if pending.len() >= 40 {
                    send_log_batch(events, paths, app, std::mem::take(&mut pending));
                }
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
        while !cancel.is_cancelled() {
            match rx.try_recv() {
                Ok(line) => {
                    recent.push_back(line.clone());
                    if recent.len() > 120 { recent.pop_front(); }
                    pending.push(line);
                    chunks += 1;
                    if pending.len() >= 80 { send_log_batch(events, paths, app, std::mem::take(&mut pending)); }
                }
                Err(_) => break,
            }
        }
        if chunks > 0 {
            let fraction: f32 = (0.18_f32 + chunks as f32 / (chunks as f32 + 24.0_f32) * 0.70_f32).min(0.88_f32);
            let _ = events.try_send(Event::Progress(app.to_string(), fraction, label.to_string()));
        }
    }
    if !pending.is_empty() { send_log_batch(events, paths, app, std::mem::take(&mut pending)); }
    drop(rx);
    for reader in readers { let _ = reader.join(); }
    let status = child.wait().map_err(|e| format!("Не удалось дождаться завершения «{cmd_line}»: {e}"))?;
    if cancelled { return Err(cancel.reason().into()); }
    if status.success() { Ok(()) } else {
        let recent_vec: Vec<String> = recent.into_iter().collect();
        Err(build_process_error_summary(label, status.code().unwrap_or(-1), &log_path, &recent_vec))
    }
}
fn repo_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut candidates: Vec<PathBuf> = exe.ancestors().map(Path::to_path_buf).collect();
    if let Ok(cwd) = std::env::current_dir() { candidates.extend(cwd.ancestors().map(Path::to_path_buf)); }
    candidates.push(PathBuf::from(env!("CARGO_MANIFEST_DIR")));
    candidates.into_iter().find(|path| path.join(".git").exists() && path.join("Cargo.toml").is_file())
}
fn update_repo_root() -> Result<PathBuf, String> {
    if let Some(root) = repo_root() { return Ok(root); }
    let root = dirs::data_local_dir().ok_or_else(|| "Не удалось определить папку данных пользователя".to_string())?
        .join("nexora/source");
    if root.exists() {
        if !root.join(".git").exists() || !root.join("Cargo.toml").is_file() {
            return Err(format!("В папке обновлений {} нет корректного Git-репозитория Nexora; ничего не изменено", root.display()));
        }
        return Ok(root);
    }
    if let Some(parent) = root.parent() { fs::create_dir_all(parent).map_err(|error| format!("Не удалось создать папку обновлений {}: {error}", parent.display()))?; }
    run_cmd("git", &["clone", "--depth", "1", "--branch", "main", "--single-branch", NEXORA_REPO, root.to_string_lossy().as_ref()], None)
        .map_err(|error| format!("Не удалось загрузить исходный код Nexora в {}: {}", root.display(), explain_git_fetch_error(&error, 1)))?;
    if !root.join(".git").exists() || !root.join("Cargo.toml").is_file() {
        return Err("Загруженная копия Nexora не прошла проверку; сборка отменена".into());
    }
    Ok(root)
}
fn update_install_target(current_executable: &Path, source_root: &Path, user_install: &Path) -> Result<PathBuf, String> {
    if user_install.is_file() { return Ok(user_install.to_path_buf()); }
    if current_executable.starts_with(source_root) { return Ok(current_executable.to_path_buf()); }
    Err("Не найден установленный файл ~/.local/bin/nexora, а запущенная копия находится вне исходников. Для AppImage обновление через Git пока не поддерживается; сначала установите Nexora через install-app.sh".into())
}
fn check_nexora_update(shutdown: &AtomicBool) -> Result<(String, bool), String> {
    static CHECK_LOCK: std::sync::Mutex<()> = std::sync::Mutex::new(());
    let _guard = CHECK_LOCK.lock().unwrap_or_else(|poisoned| poisoned.into_inner());
    let root = update_repo_root()?;
    let local = run_cmd("git", &["rev-parse", "HEAD"], Some(&root))?;
    let cancel = CancelSignal { shutdown, operation: None };
    fetch_all_branches(&root, &cancel)?;
    let (remote_ref, remote_revision) = latest_remote_cargo_branch(&root, None)?;
    let update = remote_is_fast_forward_ahead(&root, &local, &remote_ref, &remote_revision);
    Ok((remote_ref, update))
}
fn command_available(program: &str) -> bool {
    Command::new(program).arg("--version").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success())
}
fn available_package_managers() -> Vec<PackageManager> {
    let installed = [
        (PackageManager::Pacman, "pacman"),
        (PackageManager::Apt, "apt-get"),
        (PackageManager::Dnf, "dnf"),
        (PackageManager::Zypper, "zypper"),
    ].into_iter().filter_map(|(manager, command)| command_available(command).then_some(manager)).collect::<Vec<_>>();
    let os = fs::read_to_string("/etc/os-release").unwrap_or_default().to_lowercase();
    let preferred = if os.contains("id=arch") || os.contains("id_like=arch") || os.contains("id=cachyos") { PackageManager::Pacman }
        else if os.contains("id=ubuntu") || os.contains("id=debian") || os.contains("id_like=debian") { PackageManager::Apt }
        else if ["id=fedora", "id=rhel", "id=centos", "id=rocky", "id=alma", "id_like=fedora"].iter().any(|id| os.contains(id)) { PackageManager::Dnf }
        else if os.contains("id=opensuse") || os.contains("id_like=suse") { PackageManager::Zypper }
        else { return installed; };
    let mut ordered = Vec::with_capacity(installed.len());
    if installed.contains(&preferred) { ordered.push(preferred); }
    ordered.extend(installed.into_iter().filter(|manager| *manager != preferred));
    ordered
}
fn system_install_plan(manager: PackageManager, package: &str) -> Result<String, String> {
    let mut command = match manager {
        PackageManager::Pacman => { let mut c = Command::new("pacman"); c.args(["-Sp", "--print-format", "%n %v", package]); c }
        PackageManager::Apt => { let mut c = Command::new("apt-get"); c.args(["-s", "install", "--no-install-recommends", package]); c }
        PackageManager::Dnf => { let mut c = Command::new("dnf"); c.args(["--assumeno", "install", package]); c }
        PackageManager::Zypper => { let mut c = Command::new("zypper"); c.args(["--non-interactive", "install", "--dry-run", package]); c }
    };
    let output = command.output().map_err(|error| format!("Не удалось запросить план {}: {error}", manager.label()))?;
    let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr)).trim().to_string();
    let dry_run_abort = manager == PackageManager::Dnf && text.to_lowercase().contains("operation aborted");
    if !output.status.success() && !dry_run_abort { return Err(format!("{} не смог рассчитать план для {package}: {}", manager.label(), if text.is_empty() { "проверьте подключённые репозитории" } else { text.as_str() })); }
    if text.is_empty() || !text.to_lowercase().contains(&package.to_lowercase()) {
        return Err(format!("{} не вернул проверяемый список изменений для {package}; установка остановлена", manager.label()));
    }
    Ok(text)
}
fn package_is_installed(manager: PackageManager, package: &str) -> bool {
    if manager == PackageManager::Apt {
        return Command::new("dpkg-query").args(["-W", "-f=${Status}", package]).output().is_ok_and(|output| {
            output.status.success() && String::from_utf8_lossy(&output.stdout).trim() == "install ok installed"
        });
    }
    let mut command = match manager {
        PackageManager::Pacman => { let mut c = Command::new("pacman"); c.args(["-Q", package]); c }
        PackageManager::Dnf | PackageManager::Zypper => { let mut c = Command::new("rpm"); c.args(["-q", package]); c }
        PackageManager::Apt => unreachable!(),
    };
    command.stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success())
}
fn package_install_confirmation(package: &str, app_name: &str) -> Result<PackageInstallConfirmation, String> {
    let manager = available_package_managers().into_iter().next()
        .ok_or_else(|| "Не найден поддерживаемый менеджер пакетов (pacman, apt, dnf или zypper)".to_string())?;
    if !command_available("pkexec") { return Err("Не найден pkexec для запроса системных прав. Nexora не запускает пакетный менеджер без видимого подтверждения.".into()); }
    if package_is_installed(manager, package) { return Err(format!("Пакет {package} уже установлен через {}", manager.label())); }
    let plan = system_install_plan(manager, package)?;
    Ok(PackageInstallConfirmation { manager, package: package.into(), app_name: app_name.into(), plan })
}
fn external_app_id_in_scope(app: &AppEntry, user_only: bool) -> Option<String> {
    let expected = external_flatpak_id(app)?;
    let mut command = Command::new("flatpak");
    if user_only { command.arg("--user"); }
    let output = command.args(["list", "--app", "--columns=application"]).output().ok()?;
    if !output.status.success() { return None; }
    String::from_utf8_lossy(&output.stdout).lines().map(str::trim)
        .find(|id| *id == expected).map(str::to_string)
}
fn external_app_id(app: &AppEntry) -> Option<String> { external_app_id_in_scope(app, false) }
fn user_external_app_id(app: &AppEntry) -> Option<String> { external_app_id_in_scope(app, true) }
fn app_is_installed(app: &AppEntry, paths: &AppPaths) -> bool {
    if let Some(package) = system_package(app) {
        return available_package_managers().into_iter().any(|manager| package_is_installed(manager, package));
    }
    if flatpak_ref(app).is_some() {
        return external_app_id(app).is_some() || (app.name == "OBS Studio" && (is_executable_file(Path::new("/usr/bin/obs")) || available_package_managers().into_iter().any(|manager| package_is_installed(manager, "obs-studio"))));
    }
    if app.repo.starts_with("flatpak://") { return external_app_id(app).is_some(); }
    if app.binary.trim().is_empty() { return false; }
    is_executable_file(&paths.binary(app)) || is_executable_file(&dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".local/bin").join(&app.binary))
}
fn ensure_user_flatpak_remote(name: &str, descriptor_url: &str, app: &str, paths: &AppPaths, events: &Sender<Event>, cancel: &CancelSignal<'_>) -> Result<(), String> {
    if !command_available("flatpak") { return Err("Flatpak не установлен. Установите его во вкладке «Система» и повторите попытку.".into()); }
    let list = Command::new("flatpak").args(["remotes", "--user", "--columns=name,url"]).output()
        .map_err(|error| format!("Не удалось проверить пользовательские Flatpak-репозитории: {error}"))?;
    if !list.status.success() { return Err(format!("Не удалось получить список Flatpak-репозиториев: {}", String::from_utf8_lossy(&list.stderr))); }
    let mut existing_url: Option<String> = None;
    for line in String::from_utf8_lossy(&list.stdout).lines() {
        let (remote_name, remote_url) = line.split_once('\t').or_else(|| line.split_once(' ')).unwrap_or((line.trim(), ""));
        if remote_name.trim() == name { existing_url = Some(remote_url.trim().to_string()); break; }
    }
    if let Some(url) = existing_url {
        let trusted = name == "flathub" && (url.starts_with("https://flathub.org/") || url.starts_with("https://dl.flathub.org/"));
        return if trusted { Ok(()) } else { Err(format!("Репозиторий «{name}» уже настроен на другой адрес ({url}); Nexora не заменяет существующие источники автоматически.")) };
    }
    let mut command = Command::new("flatpak");
    command.args(["remote-add", "--user", "--if-not-exists", name, descriptor_url]);
    stream_command(command, app, paths, events, "Настройка официального Flathub…", cancel)
        .map_err(|error| format!("Не удалось добавить репозиторий {name}: {error}"))
}
fn install_flatpak_ref(app: &AppEntry, paths: &AppPaths, events: &Sender<Event>, cancel: &CancelSignal<'_>) -> Result<String, String> {
    if catalog_availability(app) != CatalogAvailability::Available { return Err("Запись не прошла проверку источника каталога; Flatpak не установлен".into()); }
    let app_id = external_flatpak_id(app).ok_or_else(|| "Не настроен официальный Flatpak app ID".to_string())?;
    let _ = events.send(Event::Progress(app.name.clone(), 0.14, "Проверка официального Flathub для пользователя…".into()));
    ensure_user_flatpak_remote("flathub", "https://flathub.org/repo/flathub.flatpakrepo", &app.name, paths, events, cancel)?;
    let _ = events.send(Event::Progress(app.name.clone(), 0.38, format!("Установка официального {} из Flathub…", app.name)));
    let mut install = Command::new("flatpak");
    install.args(["install", "--user", "--assumeyes", "--noninteractive", "flathub", app_id]);
    stream_command(install, &app.name, paths, events, "Установка приложения через Flatpak…", cancel)
        .map_err(|error| format!("Flatpak не установил {}: {error}", app.name))?;
    user_external_app_id(app).map(|id| format!("Установка завершена: {} установлен для пользователя из официального Flathub ({id}); ярлык и значок для меню KDE создаёт сам Flatpak, программа работает независимо от Nexora", app.name))
        .ok_or_else(|| format!("Flatpak завершил установку, но {id_hint} не найден в пользовательском списке приложений", id_hint = app_id))
}
fn download_release_asset(url: &str, file: &Path, app: &str, paths: &AppPaths, events: &Sender<Event>, cancel: &CancelSignal<'_>) -> Result<(), String> {
    let command = if command_available("curl") {
        let mut command = Command::new("curl");
        command.args(["--fail", "--location", "--show-error", "--progress-bar", "--output"]).arg(file).arg(url);
        command
    } else if command_available("wget") {
        let mut command = Command::new("wget");
        command.args(["--progress=dot:giga", "--output-document"]).arg(file).arg(url);
        command
    } else { return Err("Для загрузки официального релиза нужен curl или wget; Nexora не использует сторонние зеркала".into()); };
    stream_command(command, app, paths, events, "Загрузка проверенного официального релиза…", cancel)
        .map_err(|error| format!("Официальный релиз не загружен: {error}"))
}
fn sha256_file(file: &Path) -> Result<String, String> {
    let use_sha256sum = command_available("sha256sum");
    let output = if use_sha256sum { Command::new("sha256sum").arg(file).output() }
    else if command_available("openssl") { Command::new("openssl").args(["dgst", "-sha256"]).arg(file).output() }
    else { return Err("Не найден sha256sum или openssl для проверки SHA-256; файл не будет установлен".into()); };
    let output = output.map_err(|error| format!("Не удалось проверить SHA-256: {error}"))?;
    if !output.status.success() { return Err(format!("Не удалось вычислить SHA-256: {}", String::from_utf8_lossy(&output.stderr))); }
    let stdout = String::from_utf8_lossy(&output.stdout);
    let digest = if use_sha256sum { stdout.split_whitespace().next() } else { stdout.split_whitespace().last() };
    Ok(digest.unwrap_or("").to_string())
}
fn unique_flatpak_cache_path(cache: &Path, app: &AppEntry) -> Result<PathBuf, String> {
    let stem = safe_folder(&app.name).to_lowercase();
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    for attempt in 0..128u32 {
        let path = cache.join(format!("{stem}-{}-{nonce}-{attempt}.flatpak", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&path) {
            Ok(file) => { drop(file); return Ok(path); }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(install_io_error("создать безопасный файл в кэше Flatpak", &path, &error)),
        }
    }
    Err("Не удалось подобрать свободное имя для загрузки Flatpak; существующие файлы не изменены".into())
}
fn install_flatpak_release(app: &AppEntry, paths: &AppPaths, events: &Sender<Event>, cancel: &CancelSignal<'_>) -> Result<String, String> {
    if catalog_availability(app) != CatalogAvailability::Available { return Err("Запись не прошла проверку источника каталога; Flatpak не установлен".into()); }
    let (url, checksum) = flatpak_download(app).ok_or_else(|| "Для архитектуры этой системы не найден проверенный официальный Flatpak-релиз".to_string())?;
    if !url.starts_with("https://github.com/storytold/") || checksum.len() != 64 || !checksum.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Ссылка или SHA-256 официального релиза не прошли встроенную проверку".into());
    }
    ensure_user_flatpak_remote("flathub", "https://flathub.org/repo/flathub.flatpakrepo", &app.name, paths, events, cancel)?;
    let cache = dirs::cache_dir().unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".cache")).join("nexora/official-flatpak");
    fs::create_dir_all(&cache).map_err(|error| format!("Не удалось создать кэш загрузок {}: {error}", cache.display()))?;
    let file = unique_flatpak_cache_path(&cache, app)?;
    let _ = events.send(Event::Progress(app.name.clone(), 0.12, "Загрузка официального Flatpak из GitHub…".into()));
    if let Err(error) = download_release_asset(url, &file, &app.name, paths, events, cancel) { let _ = fs::remove_file(&file); return Err(error); }
    let actual = match sha256_file(&file) {
        Ok(digest) => digest,
        Err(error) => { let _ = fs::remove_file(&file); return Err(error); }
    };
    if !actual.eq_ignore_ascii_case(checksum) { let _ = fs::remove_file(&file); return Err("SHA-256 официального файла не совпал; файл удалён и установка отменена".into()); }

    // Upstream bundle manifests pin runtime: org.freedesktop.Platform, runtime-version: '25.08'.
    // Ensure it exists in user scope from verified Flathub without root before installing the bundle.
    let _ = events.send(Event::Progress(app.name.clone(), 0.5, "Проверка базового окружения Flatpak FreeDesktop 25.08 (Flathub, пользовательский профиль)…".into()));
    let mut runtime = Command::new("flatpak");
    runtime.args(["install", "--user", "--assumeyes", "--noninteractive", "flathub", "org.freedesktop.Platform//25.08"]);
    stream_command(runtime, &app.name, paths, events, "Проверка окружения Flatpak org.freedesktop.Platform 25.08…", cancel)
        .map_err(|error| format!("Не удалось подготовить окружение Flatpak FreeDesktop 25.08 из официального Flathub: {error}; приложение не установлено"))?;

    let _ = events.send(Event::Progress(app.name.clone(), 0.72, "Установка проверенного Flatpak-файла для текущего пользователя…".into()));
    let mut install = Command::new("flatpak");
    install.args(["install", "--user", "--assumeyes", "--noninteractive"]).arg(&file);
    stream_command(install, &app.name, paths, events, "Установка официального Flatpak…", cancel)
        .map_err(|error| format!("Flatpak не установил приложение: {error}"))?;
    user_external_app_id(app).map(|id| format!("Установка завершена: {} установлен для пользователя через Flatpak ({id}) с проверенным SHA-256; ярлык и значок создаёт Flatpak, программа запускается без Nexora", app.name))
        .ok_or_else(|| format!("Flatpak завершился, но приложение {} не найдено в пользовательском списке. Исходный файл оставлен в кэше: {}", app.name, file.display()))
}

fn verify_and_install_binary_file(downloaded: &Path, expected_sha256: &str, target: &Path) -> Result<Vec<String>, String> {
    let actual = sha256_file(downloaded)?;
    if !actual.eq_ignore_ascii_case(expected_sha256) {
        return Err(format!("SHA-256 загруженного файла ({}) не совпадает с проверенным; старая версия не изменена", actual.chars().take(16).collect::<String>()));
    }
    install_executables_atomically(downloaded, &[target.to_path_buf()])
        .map_err(|error| format!("Не удалось атомарно установить проверенный бинарник: {error}"))
}

fn install_binary_release(app: &AppEntry, paths: &AppPaths, events: &Sender<Event>, cancel: &CancelSignal<'_>) -> Result<String, String> {
    if catalog_availability(app) != CatalogAvailability::Available { return Err("Карточка не подтверждена каталогом; установка релиза отменена".into()); }
    let (url, checksum) = binary_release_download(app).ok_or_else(|| "Для этой карточки нет проверенного бинарного релиза для текущей архитектуры".to_string())?;
    if !url.starts_with("https://github.com/loukiz123-maker/NexoraGrab/releases/download/") {
        return Err("URL бинарного релиза не принадлежит проверенному репозиторию".into());
    }
    let cache = paths.root.join("Cache").join("official-binaries");
    fs::create_dir_all(&cache).map_err(|error| format!("Не удалось создать кэш загрузок {}: {error}", cache.display()))?;
    let stem = format!("nexoragrab-{GRAB_RELEASE_TAG}");
    let mut download_file = None;
    for attempt in 0..64u32 {
        let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
        let candidate = cache.join(format!(".{stem}-{}-{nonce}-{attempt}.tmp", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(file_handle) => { drop(file_handle); download_file = Some(candidate); break; }
            Err(_) => continue,
        }
    }
    let file = download_file.ok_or_else(|| "Не удалось подобрать свободное временное имя для загрузки релиза".to_string())?;
    let _ = events.send(Event::Progress(app.name.clone(), 0.1, format!("Загрузка официального релиза NexoraGrab {GRAB_RELEASE_TAG}…")));
    if let Err(error) = download_release_asset(url, &file, &app.name, paths, events, cancel) {
        let _ = fs::remove_file(&file);
        return Err(error);
    }
    let actual = match sha256_file(&file) {
        Ok(digest) => digest,
        Err(error) => { let _ = fs::remove_file(&file); return Err(error); }
    };
    if !actual.eq_ignore_ascii_case(checksum) {
        let _ = fs::remove_file(&file);
        return Err(format!("SHA-256 релиза не совпал (получено {actual}); файл удалён, прежняя версия сохранена"));
    }
    // Check ELF libraries on the staged file before touching any installed copy.
    let inspection = inspect_binary_dependencies(&file);
    let missing: Vec<String> = inspection.components.iter()
        .filter(|d| d.status == DependencyStatus::Missing)
        .map(|d| format!("{} (пакет {})", d.library, d.package.clone().unwrap_or_else(|| "неизвестен".into())))
        .collect();
    if !missing.is_empty() {
        let _ = fs::remove_file(&file);
        return Err(format!("Релиз прошёл проверку SHA-256, но для запуска не хватает системных библиотек: {}. Бинарник не установлен, прежняя версия (если была) сохранена. На CachyOS проверьте пакет gtk4 и повторите", missing.join(", ")));
    }
    verify_and_install_binary_file(&file, checksum, &paths.binary(app)).map_err(|error| {
        let _ = fs::remove_file(&file);
        error
    })?;
    let shortcut_warning = create_shortcut(app, paths).err();
    let _ = fs::remove_file(&file);
    let mut status = if let Some(warning) = shortcut_warning {
        format!("Бинарник {} установлен в {}, но ярлык меню не создан: {warning}", app.name, paths.binary(app).display())
    } else {
        format!("Установка завершена: {} {GRAB_RELEASE_TAG} установлен независимо от Nexora в {}; ярлык в меню KDE работает самостоятельно", app.name, paths.binary(app).display())
    };
    if !command_exists("yt-dlp") || !command_exists("ffmpeg") {
        status.push_str(". Для скачивания и обработки видео/аудио программе нужны системные инструменты: проверьте yt-dlp и ffmpeg (на CachyOS: sudo pacman -S --needed yt-dlp ffmpeg). Hub ничего не удалял и проектов не трогал");
    }
    Ok(status)
}

fn unix_timestamp() -> u64 {
    std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_secs()
}
fn unknown_size(reason: impl Into<String>) -> SizeMeasure { SizeMeasure { bytes: None, reason: Some(reason.into()) } }
fn file_size(path: &Path) -> Result<u64, String> {
    let metadata = fs::metadata(path).map_err(|error| format!("не удалось прочитать {}: {error}", path.display()))?;
    if !metadata.is_file() { return Err(format!("{} не является обычным файлом", path.display())); }
    Ok(metadata.len())
}
fn tree_size(path: &Path) -> Result<u64, String> {
    let root = fs::canonicalize(path).map_err(|error| format!("папка {} недоступна: {error}", path.display()))?;
    if !fs::metadata(&root).map_err(|error| format!("не удалось прочитать {}: {error}", root.display()))?.is_dir() {
        return Err(format!("{} не является папкой", root.display()));
    }
    let mut pending = vec![root];
    let mut total = 0u64;
    while let Some(directory) = pending.pop() {
        let entries = fs::read_dir(&directory).map_err(|error| format!("не удалось прочитать {}: {error}", directory.display()))?;
        for entry in entries {
            let entry = entry.map_err(|error| format!("не удалось прочитать запись каталога: {error}"))?;
            let kind = entry.file_type().map_err(|error| format!("не удалось определить тип {}: {error}", entry.path().display()))?;
            if kind.is_symlink() { return Err(format!("обнаружена символическая ссылка {}; точный размер не вычислялся", entry.path().display())); }
            if kind.is_dir() { pending.push(entry.path()); }
            else if kind.is_file() {
                total = total.checked_add(entry.metadata().map_err(|error| format!("не удалось прочитать {}: {error}", entry.path().display()))?.len())
                    .ok_or_else(|| "переполнение при подсчёте размера папки".to_string())?;
            }
        }
    }
    Ok(total)
}
fn is_excluded_source_path(path: &Path) -> bool {
    let ignored_dirs = [".git", "target", "projects", "media", "recordings", "videos", "captures"];
    if path.components().any(|part| ignored_dirs.iter().any(|ignored| part.as_os_str().to_string_lossy().eq_ignore_ascii_case(ignored))) { return true; }
    let extension = path.extension().and_then(|value| value.to_str()).unwrap_or("").to_ascii_lowercase();
    ["mp4", "mkv", "mov", "webm", "avi", "mpeg", "mpg", "m4v", "wav", "mp3", "flac", "ogg", "opus", "aac", "m4a", "aiff"].contains(&extension.as_str())
}
fn source_file_size(path: &Path) -> Result<u64, String> {
    let root = fs::canonicalize(path).map_err(|error| format!("папка исходников недоступна: {error}"))?;
    let mut pending = vec![root.clone()];
    let mut total = 0u64;
    while let Some(directory) = pending.pop() {
        let entries = fs::read_dir(&directory).map_err(|error| format!("не удалось прочитать исходники {}: {error}", directory.display()))?;
        for entry in entries {
            let entry = entry.map_err(|error| format!("не удалось прочитать исходники: {error}"))?;
            let path = entry.path();
            let relative = path.strip_prefix(&root).unwrap_or(&path);
            if is_excluded_source_path(relative) { continue; }
            let kind = entry.file_type().map_err(|error| format!("не удалось определить тип {}: {error}", path.display()))?;
            if kind.is_symlink() { return Err(format!("обнаружена символическая ссылка {}; точный размер исходников не вычислялся", path.display())); }
            if kind.is_dir() { pending.push(path); }
            else if kind.is_file() {
                total = total.checked_add(entry.metadata().map_err(|error| format!("не удалось прочитать {}: {error}", path.display()))?.len())
                    .ok_or_else(|| "переполнение при подсчёте исходников".to_string())?;
            }
        }
    }
    Ok(total)
}
fn installed_files_size(app: &AppEntry, paths: &AppPaths) -> Result<u64, String> {
    let home = dirs::home_dir().ok_or_else(|| "не удалось определить домашнюю папку".to_string())?;
    let (desktop_path, icon_path) = hub_shortcut_locations(&home, app);
    let files = [paths.binary(app), paths.launch_binary(app), desktop_path, icon_path];
    let mut seen = HashSet::new();
    let mut total = 0u64;
    for path in files {
        match fs::canonicalize(&path) {
            Ok(canonical) if seen.insert(canonical.clone()) => {
                total = total.checked_add(file_size(&canonical)?).ok_or_else(|| "переполнение при подсчёте установленных файлов".to_string())?;
            }
            Ok(_) => {},
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
            Err(error) => return Err(format!("не удалось проверить {}: {error}", path.display())),
        }
    }
    if total == 0 { Err("не найдены управляемые установочные файлы".into()) } else { Ok(total) }
}
fn package_hint_for_library(library: &str) -> Option<&'static str> {
    if library.starts_with("libgtk-3") { Some("gtk3") }
    else if library.starts_with("libgtk-4") { Some("gtk4") }
    else if library.starts_with("libmpv") { Some("mpv") }
    else if ["libavcodec", "libavformat", "libavutil", "libavfilter", "libavdevice", "libswscale", "libswresample"].iter().any(|prefix| library.starts_with(prefix)) { Some("ffmpeg") }
    else if library.starts_with("libgstreamer") || library.starts_with("libgst") { Some("gstreamer") }
    else if library.starts_with("libpulse") { Some("libpulse") }
    else if library.starts_with("libasound") { Some("alsa-lib") }
    else if library.starts_with("libwayland") { Some("wayland") }
    else if library.starts_with("libX11") { Some("libx11") }
    else if library.starts_with("libxcb") { Some("libxcb") }
    else if library.starts_with("libxkbcommon") { Some("libxkbcommon") }
    else if library.starts_with("libvulkan") { Some("vulkan-icd-loader") }
    else if library.starts_with("libEGL") || library.starts_with("libGL") { Some("libglvnd") }
    else if library.starts_with("libfontconfig") { Some("fontconfig") }
    else if library.starts_with("libfreetype") { Some("freetype2") }
    else if library.starts_with("libudev") { Some("systemd-libs") }
    else if library.starts_with("libdbus-1") { Some("dbus") }
    else if library.starts_with("libdrm") { Some("libdrm") }
    else if library.starts_with("libgbm") { Some("mesa") }
    else if library.starts_with("libssl.so") || library.starts_with("libcrypto.so") { Some("openssl") }
    else if library.starts_with("libz.so") { Some("zlib") }
    else if library.starts_with("libbz2") { Some("bzip2") }
    else if library.starts_with("libexpat") { Some("expat") }
    else if library.starts_with("libuuid") { Some("util-linux-libs") }
    else if library.starts_with("libffi") { Some("libffi") }
    else { None }
}
fn library_description(library: &str) -> (String, String) {
    if library.starts_with("libgtk-3") { ("GTK 3".into(), "Графические виджеты и интерфейс".into()) }
    else if library.starts_with("libgtk-4") { ("GTK 4".into(), "Графические виджеты и интерфейс".into()) }
    else if library.starts_with("libmpv") { ("libmpv".into(), "Воспроизведение аудио и видео".into()) }
    else if package_hint_for_library(library) == Some("ffmpeg") { ("FFmpeg".into(), "Обработка, кодирование и декодирование медиа".into()) }
    else if package_hint_for_library(library) == Some("gstreamer") { ("GStreamer".into(), "Медиа-пайплайны и кодеки".into()) }
    else if package_hint_for_library(library) == Some("wayland") { ("Wayland".into(), "Графический сеанс Wayland".into()) }
    else if package_hint_for_library(library) == Some("libx11") || package_hint_for_library(library) == Some("libxcb") { ("X11 / XCB".into(), "Графический сеанс X11".into()) }
    else if package_hint_for_library(library) == Some("libpulse") { ("PulseAudio API".into(), "Доступ к звуковому серверу".into()) }
    else if package_hint_for_library(library) == Some("alsa-lib") { ("ALSA".into(), "Низкоуровневый доступ к звуковым устройствам".into()) }
    else if package_hint_for_library(library) == Some("vulkan-icd-loader") { ("Vulkan".into(), "Графический API Vulkan".into()) }
    else if package_hint_for_library(library) == Some("libglvnd") { ("OpenGL / EGL".into(), "Графический API и контекст OpenGL".into()) }
    else { (library.to_string(), "Системная динамическая библиотека".into()) }
}
fn package_owner(path: &Path) -> Option<String> {
    let output = Command::new("pacman").arg("-Qo").arg("--quiet").arg(path).output().ok()?;
    if !output.status.success() { return None; }
    String::from_utf8_lossy(&output.stdout).lines().map(str::trim).find(|line| !line.is_empty()).map(str::to_string)
}
fn package_info(name: &str) -> SystemPackageInfo {
    let output = Command::new("pacman").args(["-Qi", name]).output();
    match output {
        Ok(output) if output.status.success() => {
            let installed_size = String::from_utf8_lossy(&output.stdout).lines().find_map(|line| {
                let (key, value) = line.split_once(':')?;
                (key.trim() == "Installed Size").then(|| value.trim().to_string())
            });
            SystemPackageInfo { name: name.into(), installed: true, checked: true, installed_size }
        }
        Ok(output) => {
            let diagnostic = String::from_utf8_lossy(&output.stderr).to_ascii_lowercase();
            let definitely_missing = diagnostic.contains("was not found") || diagnostic.contains("not installed");
            SystemPackageInfo { name: name.into(), installed: false, checked: definitely_missing, installed_size: None }
        }
        Err(_) => SystemPackageInfo { name: name.into(), installed: false, checked: false, installed_size: None },
    }
}
fn elf_search_directories(binary: &Path, dynamic_info: &str) -> Vec<PathBuf> {
    let mut directories = std::env::var_os("LD_LIBRARY_PATH").map(|value| std::env::split_paths(&value).collect::<Vec<_>>()).unwrap_or_default();
    if let Some(parent) = binary.parent() { directories.push(parent.to_path_buf()); }
    let origin = binary.parent().unwrap_or_else(|| Path::new(".")).to_string_lossy().into_owned();
    for line in dynamic_info.lines().filter(|line| line.contains("(RPATH)") || line.contains("(RUNPATH)")) {
        let Some(start) = line.find('[').map(|index| index + 1) else { continue; };
        let Some(end) = line[start..].find(']').map(|index| index + start) else { continue; };
        for raw_path in line[start..end].split(':') {
            let expanded = raw_path.replace("${ORIGIN}", &origin).replace("$ORIGIN", &origin).replace("${LIB}", "lib").replace("$LIB", "lib");
            directories.push(PathBuf::from(expanded));
        }
    }
    directories.sort();
    directories.dedup();
    directories
}
fn inspect_binary_dependencies(binary: &Path) -> DependencyInspection {
    let output = match Command::new("readelf").args(["--dynamic", "--wide"]).arg(binary).output() {
        Ok(output) if output.status.success() => output,
        Ok(_) => return DependencyInspection { note: Some("readelf не смог прочитать исполняемый файл; зависимости не удалось проверить".into()), ..Default::default() },
        Err(_) => return DependencyInspection { note: Some("Не найден readelf из пакета binutils; список динамических зависимостей не удалось проверить".into()), ..Default::default() },
    };
    let mut libraries = String::from_utf8_lossy(&output.stdout).lines().filter_map(|line| {
        if !line.contains("(NEEDED)") { return None; }
        let start = line.find('[')? + 1;
        let end = line[start..].find(']')? + start;
        Some(line[start..end].to_string())
    }).collect::<Vec<_>>();
    libraries.sort();
    libraries.dedup();
    if libraries.is_empty() {
        return DependencyInspection { note: Some("В ELF не найдены прямые динамические зависимости; статические и динамически загружаемые компоненты могут не отображаться".into()), ..Default::default() };
    }
    let loader_output = Command::new("ldconfig").arg("-p").output();
    let (available_libraries, loader_error) = match loader_output {
        Ok(output) if output.status.success() => {
            let mut map = HashMap::new();
            for line in String::from_utf8_lossy(&output.stdout).lines() {
                if let Some((left, path)) = line.split_once(" => ") {
                    if let Some(name) = left.split_whitespace().next() { map.entry(name.to_string()).or_insert_with(|| PathBuf::from(path.trim())); }
                }
            }
            (map, None)
        }
        _ => (HashMap::new(), Some("ldconfig не смог проверить системный кэш библиотек".to_string())),
    };
    let dynamic_info = String::from_utf8_lossy(&output.stdout);
    let search_directories = elf_search_directories(binary, &dynamic_info);
    let mut components = Vec::new();
    let mut package_names = Vec::new();
    for library in libraries {
        let (component, purpose) = library_description(&library);
        let resolved_path = available_libraries.get(&library).filter(|path| path.is_file()).cloned().or_else(|| {
            search_directories.iter().map(|directory| directory.join(&library)).find(|candidate| candidate.is_file())
        });
        let status = if resolved_path.is_some() { DependencyStatus::Available }
            else if loader_error.is_some() { DependencyStatus::Unknown }
            else { DependencyStatus::Missing };
        let package = resolved_path.as_deref().and_then(package_owner)
            .or_else(|| package_hint_for_library(&library).map(str::to_string));
        if let Some(name) = &package {
            if !package_names.contains(name) { package_names.push(name.clone()); }
        }
        components.push(RuntimeDependency { library, component, purpose, status, package });
    }
    let packages = package_names.iter().map(|name| package_info(name)).collect();
    let mut notes = vec!["Показаны только прямые библиотеки ELF; транзитивные зависимости, dlopen-плагины и запускаемые отдельно команды могут отсутствовать. Проверка сверяет кэш системного загрузчика, LD_LIBRARY_PATH и пути RPATH/RUNPATH; фактическое окружение запуска может отличаться. Размеры пакетов общие для системы и не приписываются программе.".to_string()];
    if let Some(error) = loader_error { notes.push(error); }
    DependencyInspection { components, packages, note: Some(notes.join(" ")) }
}
fn collect_app_info(app: &AppEntry, paths: &AppPaths, executable_override: Option<&Path>) -> AppInfo {
    let installed = app_is_installed(app, paths);
    let binary = executable_override.map(Path::to_path_buf).unwrap_or_else(|| paths.launch_binary(app));
    let executable = match file_size(&binary) {
        Ok(bytes) => SizeMeasure { bytes: Some(bytes), reason: None },
        Err(error) => unknown_size(error),
    };
    let installed_files = if installed {
        match installed_files_size(app, paths) { Ok(bytes) => SizeMeasure { bytes: Some(bytes), reason: None }, Err(error) => unknown_size(error) }
    } else { unknown_size("приложение ещё не установлено; учитываются только файлы в системных папках Nexora после установки") };
    let source = paths.app(app);
    let source_files = match source_file_size(&source) { Ok(bytes) => SizeMeasure { bytes: Some(bytes), reason: None }, Err(error) => unknown_size(error) };
    let git_path = source.join(".git");
    let git_metadata = if git_path.is_dir() {
        match tree_size(&git_path) { Ok(bytes) => SizeMeasure { bytes: Some(bytes), reason: None }, Err(error) => unknown_size(error) }
    } else if git_path.is_file() { unknown_size("рабочее дерево Git вынесено за пределы папки исходников") }
    else { unknown_size("Git-метаданные не найдены") };
    let build_output = match tree_size(&source.join("target")) { Ok(bytes) => SizeMeasure { bytes: Some(bytes), reason: None }, Err(_) => unknown_size("папка target отсутствует или её размер нельзя прочитать") };
    let dependencies = if binary.is_file() { inspect_binary_dependencies(&binary) }
        else { DependencyInspection { note: Some("До появления исполняемого файла список динамических библиотек проверить нельзя".into()), ..Default::default() } };
    AppInfo { app: app.clone(), executable, installed_files, source_files, git_metadata, build_output, dependencies }
}
fn check_one_app_update(app: &AppEntry, paths: &AppPaths, cancel: &CancelSignal<'_>) -> Result<bool, String> {
    if !app_is_installed(app, paths) { return Err("Программа не отмечена как установленная; проверка обновления пропущена".into()); }
    let source = paths.app(app);
    if !source.join(".git").exists() { return Err("Не найдены исходники Git программы; переустановите её для проверки обновлений".into()); }
    let local = run_cmd("git", &["rev-parse", "HEAD"], Some(&source))?;
    fetch_all_branches(&source, cancel)?;
    let (remote_ref, remote_revision) = tracked_remote_cargo_branch(&source, pinned_branch(app))
        .ok_or_else(|| "Не удалось определить отслеживаемую ветку GitHub. Проверьте ветку и права доступа к репозиторию.".to_string())?;
    Ok(remote_is_fast_forward_ahead(&source, &local, &remote_ref, &remote_revision))
}
fn run_update_checks(settings: &mut Settings, update_cache: &mut HashMap<String, bool>, paths: &AppPaths, events: &Sender<Event>, cancel: &CancelSignal<'_>, only: Option<AppEntry>) {
    let apps: Vec<AppEntry> = match only {
        Some(app) => if catalog_install_enabled(&app) { vec![app] } else { Vec::new() },
        None => settings.apps.iter().filter(|app| catalog_install_enabled(app) && !is_external_catalog_app(app) && !is_archived_catalog_app(app) && binary_release_download(app).is_none() && source_branch(app).is_some() && app_is_installed(app, paths)).cloned().collect(),
    };
    let names = apps.iter().map(|app| app.name.clone()).collect::<Vec<_>>();
    let total = apps.len();
    let _ = events.send(Event::UpdateCheckStarted { apps: names, total });
    let mut checked = 0usize;
    let mut errors = 0usize;
    for (index, app) in apps.iter().enumerate() {
        if cancel.is_cancelled() { break; }
        let _ = events.send(Event::UpdateCheckProgress { app: app.name.clone(), completed: checked, total });
        match check_one_app_update(app, paths, cancel) {
            Ok(update) => {
                update_cache.insert(app.name.clone(), update);
                let _ = events.send(Event::UpdateCheckResult { app: app.name.clone(), update: Some(update), error: None });
            }
            Err(error) => {
                errors += 1;
                send_log(events, paths, &app.name, format!("Проверка обновления не выполнена: {error}"));
                let _ = events.send(Event::UpdateCheckResult { app: app.name.clone(), update: None, error: Some(error) });
            }
        }
        checked = index + 1;
        let _ = events.send(Event::UpdateCheckProgress { app: String::new(), completed: checked, total });
    }
    let timestamp = unix_timestamp();
    settings.last_update_check = Some(timestamp);
    save_settings(settings, paths);
    let _ = events.send(Event::UpdateCheckFinished { timestamp, checked, total, errors });
}
fn check_apps(settings: &Settings, paths: &AppPaths, events: &Sender<Event>, update_cache: &mut HashMap<String, bool>, shutdown: &AtomicBool) {
    let active_names: HashSet<String> = settings.apps.iter().map(|app| app.name.clone()).collect();
    update_cache.retain(|name, _| active_names.contains(name));
    let mut states = HashMap::new();
    for app in &settings.apps {
        if shutdown.load(Ordering::Acquire) { break; }
        let path = paths.app(app);
        let installed = app_is_installed(app, paths);
        let mut state = AppState { installed, ..Default::default() };
        if installed && path.join(".git").exists() {
            state.last_commit = run_cmd("git", &["log", "-1", "--format=%cs"], Some(&path)).ok().map(|value| value.trim().to_string()).unwrap_or_default();
            state.update = update_cache.get(&app.name).copied().unwrap_or(false);
        } else {
            update_cache.remove(&app.name);
        }
        states.insert(app.name.clone(), state);
    }
    let _ = events.send(Event::Scanned(states));
}
fn worker(jobs: Receiver<Job>, events: Sender<Event>, paths: AppPaths, shutdown: Arc<AtomicBool>, operations: Arc<OperationRegistry>) {
    let mut settings = load_settings(&paths);
    let mut update_cache = HashMap::new();
    check_apps(&settings, &paths, &events, &mut update_cache, shutdown.as_ref());
    let interval = Duration::from_secs(settings.auto_check_seconds.clamp(300, 3600));
    let mut next_update_check = std::time::Instant::now() + interval;
    while !shutdown.load(Ordering::Acquire) {
        let wait = if settings.auto_check_updates {
            next_update_check.saturating_duration_since(std::time::Instant::now())
        } else {
            Duration::from_secs(86_400)
        };
        match jobs.recv_timeout(wait) {
            Ok(Job::Scan) => check_apps(&settings, &paths, &events, &mut update_cache, shutdown.as_ref()),
            Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                if settings.auto_check_updates {
                    let cancel = CancelSignal { shutdown: shutdown.as_ref(), operation: None };
                    run_update_checks(&mut settings, &mut update_cache, &paths, &events, &cancel, None);
                    next_update_check = std::time::Instant::now() + Duration::from_secs(settings.auto_check_seconds.clamp(300, 3600));
                }
            }
            Ok(job) => {
                let settings_changed = matches!(&job, Job::SaveSettings(_));
                let manual_check = matches!(&job, Job::CheckUpdates | Job::CheckUpdate(_));
                process_job(job, &mut settings, &mut update_cache, &paths, &events, shutdown.as_ref(), &operations);
                if settings_changed || manual_check {
                    next_update_check = std::time::Instant::now() + Duration::from_secs(settings.auto_check_seconds.clamp(300, 3600));
                }
            }
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
    }
}
fn desktop_stem(app: &AppEntry) -> String {
    match app.name.as_str() {
        "NexoraStudio" => "nexora-studio".into(),
        "NexoraVoice" => "nexora-voice".into(),
        "NexoraGrab" => "nexora-grab".into(),
        "RUSTSTUDIO-IDE" => "ruststudio-ide".into(),
        _ => {
            let slug = safe_folder(&app.name).to_lowercase();
            if slug.is_empty() { "nexora-app".into() } else { slug }
        }
    }
}
fn desktop_exec(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%")
}
fn desktop_value(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t")
}
fn hub_shortcut_locations(home: &Path, app: &AppEntry) -> (PathBuf, PathBuf) {
    let stem = desktop_stem(app);
    (
        home.join(".local/share/applications").join(format!("{stem}.desktop")),
        home.join(".local/share/icons/nexora-hub").join(format!("{stem}.png")),
    )
}
fn is_safe_binary_name(name: &str) -> bool {
    !name.is_empty() && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')
}
fn shortcut_categories(app: &AppEntry) -> &'static str {
    match app.name.as_str() {
        "NexoraStudio" => "AudioVideo;Video;AudioVideoEditing;",
        "NexoraVoice" => "AudioVideo;Audio;Utility;",
        "NexoraGrab" => "Network;FileTransfer;AudioVideo;",
        _ => "Utility;",
    }
}
fn shortcut_wm_class(app: &AppEntry) -> Option<&'static str> {
    match app.name.as_str() {
        "NexoraStudio" => Some("kadrix-studio"),
        "NexoraVoice" => Some("nexoravoice"),
        "NexoraGrab" => Some("io.github.loukiz123maker.NexoraGrab"),
        _ => None,
    }
}
fn build_desktop_entry(app: &AppEntry, executable: &Path, icon: &Path, project: &Path) -> String {
    let mut entry = format!(
        "[Desktop Entry]\nVersion=1.0\nType=Application\nName={}\nComment={}\nExec=\"{}\"\nTryExec={}\nPath={}\nIcon={}\nTerminal=false\nStartupNotify=true\nCategories={}\nX-Nexora-Managed=true\nX-Nexora-Card={}\n",
        desktop_value(&app.name),
        desktop_value(description(&app.name)),
        desktop_exec(executable),
        desktop_value(&executable.display().to_string()),
        desktop_value(&project.display().to_string()),
        desktop_value(&icon.display().to_string()),
        shortcut_categories(app),
        desktop_value(&app.name),
    );
    if let Some(wm_class) = shortcut_wm_class(app) {
        entry.push_str(&format!("StartupWMClass={wm_class}\n"));
    }
    entry
}
fn is_executable_file(path: &Path) -> bool {
    if !path.is_file() { return false; }
    #[cfg(unix)] {
        use std::os::unix::fs::PermissionsExt;
        return fs::metadata(path).map(|metadata| metadata.permissions().mode() & 0o111 != 0).unwrap_or(false);
    }
    #[cfg(not(unix))]
    { true }
}
fn create_shortcut(app: &AppEntry, paths: &AppPaths) -> Result<(), String> {
    if is_external_catalog_app(app) {
        return Err("Для Flatpak и системных пакетов ярлык и значок в меню создаёт их собственный пакет; Nexora не создаёт дубли".into());
    }
    if !is_safe_binary_name(&app.binary) {
        return Err("Имя исполняемого файла не задано или некорректно; ярлык не создан".into());
    }
    if !catalog_launch_enabled(app) {
        return Err("Ярлыки из Hub создаются только для проверенных доступных приложений".into());
    }
    let home = dirs::home_dir().ok_or_else(|| "Не удалось определить домашнюю папку".to_string())?;
    let (desktop_path, icon) = hub_shortcut_locations(&home, app);
    for path in [&desktop_path, &icon] {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|error| format!("Не удалось создать папку {}: {error}", parent.display()))?;
        }
        check_replaceable_regular_file(path)?;
    }

    if let Some(icon_bytes) = bundled_icon_bytes(app) {
        image::load_from_memory(icon_bytes).map_err(|error| format!("Встроенный значок {} повреждён: {error}", app.name))?;
        let staged_icon = unique_sibling_path(&icon, "icon")?;
        if let Err(error) = fs::write(&staged_icon, icon_bytes).and_then(|_| fs::rename(&staged_icon, &icon)) {
            let _ = fs::remove_file(&staged_icon);
            return Err(install_io_error("установить значок", &icon, &error));
        }
    } else {
        return Err(format!("Для {} нет значка; ярлык без значка не создан", app.name));
    }

    let executable = paths.launch_binary(app);
    if !is_executable_file(&executable) { return Err(format!("Исполняемый файл не найден или не запускается: {}", executable.display())); }
    let project = paths.project(app);
    fs::create_dir_all(&project).map_err(|error| format!("Не удалось создать папку проектов: {error}"))?;
    let desktop = build_desktop_entry(app, &executable, &icon, &project);
    let temporary = unique_sibling_path(&desktop_path, "desktop")?;
    if let Err(error) = fs::write(&temporary, &desktop) {
        let _ = fs::remove_file(&temporary);
        return Err(install_io_error("записать временный ярлык", &temporary, &error));
    }
    #[cfg(unix)] {
        use std::os::unix::fs::PermissionsExt;
        if let Err(error) = fs::set_permissions(&temporary, fs::Permissions::from_mode(0o755)) {
            let _ = fs::remove_file(&temporary);
            return Err(format!("Не удалось настроить права ярлыка: {error}"));
        }
    }
    if Command::new("desktop-file-validate").arg(&temporary).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| !status.success()) {
        let _ = fs::remove_file(&temporary);
        return Err("desktop-file-validate отклонил созданный ярлык; прежний ярлык сохранён".into());
    }
    fs::rename(&temporary, &desktop_path).map_err(|error| {
        let _ = fs::remove_file(&temporary);
        format!("Не удалось установить ярлык в меню приложений: {error}")
    })?;

    if let Some(home) = dirs::home_dir() { refresh_desktop_cache(&home); }
    Ok(())
}
fn refresh_desktop_cache(home: &Path) {
    let applications = home.join(".local/share/applications");
    let _ = Command::new("update-desktop-database").arg(&applications).stdout(Stdio::null()).stderr(Stdio::null()).status();
    for command in ["kbuildsycoca6", "kbuildsycoca5"] {
        if Command::new(command).arg("--noincremental").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success()) { break; }
    }
}
fn remove_shortcut(app: &AppEntry) -> Result<(), String> {
    let home = dirs::home_dir().ok_or_else(|| "Не удалось определить домашнюю папку".to_string())?;
    remove_shortcut_in(app, &home)?;
    refresh_desktop_cache(&home);
    Ok(())
}
fn remove_shortcut_in(app: &AppEntry, home: &Path) -> Result<(), String> {
    let (desktop_path, icon_path) = hub_shortcut_locations(home, app);
    let marker = format!("X-Nexora-Card={}", desktop_value(&app.name));
    match fs::symlink_metadata(&desktop_path) {
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {
            let owned = fs::read_to_string(&desktop_path).map(|text| text.lines().any(|line| line == marker)).unwrap_or(false);
            if owned { fs::remove_file(&desktop_path).map_err(|error| format!("Не удалось удалить ярлык Nexora {}: {error}", desktop_path.display()))?; }
        }
        Ok(_) => {}, // Never remove someone else's or symlinked .desktop file.
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
        Err(error) => return Err(format!("Не удалось проверить {}: {error}", desktop_path.display())),
    }
    match fs::symlink_metadata(&icon_path) {
        Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => {
            fs::remove_file(&icon_path).map_err(|error| format!("Не удалось удалить значок Nexora {}: {error}", icon_path.display()))?;
        }
        Ok(_) => {},
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
        Err(error) => return Err(format!("Не удалось проверить {}: {error}", icon_path.display())),
    }
    Ok(())
}

fn verify_git_source_refs(source: &Path, expected_repo: &str, expected_branch: &str) -> Result<(), String> {
    if !source.join(".git").exists() {
        return Err(format!("В папке {} нет каталога .git; источник не проверен", source.display()));
    }
    let origin = run_cmd("git", &["remote", "get-url", "origin"], Some(source))?;
    if !same_source_repo(origin.trim(), expected_repo) {
        return Err(format!("origin указывает на «{}», а проверенный источник — «{expected_repo}»", origin.trim()));
    }
    let branch = run_cmd("git", &["branch", "--show-current"], Some(source))?;
    let branch = branch.trim();
    if branch != expected_branch {
        return Err(format!("Требуется проверенная ветка {expected_branch}, сейчас открыта ветка «{branch}»"));
    }
    let local_ref = format!("refs/heads/{branch}");
    let upstream = run_cmd("git", &["for-each-ref", "--format=%(upstream:short)", local_ref.as_str()], Some(source))?;
    let expected_upstream = format!("origin/{expected_branch}");
    if upstream.trim() != expected_upstream {
        return Err(format!("Ветка {branch} отслеживает «{}», а не {expected_upstream}", upstream.trim()));
    }
    if !source.join("Cargo.toml").is_file() {
        return Err(format!("В ветке {expected_branch} нет Cargo.toml в корне репозитория"));
    }
    Ok(())
}

fn parse_cargo_metadata_bin_names(metadata_json: &str) -> Result<Vec<String>, String> {
    let value: serde_json::Value = serde_json::from_str(metadata_json).map_err(|error| format!("cargo metadata вернул нечитаемый JSON: {error}"))?;
    let mut names = Vec::new();
    if let Some(packages) = value.get("packages").and_then(|v| v.as_array()) {
        for package in packages {
            if let Some(targets) = package.get("targets").and_then(|v| v.as_array()) {
                for target in targets {
                    let is_bin = target.get("kind").and_then(|k| k.as_array())
                        .is_some_and(|kinds| kinds.iter().any(|k| k.as_str() == Some("bin")));
                    if is_bin {
                        if let Some(name) = target.get("name").and_then(|n| n.as_str()) { names.push(name.to_string()); }
                    }
                }
            }
        }
    }
    names.sort();
    names.dedup();
    Ok(names)
}
fn cargo_metadata_bin_names(source: &Path) -> Result<Vec<String>, String> {
    let output = Command::new("cargo").args(["metadata", "--no-deps", "--format-version", "1"])
        .current_dir(source).stdin(Stdio::null()).stdout(Stdio::piped()).stderr(Stdio::piped())
        .output().map_err(|error| format!("Не удалось запустить cargo metadata: {error}"))?;
    if !output.status.success() {
        let stderr = String::from_utf8_lossy(&output.stderr);
        let tail: Vec<&str> = stderr.lines().filter(|line| !line.trim().is_empty()).collect();
        let tail_text = tail.iter().rev().take(6).rev().cloned().collect::<Vec<_>>().join(" | ");
        return Err(format!("cargo metadata завершился с кодом {}: {}", output.status.code().unwrap_or(-1), tail_text.chars().take(700).collect::<String>()));
    }
    let text = String::from_utf8_lossy(&output.stdout);
    parse_cargo_metadata_bin_names(&text)
}
fn find_built_binary(app: &AppEntry, source: &Path) -> Result<PathBuf, String> {
    if !is_safe_binary_name(&app.binary) { return Err(format!("Некорректное имя бинарника в карточке: «{}»", app.binary)); }
    let candidate = source.join("target/release").join(&app.binary);
    if is_executable_file(&candidate) { return Ok(candidate); }
    Err(format!("После сборки не найден ожидаемый исполняемый файл {} (имя бинарника из проверенной карточки; другие файлы в target/release автоматически не подставляются)", candidate.display()))
}
fn copy_executable(source: &Path, target: &Path) -> std::io::Result<()> {
    if let Some(parent) = target.parent() { fs::create_dir_all(parent)?; }
    fs::copy(source, target)?;
    #[cfg(unix)] {
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(target, fs::Permissions::from_mode(0o755))?;
    }
    Ok(())
}
fn same_executable_path(left: &Path, right: &Path) -> bool {
    left == right || matches!((fs::canonicalize(left), fs::canonicalize(right)), (Ok(a), Ok(b)) if a == b)
}
fn replace_executable(source: &Path, target: &Path) -> Result<(), String> {
    if same_executable_path(source, target) { return Ok(()); }
    let parent = target.parent().ok_or_else(|| format!("Не удалось определить папку файла {}", target.display()))?;
    fs::create_dir_all(parent).map_err(|error| format!("Не удалось создать папку {}: {error}", parent.display()))?;
    let name = target.file_name().and_then(|name| name.to_str()).unwrap_or("nexora");
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    let temporary = parent.join(format!(".{name}.update-{}-{nonce}.tmp", std::process::id()));
    if let Err(error) = copy_executable(source, &temporary) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("Не удалось подготовить обновлённый файл: {error}"));
    }
    if let Err(error) = fs::rename(&temporary, target) {
        let _ = fs::remove_file(&temporary);
        return Err(format!("Не удалось заменить {}: {error}", target.display()));
    }
    Ok(())
}
struct StagedExecutable {
    target: PathBuf,
    staged: Option<PathBuf>,
    backup: Option<PathBuf>,
    committed: bool,
}
fn install_io_error(action: &str, path: &Path, error: &std::io::Error) -> String {
    if error.raw_os_error() == Some(28) {
        format!("Недостаточно свободного места при {action} «{}»; освободите место и повторите операцию", path.display())
    } else if error.kind() == std::io::ErrorKind::PermissionDenied || error.raw_os_error() == Some(13) {
        format!("Недостаточно прав для {action} «{}»; проверьте владельца и права папки", path.display())
    } else {
        format!("Не удалось {action} «{}»: {error}", path.display())
    }
}
fn check_replaceable_regular_file(target: &Path) -> Result<(), String> {
    match fs::symlink_metadata(target) {
        Ok(metadata) if metadata.file_type().is_symlink() => Err(format!("Отказ от изменения: {} является символической ссылкой", target.display())),
        Ok(metadata) if !metadata.is_file() => Err(format!("Отказ от изменения: {} не является обычным файлом", target.display())),
        Ok(_) => Ok(()),
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
        Err(error) => Err(install_io_error("проверить файл перед заменой", target, &error)),
    }
}
fn unique_sibling_path(target: &Path, kind: &str) -> Result<PathBuf, String> {
    let parent = target.parent().ok_or_else(|| format!("Не удалось определить папку файла {}", target.display()))?;
    let name = target.file_name().and_then(|value| value.to_str()).unwrap_or("application");
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    for attempt in 0..128u32 {
        let candidate = parent.join(format!(".{name}.nexora-{kind}-{}-{nonce}-{attempt}.tmp", std::process::id()));
        match OpenOptions::new().write(true).create_new(true).open(&candidate) {
            Ok(file) => { drop(file); return Ok(candidate); }
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(error) => return Err(install_io_error("создать временный файл рядом с", &candidate, &error)),
        }
    }
    Err(format!("Не удалось подобрать безопасное имя временного файла рядом с {}", target.display()))
}
fn backup_executable(target: &Path) -> Result<Option<PathBuf>, String> {
    let metadata = match fs::symlink_metadata(target) {
        Ok(metadata) => metadata,
        Err(error) if error.kind() == std::io::ErrorKind::NotFound => return Ok(None),
        Err(error) => return Err(install_io_error("проверить установленный файл", target, &error)),
    };
    if metadata.file_type().is_symlink() { return Err(format!("Установка остановлена: путь {} является символической ссылкой; прежний файл не изменён", target.display())); }
    if !metadata.is_file() { return Err(format!("Установка остановлена: {} не является обычным исполняемым файлом", target.display())); }
    let parent = target.parent().ok_or_else(|| format!("Не удалось определить папку файла {}", target.display()))?;
    let name = target.file_name().and_then(|value| value.to_str()).unwrap_or("application");
    let nonce = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).unwrap_or_default().as_nanos();
    for attempt in 0..128u32 {
        let backup = parent.join(format!(".{name}.nexora-rollback-{}-{nonce}-{attempt}.tmp", std::process::id()));
        match fs::hard_link(target, &backup) {
            Ok(()) => return Ok(Some(backup)),
            Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
            Err(_) => {
                let reserved = match OpenOptions::new().write(true).create_new(true).open(&backup) {
                    Ok(file) => { drop(file); true }
                    Err(error) if error.kind() == std::io::ErrorKind::AlreadyExists => continue,
                    Err(error) => return Err(install_io_error("подготовить резервную копию", &backup, &error)),
                };
                if reserved {
                    if let Err(error) = fs::copy(target, &backup) {
                        let _ = fs::remove_file(&backup);
                        return Err(install_io_error("подготовить резервную копию", target, &error));
                    }
                    if let Err(error) = fs::set_permissions(&backup, metadata.permissions()) {
                        let _ = fs::remove_file(&backup);
                        return Err(install_io_error("сохранить права резервной копии", &backup, &error));
                    }
                    return Ok(Some(backup));
                }
            }
        }
    }
    Err(format!("Не удалось создать временную резервную копию для {}", target.display()))
}
fn install_executables_atomically(source: &Path, targets: &[PathBuf]) -> Result<Vec<String>, String> {
    install_executables_atomically_with(source, targets, |_, _| Ok(()))
}
fn install_executables_atomically_with<F>(source: &Path, targets: &[PathBuf], mut before_commit: F) -> Result<Vec<String>, String>
where F: FnMut(usize, &Path) -> Result<(), String> {
    let mut unique_targets = Vec::new();
    for target in targets {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|error| install_io_error("создать папку установки", parent, &error))?;
        }
        match fs::symlink_metadata(target) {
            Ok(metadata) if metadata.file_type().is_symlink() => return Err(format!("Установка остановлена: путь {} является символической ссылкой; прежняя версия не изменена", target.display())),
            Ok(metadata) if !metadata.is_file() => return Err(format!("Установка остановлена: {} не является обычным файлом; прежняя версия не изменена", target.display())),
            Ok(_) => {},
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
            Err(error) => return Err(install_io_error("проверить целевой файл", target, &error)),
        }
        if same_executable_path(source, target) { continue; }
        if unique_targets.iter().any(|existing: &PathBuf| same_executable_path(existing, target)) { continue; }
        unique_targets.push(target.clone());
    }
    if unique_targets.is_empty() { return Ok(Vec::new()); }

    let mut prepared: Vec<StagedExecutable> = Vec::new();
    for target in unique_targets {
        let staged = match unique_sibling_path(&target, "stage") {
            Ok(path) => path,
            Err(error) => {
                for item in &prepared { if let Some(path) = &item.staged { let _ = fs::remove_file(path); } }
                return Err(error);
            }
        };
        if let Err(error) = copy_executable(source, &staged) {
            let _ = fs::remove_file(&staged);
            for item in &prepared { if let Some(path) = &item.staged { let _ = fs::remove_file(path); } }
            return Err(install_io_error("подготовить новую версию", &target, &error));
        }
        prepared.push(StagedExecutable { target, staged: Some(staged), backup: None, committed: false });
    }
    for index in 0..prepared.len() {
        match backup_executable(&prepared[index].target) {
            Ok(backup) => prepared[index].backup = backup,
            Err(error) => {
                for item in &prepared {
                    if let Some(path) = &item.staged { let _ = fs::remove_file(path); }
                    if let Some(path) = &item.backup { let _ = fs::remove_file(path); }
                }
                return Err(error);
            }
        }
    }

    for index in 0..prepared.len() {
        let target = prepared[index].target.clone();
        let simulated_or_io_error = before_commit(index, &target).err()
            .or_else(|| fs::rename(prepared[index].staged.as_ref().expect("staged path exists"), &target)
                .err().map(|error| install_io_error("атомарно заменить исполняемый файл", &target, &error)));
        if let Some(error) = simulated_or_io_error {
            let mut rollback_failures = Vec::new();
            for committed in (0..index).rev() {
                let item = &mut prepared[committed];
                let rollback = if let Some(backup) = item.backup.as_ref() {
                    fs::rename(backup, &item.target).map_err(|failure| install_io_error("восстановить прежнюю версию", &item.target, &failure))
                } else {
                    match fs::remove_file(&item.target) {
                        Ok(()) => Ok(()),
                        Err(failure) if failure.kind() == std::io::ErrorKind::NotFound => Ok(()),
                        Err(failure) => Err(install_io_error("откатить новую установку", &item.target, &failure)),
                    }
                };
                match rollback {
                    Ok(()) => { item.backup = None; item.committed = false; }
                    Err(failure) => rollback_failures.push(format!("{failure}; резерв сохранён по пути {}", item.backup.as_ref().map(|path| path.display().to_string()).unwrap_or_else(|| "резервной копии нет".into()))),
                }
            }
            for item in &prepared {
                if let Some(path) = &item.staged { let _ = fs::remove_file(path); }
            }
            for (item_index, item) in prepared.iter().enumerate() {
                if item_index >= index || !item.committed {
                    if let Some(path) = &item.backup { let _ = fs::remove_file(path); }
                }
            }
            if rollback_failures.is_empty() { return Err(format!("{error}; прежние исполняемые файлы восстановлены")); }
            let updated = prepared.iter().filter(|item| item.committed).map(|item| item.target.display().to_string()).collect::<Vec<_>>();
            return Err(format!("{error}; не все файлы удалось откатить: {}; новая версия осталась в: {}", rollback_failures.join("; "), if updated.is_empty() { "ни одной копии".into() } else { updated.join(", ") }));
        }
        prepared[index].staged = None;
        prepared[index].committed = true;
    }
    let mut warnings = Vec::new();
    for item in &prepared {
        if let Some(backup) = &item.backup {
            if let Err(error) = fs::remove_file(backup) { warnings.push(format!("Не удалось удалить временный резерв {}: {error}", backup.display())); }
        }
    }
    Ok(warnings)
}
fn source_build_requirements(app: &AppEntry) -> &'static str {
    match app.name.as_str() {
        "NexoraStudio" => "rustup (или пакет rust), base-devel, pkgconf, wayland, libxkbcommon, libx11, libxcb, libglvnd; для монтажа и экспорта также ffmpeg",
        "NexoraVoice" => "rustup (Rust >= 1.95, требование Cargo.toml ветки main), base-devel, pkgconf, wayland, libxkbcommon, libx11, libxcursor, libxrandr, libxi, mesa, libglvnd, dbus; для озвучивания из коробки espeak-ng, для сжатых форматов ffmpeg",
        _ => "rust/cargo, base-devel, pkgconf и системные библиотеки из документации программы",
    }
}
fn sync_source_checkout(app: &AppEntry, paths: &AppPaths, cancel: &CancelSignal<'_>, events: &Sender<Event>) -> Result<(String, String), String> {
    let source = paths.app(app);
    let expected_repo = if app.name == "NexoraVoice" { VOICE_REPO } else if app.name == "NexoraStudio" { STUDIO_REPO } else { app.repo.as_str() };
    if source.join(".git").exists() {
        let origin = run_cmd("git", &["remote", "get-url", "origin"], Some(&source)).map_err(|e| format!("Не удалось проверить origin в {}: {e}", source.display()))?;
        if !same_source_repo(origin.trim(), expected_repo) {
            return Err(format!("В папке {} находится клон другого источника ({origin}); Hub не изменяет чужие репозитории", source.display()));
        }
    } else if !source.exists() {
        if let Some(parent) = source.parent() { fs::create_dir_all(parent).map_err(|e| format!("Не удалось создать папку {}: {e}", parent.display()))?; }
        let branch = pinned_branch(app);
        let _ = events.send(Event::Progress(app.name.clone(), 0.06, format!("Клонирование проверенного репозитория {expected_repo}…")));
        let mut command = Command::new("git");
        command.arg("clone").arg("--progress");
        if let Some(branch) = branch { command.arg("--branch").arg(branch); }
        command.arg(expected_repo).arg(&source);
        stream_command(command, &app.name, paths, events, "Получение исходного кода…", cancel)
            .map_err(|error| format!("Не удалось склонировать {expected_repo}: {error}"))?;
    } else {
        return Err(format!("Папка {} существует, но это не Git-репозиторий. Hub не удаляет и не перезаписывает её автоматически — переименуйте папку вручную и повторите", source.display()));
    }
    let branch_opt = pinned_branch(app);
    checkout_latest_cargo_branch(&source, cancel, true, branch_opt)
        .map_err(|error| format!("Проверка/переход на ветку {} не выполнен: {error}", branch_opt.unwrap_or("по умолчанию")))
}

fn build_app(app: &AppEntry, paths: &AppPaths, native: bool, events: &Sender<Event>, cancel: &CancelSignal<'_>) -> bool {
    let fail = |message: String| {
        send_log(events, paths, &app.name, message.clone());
        let _ = events.send(Event::Finished(app.name.clone(), false, message));
    };
    if cancel.is_cancelled() { fail(cancel.reason().into()); return false; }
    if catalog_availability(app) != CatalogAvailability::Available || source_package_name(app).is_none() {
        fail(catalog_block_reason(app));
        return false;
    }
    let source = paths.app(app);
    let Some(package_name) = source_package_name(app) else { fail("Не определён проверенный Cargo-пакет для карточки".into()); return false; };
    let branch = pinned_branch(app).unwrap_or("main");
    if !command_exists("cargo") {
        fail(format!("Не найден Cargo на системе; исходники {} не собраны. На CachyOS проверьте пакеты: {} (после установки rustup выполните `rustup default stable` при необходимости).", app.name, source_build_requirements(app)));
        return false;
    }
    if let Err(error) = verify_git_source_refs(&source, &app.repo, branch) {
        fail(format!("Проверка источника {} не пройдена: {error}", app.name));
        return false;
    }
    let declared_bins = match cargo_metadata_bin_names(&source) {
        Ok(bins) => bins,
        Err(error) => {
            fail(format!("Проверка манифеста {} ({}) не прошла: {error}. {}", app.name, branch, source_build_requirements(app)));
            return false;
        }
    };
    if !declared_bins.iter().any(|b| b == &app.binary) {
        fail(format!("Проверка источника {} не пройдена: Cargo.toml/manifest в ветке {branch} не объявляет бинарник «{}». Объявленные бинарные цели: {}", app.name, app.binary, if declared_bins.is_empty() { "нет".into() } else { declared_bins.join(", ") }));
        return false;
    }

    let build_cmd = format!("cargo build --release -p {package_name} --bin {}", app.binary);
    send_log(events, paths, &app.name, format!("Проверка пройдена: origin={}, ветка {branch}, пакет {package_name}, бинарник {}. Запуск: {build_cmd}", app.repo, app.binary));
    let _ = events.send(Event::Progress(app.name.clone(), 0.18, format!("Сборка программы ({build_cmd})…")));
    let mut command = Command::new("cargo");
    command.args(["build", "--release", "-p", package_name, "--bin", app.binary.as_str()]).current_dir(&source);
    if native { command.env("RUSTFLAGS", "-C target-cpu=native"); }
    if let Err(error) = stream_command(command, &app.name, paths, events, "Сборка программы (cargo build --release)…", cancel) {
        fail(format!("Сборка {} не выполнена: {error}", app.name));
        return false;
    }
    let built = match find_built_binary(app, &source) {
        Ok(path) => path,
        Err(error) => { fail(error); return false; }
    };
    let dependencies = inspect_binary_dependencies(&built);
    if dependencies.components.iter().any(|dependency| dependency.status == DependencyStatus::Missing) {
        let missing: Vec<String> = dependencies.components.iter().filter(|d| d.status == DependencyStatus::Missing)
            .map(|d| format!("{} (пакет {})", d.library, d.package.clone().unwrap_or_else(|| "неизвестно".into()))).collect();
        let mut info = collect_app_info(app, paths, Some(&built));
        info.dependencies = dependencies;
        let _ = events.send(Event::AppInfoReady(info));
        fail(format!("Установка остановлена: после сборки у {} отсутствуют необходимые системные библиотеки: {}. Бинарник в систему не скопирован, откройте сведения о программе для подробностей.", app.name, missing.join(", ")));
        return false;
    }
    if cancel.is_cancelled() { fail(cancel.reason().into()); return false; }

    let _ = events.send(Event::Progress(app.name.clone(), 0.84, "Атомарная установка новой версии…".into()));
    let target = paths.binary(app);
    let warnings = match install_executables_atomically_with(&built, &[target.clone()], |_, _| {
        if cancel.is_cancelled() { Err(cancel.reason().to_string()) } else { Ok(()) }
    }) {
        Ok(warnings) => warnings,
        Err(error) => { fail(format!("Установка завершилась ошибкой замены файла (прежняя версия сохранена): {error}")); return false; }
    };
    send_log(events, paths, &app.name, format!("Новый бинарник атомарно установлен в {}", target.display()));
    let shortcut_error = create_shortcut(app, paths).err();
    if let Some(error) = &shortcut_error {
        send_log(events, paths, &app.name, format!("Бинарник установлен, но ярлык KDE не создан: {error}"));
    }
    let mut status = if let Some(warning) = &shortcut_error {
        format!("Бинарник {} обновлён в {}, но ярлык меню не установлен: {warning}. Уже работающие программы не закрывались.", app.name, target.display())
    } else {
        format!("Установка завершена: {} установлен независимо от Hub (бинарник в {}, ярлык и значок в меню KDE). Работающие экземпляры не закрывались — новая версия откроется при следующем запуске.", app.name, target.display())
    };
    if app.name == "NexoraStudio" && !command_exists("ffmpeg") {
        status.push_str(". Для монтажа, превью и экспорта NexoraStudio нужен системный ffmpeg (на CachyOS: sudo pacman -S --needed ffmpeg)");
    }
    if app.name == "NexoraVoice" {
        if !command_exists("espeak-ng") { status.push_str(". Для озвучивания из коробки установите пакет espeak-ng (также есть espeak-ng в разделе «Система Linux»); WAV экспортируется встроенно, FLAC/OGG/MP3 требуют ffmpeg. Движки Piper/RHVoice настраиваются в самой программе по вашему согласию"); }
        else if !command_exists("ffmpeg") { status.push_str(". Для экспорта FLAC/OGG/MP3 установите ffmpeg (экспорт WAV работает без него)"); }
    }
    if !warnings.is_empty() { status.push_str(&format!(" Предупреждения очистки резервных копий: {}", warnings.join("; "))); }
    let _ = events.send(Event::Finished(app.name.clone(), shortcut_error.is_none(), status));
    shortcut_error.is_none()
}
fn removable_hub_binary(paths: &AppPaths, app: &AppEntry) -> Option<PathBuf> {
    if is_external_catalog_app(app) || catalog_availability(app) != CatalogAvailability::Available || !is_safe_binary_name(&app.binary) {
        return None;
    }
    let target = paths.binary(app);
    if target.parent() != Some(paths.bin.as_path()) { return None; }
    Some(target)
}

fn process_job(job: Job, settings: &mut Settings, update_cache: &mut HashMap<String, bool>, paths: &AppPaths, events: &Sender<Event>, shutdown: &AtomicBool, operations: &OperationRegistry) {
    let operation = job.operation_app_name().and_then(|name| operations.token(name));
    let cancel = CancelSignal { shutdown, operation };
    if cancel.is_cancelled() {
        if let Some(app) = job.operation_app_name() { let _ = events.send(Event::Finished(app.to_string(), false, cancel.reason().into())); }
        return;
    }
    let guard_reason = match &job {
        Job::Install(app) | Job::Update(app) | Job::Build(app) | Job::CleanBuild(app) => {
            if !catalog_install_enabled(app) { Some(catalog_block_reason(app)) } else { None }
        }
        Job::Launch(app) | Job::LaunchFile(app, _) => {
            if !catalog_launch_enabled(app) { Some(catalog_block_reason(app)) } else { None }
        }
        _ => None,
    };
    if let Some(reason) = guard_reason {
        if let Some(app) = job.operation_app_name().map(str::to_string) {
            send_log(events, paths, &app, reason.clone());
            let _ = events.send(Event::Finished(app, false, reason.clone()));
        }
        let _ = events.send(Event::Notice(reason));
        return;
    }
    match job {
        Job::Scan => {},
        Job::SaveSettings(mut new) => {
            new.last_update_check = settings.last_update_check;
            *settings = new;
            save_settings(settings, paths);
        }
        Job::CheckUpdates => run_update_checks(settings, update_cache, paths, events, &cancel, None),
        Job::CheckUpdate(app) => run_update_checks(settings, update_cache, paths, events, &cancel, Some(app)),
        Job::InspectApp(app) => { let info = collect_app_info(&app, paths, None); let _ = events.send(Event::AppInfoReady(info)); }
        Job::Install(app) => {
            if system_package(&app).is_some() {
                let _ = events.send(Event::Finished(app.name.clone(), false, "Для системного пакета Nexora сначала показывает состав изменений и получает ваше подтверждение через окно плана пакета".into()));
            } else if flatpak_ref(&app).is_some() || app.repo.starts_with("flatpak://") {
                let _ = events.send(Event::Progress(app.name.clone(), 0.06, "Проверка официального источника и подготовка Flatpak…".into()));
                let result = if flatpak_ref(&app).is_some() { install_flatpak_ref(&app, paths, events, &cancel) } else { install_flatpak_release(&app, paths, events, &cancel) };
                match result {
                    Ok(message) => { let _ = events.send(Event::Finished(app.name.clone(), true, message)); }
                    Err(error) => { send_log(events, paths, &app.name, error.clone()); let _ = events.send(Event::Finished(app.name.clone(), false, format!("Установка не завершена: {error}"))); }
                }
            } else if binary_release_download(&app).is_some() {
                match install_binary_release(&app, paths, events, &cancel) {
                    Ok(message) => { let _ = events.send(Event::Finished(app.name.clone(), true, message)); }
                    Err(error) => { send_log(events, paths, &app.name, error.clone()); let _ = events.send(Event::Finished(app.name.clone(), false, format!("Установка не завершена: {error}"))); }
                }
            } else {
                let _ = events.send(Event::Progress(app.name.clone(), 0.04, "Проверка источника и получение исходного кода…".into()));
                match sync_source_checkout(&app, paths, &cancel, events) {
                    Ok((branch, revision)) => {
                        send_log(events, paths, &app.name, format!("Используется проверенная ветка {branch} ({revision})"));
                        let _ = events.send(Event::Progress(app.name.clone(), 0.16, "Источник проверен, подготовка сборки…".into()));
                        build_app(&app, paths, settings.native_cpu, events, &cancel);
                    }
                    Err(error) => { send_log(events, paths, &app.name, error.clone()); let _ = events.send(Event::Finished(app.name.clone(), false, format!("Установка не выполнена: {error}"))); }
                }
            }
        }
        Job::Update(app) => {
            if binary_release_download(&app).is_some() {
                let _ = events.send(Event::Progress(app.name.clone(), 0.08, "Проверка официального релиза и загрузка…".into()));
                match install_binary_release(&app, paths, events, &cancel) {
                    Ok(message) => { update_cache.insert(app.name.clone(), false); let _ = events.send(Event::Finished(app.name.clone(), true, message)); }
                    Err(error) => { send_log(events, paths, &app.name, error.clone()); let _ = events.send(Event::Finished(app.name.clone(), false, format!("Обновление не завершено: {error}"))); }
                }
            } else {
                let _ = events.send(Event::Progress(app.name.clone(), 0.08, "Получение обновлений из проверенной ветки…".into()));
                match sync_source_checkout(&app, paths, &cancel, events) {
                    Ok((branch, revision)) => {
                        send_log(events, paths, &app.name, format!("Обновлена проверенная ветка {branch} до {revision}"));
                        if build_app(&app, paths, settings.native_cpu, events, &cancel) { update_cache.insert(app.name.clone(), false); }
                    }
                    Err(error) => { send_log(events, paths, &app.name, error.clone()); let _ = events.send(Event::Finished(app.name.clone(), false, format!("Не удалось обновить программу: {error}"))); }
                }
            }
        }
        Job::Build(app) => {
            let source = paths.app(&app);
            if !source.join(".git").exists() || !source.join("Cargo.toml").is_file() {
                let _ = events.send(Event::Progress(app.name.clone(), 0.08, "Получение проверенной ветки с Cargo.toml…".into()));
                if let Err(error) = sync_source_checkout(&app, paths, &cancel, events) {
                    send_log(events, paths, &app.name, error.clone());
                    let _ = events.send(Event::Finished(app.name.clone(), false, format!("Сборка остановлена: {error}")));
                    return;
                }
            }
            build_app(&app, paths, settings.native_cpu, events, &cancel);
        }
        Job::CleanBuild(app) => {
            let source = paths.app(&app);
            if source.join("Cargo.toml").is_file() {
                let _ = events.send(Event::Progress(app.name.clone(), 0.08, "Очистка предыдущих результатов сборки…".into()));
                let mut command = Command::new("cargo");
                command.args(["clean"]).current_dir(&source);
                if let Err(error) = stream_command(command, &app.name, paths, events, "Очистка предыдущих результатов сборки…", &cancel) {
                    send_log(events, paths, &app.name, error.clone());
                    let _ = events.send(Event::Finished(app.name.clone(), false, format!("Не удалось очистить результаты сборки: {error}")));
                    return;
                }
            }
            if !source.join(".git").exists() {
                if let Err(error) = sync_source_checkout(&app, paths, &cancel, events) {
                    send_log(events, paths, &app.name, error.clone());
                    let _ = events.send(Event::Finished(app.name.clone(), false, format!("Сборка остановлена: {error}")));
                    return;
                }
            }
            build_app(&app, paths, settings.native_cpu, events, &cancel);
        }
        Job::Remove(app) => {
            let Some(target) = removable_hub_binary(paths, &app) else {
                let message = if is_external_catalog_app(&app) {
                    "Это приложение обслуживается Flatpak или системным пакетным менеджером; Nexora не удаляет внешние пакеты и их ярлыки".into()
                } else {
                    "Удаление из карточки доступно только для проверенных программ, установленных самим Hub (файлы других источников Hub не трогает)".into()
                };
                let _ = events.send(Event::Finished(app.name.clone(), false, message));
                return;
            };
            if cancel.is_cancelled() {
                let _ = events.send(Event::Finished(app.name.clone(), false, cancel.reason().into()));
                return;
            }
            // Only Hub-owned files are removed: Bin/<binary> and our marked shortcut/icon.
            // Source trees (Apps/<name>), projects, media, ~/.config and ~/.local/bin are preserved.
            let binary_result = match fs::symlink_metadata(&target) {
                Ok(meta) if meta.is_file() && !meta.file_type().is_symlink() => fs::remove_file(&target).map_err(|e| format!("Не удалось удалить {}: {e}", target.display())),
                Ok(_) => Err(format!("Файл {} не удалён: это не обычный файл или символическая ссылка", target.display())),
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => Ok(()),
                Err(error) => Err(format!("Не удалось проверить {}: {error}", target.display())),
            };
            let shortcut_result = remove_shortcut(&app);
            match (binary_result, shortcut_result) {
                (Ok(()), Ok(())) => { let _ = events.send(Event::Finished(app.name.clone(), true, format!("Программа удалена из каталога Hub: бинарник из {} и ярлык Nexora в меню KDE убраны. Исходники ({}), проекты, настройки, личные файлы и файлы в ~/.local/bin сохранены.", paths.bin.display(), paths.app(&app).display()))); }
                (Err(error), _) => { let _ = events.send(Event::Finished(app.name.clone(), false, format!("Программа не удалена: {error}"))); }
                (_, Err(error)) => { let _ = events.send(Event::Finished(app.name.clone(), false, format!("Бинарник обработан, но ярлык не удалён: {error}"))); }
            }
        }
        Job::Launch(app) => {
            if flatpak_ref(&app).is_some() || app.repo.starts_with("flatpak://") {
                if let Some(app_id) = external_app_id(&app) {
                    let mut command = Command::new("flatpak");
                    command.args(["run", app_id.as_str()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
                    match spawn_reaped(command) {
                        Ok(()) => { let _ = events.send(Event::Finished(app.name.clone(), true, format!("Приложение запущено через flatpak run {app_id}; оно работает независимо от Nexora"))); }
                        Err(error) => { let _ = events.send(Event::Finished(app.name.clone(), false, format!("Не удалось запустить приложение через Flatpak: {error}"))); }
                    }
                    return;
                }
                if !(app.name == "OBS Studio" && flatpak_ref(&app).is_some() && is_executable_file(Path::new("/usr/bin/obs"))) {
                    let _ = events.send(Event::Finished(app.name.clone(), false, "Приложение не найдено среди установленных Flatpak-пакетов этой системы. Проверьте Flatpak или кнопку установки карточки.".into()));
                    return;
                }
            }
            let binary = paths.launch_binary(&app);
            let inspection = inspect_binary_dependencies(&binary);
            let missing = inspection.components.iter().any(|dependency| dependency.status == DependencyStatus::Missing);
            if missing {
                let mut info = collect_app_info(&app, paths, Some(&binary));
                info.dependencies = inspection;
                let _ = events.send(Event::AppInfoReady(info));
                let _ = events.send(Event::Finished(app.name.clone(), false, "Запуск остановлен: не найдены необходимые библиотеки ELF. Откройте сведения о программе для списка библиотек и пакетов".into()));
                return;
            }
            let project = paths.project(&app);
            let _ = fs::create_dir_all(&project);
            let mut command = Command::new(&binary);
            command.current_dir(project).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            match spawn_reaped(command) {
                Ok(()) => { let _ = events.send(Event::Finished(app.name.clone(), true, "Приложение открыто; оно работает независимо от Hub".into())); }
                Err(e) => { let message = format!("Не удалось запустить программу: {e}"); send_log(events, paths, &app.name, format!("{} ({})", message, binary.display())); let _ = events.send(Event::Finished(app.name.clone(), false, message)); }
            }
        }
        Job::LaunchFile(app, file) => {
            let binary = paths.launch_binary(&app);
            let inspection = inspect_binary_dependencies(&binary);
            if inspection.components.iter().any(|dependency| dependency.status == DependencyStatus::Missing) {
                let mut info = collect_app_info(&app, paths, Some(&binary));
                info.dependencies = inspection;
                let _ = events.send(Event::AppInfoReady(info));
                let _ = events.send(Event::Notice("Не удалось открыть файл: сначала проверьте отсутствующие библиотеки в сведениях о программе".into()));
                return;
            }
            let mut command = Command::new(&binary);
            command.arg(&file).current_dir(paths.project(&app)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            match spawn_reaped(command) {
                Ok(()) => { let _ = events.send(Event::Notice(format!("Файл открыт в {}", app.name))); }
                Err(error) => { let _ = events.send(Event::Notice(format!("Не удалось запустить {}: {error}", app.name))); }
            }
        }
        Job::OpenPath(path) => {
            let mut command = Command::new("xdg-open");
            command.arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            let _ = spawn_reaped(command);
        }
        Job::ScanWorkspace => { let _ = events.send(Event::WorkspaceScanned(workspace_items(paths))); }
        Job::CheckSystem => { let _ = events.send(Event::SystemChecked(SystemInfo::collect())); }
        Job::PlanPackage(package, app_name) => {
            let plan = package_install_confirmation(&package, &app_name);
            let _ = events.send(Event::PackagePlanReady(package, plan));
        }
        Job::InstallPackage(confirmation) => {
            // Never cancel or kill a package manager mid-transaction (protects dpkg/pacman DB integrity).
            let never_cancel = CancelSignal { shutdown: &NEVER_CANCELLED, operation: None };
            let package = confirmation.package.as_str();
            let current_plan = match system_install_plan(confirmation.manager, package) {
                Ok(plan) => plan,
                Err(error) => {
                    let _ = events.send(Event::PackageFinished(package.to_string(), false, format!("Не удалось повторно проверить план {}: {error}", confirmation.manager.label())));
                    return;
                }
            };
            if current_plan != confirmation.plan {
                send_log(events, paths, package, format!("План установки изменился после подтверждения. Новый план:\n{current_plan}\n\nУстановка остановлена. Проверьте новый план и подтвердите ещё раз."));
                let _ = events.send(Event::PackageFinished(package.to_string(), false, format!("План установки {package} изменился; ничего не установлено. Проверьте журнал и подтвердите новый план ещё раз.")));
                return;
            }
            let _ = events.send(Event::Notice(format!("Запущен подтверждённый запрос {} на установку {package}…", confirmation.manager.label())));
            let mut command = Command::new("pkexec");
            match confirmation.manager {
                PackageManager::Pacman => { command.args(["pacman", "-S", "--needed", "--noconfirm", package]); }
                PackageManager::Apt => { command.args(["apt-get", "install", "-y", "--no-install-recommends", package]).env("DEBIAN_FRONTEND", "noninteractive"); }
                PackageManager::Dnf => { command.args(["dnf", "install", "-y", package]); }
                PackageManager::Zypper => { command.args(["zypper", "--non-interactive", "install", package]); }
            }
            match stream_command(command, package, paths, events, "Установка системного пакета (вывод отображается в журнале)…", &never_cancel) {
                Ok(()) => { let _ = events.send(Event::PackageFinished(package.to_string(), true, format!("Пакет {package} установлен"))); }
                Err(error) => { let _ = events.send(Event::PackageFinished(package.to_string(), false, format!("Установка {package} не выполнена: {error}. Подробности — в открытом журнале"))); }
            }
        }
        Job::OpenApp(app) => {
            let path = paths.app(&app);
            if !path.exists() { let _ = events.send(Event::Notice(format!("Папка исходников ещё не создана (программа ставится из пакета/релиза или ещё не скачивалась): {}", path.display()))); return; }
            let mut command = Command::new("xdg-open"); command.arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            let _ = spawn_reaped(command);
        }
        Job::OpenProject(app) => {
            let path = paths.project(&app); let _ = fs::create_dir_all(&path);
            let mut command = Command::new("xdg-open"); command.arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            let _ = spawn_reaped(command);
        }
        Job::Shortcut(app) => {
            let message = match create_shortcut(&app, paths) {
                Ok(()) => format!("Ярлык {} создан в меню приложений KDE и запускает программу напрямую, без Hub", app.name),
                Err(error) => format!("Ярлык не обновлён: {error}"),
            };
            let _ = events.send(Event::Notice(message));
        },
        Job::SelfUpdate => {
            let result = (|| -> Result<(), String> {
                if !command_available("cargo") {
                    return Err("Для обновления из исходников нужна команда Cargo. Установите Rust/Cargo, затем повторите попытку; исходники пока не менялись".into());
                }
                let root = update_repo_root()?;
                let local = run_cmd("git", &["rev-parse", "HEAD"], Some(&root))?;
                let _ = events.send(Event::Notice("Загружаю обновления из GitHub и проверяю, что локальные изменения не будут потеряны…".into()));
                let (branch, remote) = checkout_latest_cargo_branch(&root, &cancel, true, None)?;
                let _ = events.send(Event::Log("Nexora".into(), format!("Синхронизирована ветка {branch}: {} → {}", local.trim(), remote)));
                let mut command = Command::new("cargo");
                command.args(["build", "--release"]).current_dir(&root);
                stream_command(command, "Nexora", paths, events, "Сборка обновления Nexora…", &cancel)?;
                if cancel.is_cancelled() { return Err(cancel.reason().into()); }
                let built_executable = root.join("target/release/nexora");
                if !is_executable_file(&built_executable) { return Err("Сборка завершилась без исполняемого файла target/release/nexora".into()); }
                let current_executable = std::env::current_exe().map_err(|error| format!("Не удалось определить запущенный файл: {error}"))?;
                let user_install = dirs::home_dir().map(|home| home.join(".local/bin/nexora"))
                    .ok_or_else(|| "Не удалось определить домашнюю папку пользователя".to_string())?;
                let launch_path = update_install_target(&current_executable, &root, &user_install)?;
                replace_executable(&built_executable, &launch_path)?;
                let _ = events.send(Event::Notice("Обновление собрано и установлено. Перезапускаю Nexora…".into()));
                Command::new(&launch_path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn()
                    .map_err(|error| format!("Обновлённый файл установлен, но Nexora не удалось перезапустить: {error}"))?;
                std::process::exit(0);
            })();
            if let Err(error) = result {
                send_log(events, paths, "Nexora", format!("Обновление не выполнено: {error}"));
                let _ = events.send(Event::Notice(format!("Не удалось обновить Nexora: {error}. Подробности — в журнале Nexora.")));
                let _ = events.send(Event::SelfUpdateCompleted(false));
            }
        }
    }
}

fn color_for(name: &str) -> egui::Color32 {
    match name {
        "NexoraStudio" => egui::Color32::from_rgb(112, 79, 214),
        "NexoraRec" => egui::Color32::from_rgb(224, 83, 76),
        "NexoraFX" => egui::Color32::from_rgb(163, 81, 205),
        "NexoraPlay" => egui::Color32::from_rgb(49, 171, 194),
        "NexoraMusic" => egui::Color32::from_rgb(26, 166, 151),
        "NexoraShot" => egui::Color32::from_rgb(74, 123, 230),
        "NexoraGrab" => egui::Color32::from_rgb(214, 157, 45),
        "NexoraConvert" => egui::Color32::from_rgb(239, 115, 63),
        _ => {
            let palette = [egui::Color32::from_rgb(44, 186, 145), egui::Color32::from_rgb(78, 146, 240), egui::Color32::from_rgb(194, 88, 217), egui::Color32::from_rgb(239, 115, 63), egui::Color32::from_rgb(228, 175, 47), egui::Color32::from_rgb(50, 174, 194)];
            palette[name.bytes().fold(0usize, |sum, b| sum + b as usize) % palette.len()]
        }
    }
}
fn description(name: &str) -> &'static str {
    match name {
        "NexoraStudio" => "Монтаж видео на Rust/egui · ветка main; бинарник kadrix-studio (проект ранее назывался KadrixStudio)",
        "NexoraRec" => "Прежняя запись: старый проект записи экрана (позже превращён в NexoraAssets, затем заглушку)",
        "NexoraFX" => "Прежняя запись: старый аудиоэксперимент (репозиторий позже переименован в NexoraAudio)",
        "NexoraPlay" => "Прежняя запись: старый медиаплеер (репозиторий позже переименован в NexoraColor)",
        "NexoraMusic" => "Музыкальный плеер на GTK4/GStreamer (без эквалайзера); код в ветке arena/11d7579d-nexoramusic, в main только README",
        "NexoraShot" => "Прежняя запись: старый эксперимент (заменён озвучиванием текста NexoraVoice в main)",
        "NexoraGrab" => "Загрузка видео и аудио по ссылке через yt-dlp (GTK 4) · официальный релиз v0.2.0 (x86_64, SHA-256)",
        "NexoraConvert" => "Прежняя запись: старый конвертер (репозиторий переименован в NexoraFonts — изучение шрифтов)",
        "RUSTSTUDIO-IDE" => "IDE для Python и редактирования текста на egui (ветка arena/c73f8233-ruststudio-ide); сейчас верхний коммит не собирается",
        "OBS Studio" => "Запись видео и прямые трансляции · официальный Flatpak из Flathub (com.obsproject.Studio)",
        "VLC" => "Медиаплеер VLC из пакетного репозитория вашего дистрибутива (пакет vlc)",
        "WordCraft" => "Текстовый редактор DOCX · официальный Flatpak-релиз v0.21.0 (MIT OR Apache-2.0)",
        "PdfCraft" => "Работа с PDF · официальный Flatpak-релиз v0.23.2 (MIT OR Apache-2.0)",
        "GridCraft" => "Таблицы XLSX · официальный Flatpak-релиз v0.20.0 (MIT OR Apache-2.0)",
        "DeckCraft" => "Презентации PPTX · официальный Flatpak-релиз v0.20.0 (MIT OR Apache-2.0)",
        "EasyEffects" => "Эквалайзер и звуковые эффекты для PipeWire · официальный Flatpak из Flathub",
        "NexoraBrowser" => "Планируемый standalone браузер на движке Gecko (Firefox ESR) · работающей программы пока нет",
        "NexoraAudio" => "Редактирование существующих аудиофайлов: неразрушающий монтаж без перезаписи оригинала",
        "NexoraFonts" => "Изучение шрифтов: просмотр, сравнение и проверка глифов (ранее NexoraConvert)",
        "NexoraVoice" => "Синтез речи (озвучивание текста): локально через espeak-ng, Piper или RHVoice · ветка main",
        "NexoraColor" => "Будущее назначение NexoraColor пока не решено · карточка сохранена как планируемая",
        _ => "Приложение из каталога Nexora",
    }
}
fn card_icon(ui: &mut egui::Ui, name: &str, texture: Option<&egui::TextureHandle>) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(64.0, 64.0), egui::Sense::hover());
    if let Some(texture) = texture {
        ui.painter().image(texture.id(), rect, egui::Rect::from_min_max(egui::Pos2::ZERO, egui::pos2(1.0, 1.0)), egui::Color32::WHITE);
        return;
    }
    let color = color_for(name);
    ui.painter().rect_filled(rect, 12.0, color);
    let center = rect.center();
    let white = egui::Color32::from_rgb(247, 249, 255);
    let variant = match name {
        "NexoraStudio" => 6,
        "NexoraRec" => 2,
        "NexoraFX" => 8,
        "NexoraPlay" => 7,
        "NexoraMusic" => 9,
        "NexoraShot" => 0,
        "NexoraGrab" => 10,
        "NexoraConvert" => 3,
        _ => (name.bytes().fold(0usize, |sum, b| sum + b as usize) % 6) as u8,
    };
    match variant {
        0 => {
            ui.painter().rect_stroke(rect.shrink(13.0), 7.0, egui::Stroke::new(3.0_f32, white), egui::StrokeKind::Inside);
            ui.painter().circle_stroke(center, 11.0, egui::Stroke::new(3.0_f32, white));
            ui.painter().circle_filled(egui::pos2(rect.right() - 18.0, rect.top() + 18.0), 3.0, white);
        }
        1 => {
            for (i, height) in [15.0, 27.0, 19.0, 32.0, 13.0].iter().enumerate() {
                let x = rect.left() + 15.0 + i as f32 * 8.0;
                ui.painter().line_segment([egui::pos2(x, center.y - *height / 2.0), egui::pos2(x, center.y + *height / 2.0)], egui::Stroke::new(3.0_f32, white));
            }
        }
        2 => {
            ui.painter().circle_stroke(center, 21.0, egui::Stroke::new(4.0_f32, egui::Color32::from_rgb(255, 120, 112)));
            ui.painter().circle_stroke(center, 14.0, egui::Stroke::new(2.0_f32, white));
            ui.painter().circle_filled(center, 6.0, white);
        }
        3 => {
            ui.painter().line_segment([egui::pos2(rect.left() + 17.0, center.y - 7.0), egui::pos2(rect.right() - 16.0, center.y - 7.0)], egui::Stroke::new(3.0_f32, white));
            ui.painter().line_segment([egui::pos2(rect.right() - 16.0, center.y + 7.0), egui::pos2(rect.left() + 17.0, center.y + 7.0)], egui::Stroke::new(3.0_f32, white));
            ui.painter().add(egui::Shape::convex_polygon(vec![egui::pos2(rect.right() - 16.0, center.y - 13.0), egui::pos2(rect.right() - 8.0, center.y - 7.0), egui::pos2(rect.right() - 16.0, center.y - 1.0)], white, egui::Stroke::NONE));
            ui.painter().add(egui::Shape::convex_polygon(vec![egui::pos2(rect.left() + 16.0, center.y + 1.0), egui::pos2(rect.left() + 8.0, center.y + 7.0), egui::pos2(rect.left() + 16.0, center.y + 13.0)], white, egui::Stroke::NONE));
        }
        4 => {
            ui.painter().rect_stroke(rect.shrink(13.0), 4.0, egui::Stroke::new(3.0_f32, white), egui::StrokeKind::Inside);
            for y in [center.y - 9.0, center.y, center.y + 9.0] { ui.painter().line_segment([egui::pos2(rect.left() + 20.0, y), egui::pos2(rect.right() - 20.0, y)], egui::Stroke::new(2.0_f32, white)); }
        }
        5 => {
            let points: Vec<egui::Pos2> = (0..10).map(|i| {
                let angle = i as f32 * std::f32::consts::PI / 5.0 - std::f32::consts::FRAC_PI_2;
                let radius = if i % 2 == 0 { 21.0 } else { 9.0 };
                egui::pos2(center.x + angle.cos() * radius, center.y + angle.sin() * radius)
            }).collect();
            ui.painter().add(egui::Shape::convex_polygon(points, white, egui::Stroke::NONE));
        }
        8 => {
            for (index, x) in [rect.left() + 18.0, center.x, rect.right() - 18.0].iter().enumerate() {
                ui.painter().line_segment([egui::pos2(*x, rect.top() + 15.0), egui::pos2(*x, rect.bottom() - 15.0)], egui::Stroke::new(3.0_f32, egui::Color32::from_rgb(216, 224, 250)));
                let knob_y = [center.y - 8.0, center.y + 9.0, center.y - 1.0][index];
                ui.painter().circle_filled(egui::pos2(*x, knob_y), 5.0, egui::Color32::from_rgb(95, 244, 217));
            }
        }
        9 => {
            ui.painter().circle_stroke(center, 22.0, egui::Stroke::new(3.0_f32, white));
            ui.painter().circle_stroke(center, 14.0, egui::Stroke::new(2.0_f32, egui::Color32::from_rgb(206, 255, 249)));
            ui.painter().circle_filled(center, 4.0, white);
            ui.painter().line_segment([egui::pos2(center.x + 4.0, center.y + 4.0), egui::pos2(rect.right() - 8.0, rect.bottom() - 8.0)], egui::Stroke::new(2.0_f32, white));
        }
        10 => {
            let rocket = vec![egui::pos2(center.x, rect.top() + 8.0), egui::pos2(center.x + 10.0, center.y + 8.0), egui::pos2(center.x + 6.0, center.y + 14.0), egui::pos2(center.x - 6.0, center.y + 14.0), egui::pos2(center.x - 10.0, center.y + 8.0)];
            ui.painter().add(egui::Shape::convex_polygon(rocket, white, egui::Stroke::NONE));
            ui.painter().circle_filled(egui::pos2(center.x, center.y - 4.0), 3.0, color);
            ui.painter().line_segment([egui::pos2(center.x, center.y + 15.0), egui::pos2(center.x, rect.bottom() - 10.0)], egui::Stroke::new(3.0_f32, white));
            ui.painter().add(egui::Shape::convex_polygon(vec![egui::pos2(center.x - 8.0, rect.bottom() - 17.0), egui::pos2(center.x, rect.bottom() - 8.0), egui::pos2(center.x + 8.0, rect.bottom() - 17.0)], white, egui::Stroke::NONE));
        }
        7 => {
            ui.painter().circle_stroke(center, 20.0, egui::Stroke::new(3.0_f32, white));
            ui.painter().add(egui::Shape::convex_polygon(vec![egui::pos2(center.x - 6.0, center.y - 10.0), egui::pos2(center.x + 11.0, center.y), egui::pos2(center.x - 6.0, center.y + 10.0)], white, egui::Stroke::NONE));
        }
        6 => {
            ui.painter().rect_stroke(rect.shrink(12.0), 5.0, egui::Stroke::new(3.0_f32, white), egui::StrokeKind::Inside);
            for y in [rect.top() + 17.0, rect.bottom() - 17.0] {
                ui.painter().circle_filled(egui::pos2(rect.left() + 17.0, y), 2.3, white);
                ui.painter().circle_filled(egui::pos2(rect.right() - 17.0, y), 2.3, white);
            }
            ui.painter().add(egui::Shape::convex_polygon(vec![egui::pos2(center.x - 5.0, center.y - 9.0), egui::pos2(center.x + 9.0, center.y), egui::pos2(center.x - 5.0, center.y + 9.0)], white, egui::Stroke::NONE));
        }
        _ => {}
    }
}

#[derive(Clone)]
struct WorkspaceItem { path: PathBuf, kind: String, size: u64, modified: Option<std::time::SystemTime> }
fn is_media_project_file(path: &Path) -> bool {
    matches!(path.extension().and_then(|value| value.to_str()).unwrap_or("").to_ascii_lowercase().as_str(), "mp4" | "mov" | "mkv" | "webm" | "avi" | "wav" | "flac" | "mp3" | "ogg" | "m4a" | "nsp" | "nexora" | "kdenlive" | "mlt" | "prproj")
}
const MAX_WORKSPACE_SCAN_ITEMS_PER_GROUP: usize = 500;
const MAX_WORKSPACE_SCAN_VISITS_PER_GROUP: usize = 3500;
fn collect_workspace_files(root: &Path, kind: &str, depth: usize, result: &mut Vec<WorkspaceItem>, visited: &mut usize) {
    if depth > 3 || result.len() >= MAX_WORKSPACE_SCAN_ITEMS_PER_GROUP || *visited >= MAX_WORKSPACE_SCAN_VISITS_PER_GROUP { return; }
    let Ok(entries) = fs::read_dir(root) else { return; };
    for entry in entries.flatten() {
        if result.len() >= MAX_WORKSPACE_SCAN_ITEMS_PER_GROUP || *visited >= MAX_WORKSPACE_SCAN_VISITS_PER_GROUP { break; }
        *visited += 1;
        let path = entry.path();
        let Some(name) = path.file_name().and_then(|value| value.to_str()) else { continue; };
        if name.starts_with('.') || matches!(name, "target" | "build" | "node_modules") { continue; }
        if path.is_dir() { collect_workspace_files(&path, kind, depth + 1, result, visited); }
        else if path.is_file() && (kind != "Проект" || is_media_project_file(&path)) {
            let metadata = fs::metadata(&path).ok();
            result.push(WorkspaceItem { path, kind: kind.to_string(), size: metadata.as_ref().map(|meta| meta.len()).unwrap_or(0), modified: metadata.and_then(|meta| meta.modified().ok()) });
        }
    }
}
fn workspace_items(paths: &AppPaths) -> Vec<WorkspaceItem> {
    let mut items = Vec::new();
    let mut projects = Vec::new();
    let mut project_visits = 0usize;
    if let Ok(entries) = fs::read_dir(&paths.projects) {
        for entry in entries.flatten().take(MAX_WORKSPACE_SCAN_VISITS_PER_GROUP).filter(|entry| entry.path().is_dir()) {
            if projects.len() >= MAX_WORKSPACE_SCAN_ITEMS_PER_GROUP || project_visits >= MAX_WORKSPACE_SCAN_VISITS_PER_GROUP { break; }
            project_visits += 1;
            let path = entry.path();
            let metadata = fs::metadata(&path).ok();
            projects.push(WorkspaceItem { path: path.clone(), kind: "Проект".into(), size: 0, modified: metadata.and_then(|meta| meta.modified().ok()) });
            collect_workspace_files(&path, "Проект", 0, &mut projects, &mut project_visits);
        }
    }
    let mut recordings = Vec::new();
    let mut recording_visits = 0usize;
    collect_workspace_files(&paths.media.join("Recordings"), "Запись экрана", 0, &mut recordings, &mut recording_visits);
    let mut audio = Vec::new();
    let mut audio_visits = 0usize;
    collect_workspace_files(&paths.media.join("Audio"), "Аудиозапись", 0, &mut audio, &mut audio_visits);
    items.extend(projects);
    items.extend(recordings);
    items.extend(audio);
    items.sort_by(|a, b| b.modified.cmp(&a.modified));
    items.truncate(60);
    items
}
fn operation_install_succeeded(ok: bool, status: &str) -> bool {
    ok && status.starts_with("Установка завершена")
}
fn human_size(bytes: u64) -> String {
    if bytes >= 1_073_741_824 { format!("{:.1} ГБ", bytes as f64 / 1_073_741_824.0) }
    else if bytes >= 1_048_576 { format!("{:.1} МБ", bytes as f64 / 1_048_576.0) }
    else if bytes >= 1024 { format!("{:.0} КБ", bytes as f64 / 1024.0) }
    else { format!("{bytes} Б") }
}
fn relative_time(time: Option<std::time::SystemTime>) -> String {
    match time.and_then(|value| value.elapsed().ok()) {
        Some(age) if age.as_secs() < 3600 => format!("{} мин назад", (age.as_secs() / 60).max(1)),
        Some(age) if age.as_secs() < 86_400 => format!("{} ч назад", age.as_secs() / 3600),
        Some(age) => format!("{} дн назад", age.as_secs() / 86_400),
        None => "время неизвестно".into(),
    }
}
#[derive(Clone, Default)]
struct ToolStatus { name: String, package: String, available: bool }
#[derive(Clone, Default)]
struct SystemInfo { cpu: String, gpu: String, memory: String, disk: String, vaapi: String, wayland: String, pipewire: String, tools: Vec<ToolStatus> }
impl SystemInfo {
    fn collect() -> Self {
        let cpu = fs::read_to_string("/proc/cpuinfo").ok().and_then(|text| text.lines().find_map(|line| {
            if line.starts_with("model name") || line.starts_with("Model name") { line.split_once(':').map(|(_, value)| value.trim().to_string()) } else { None }
        })).unwrap_or_else(|| "Не удалось определить процессор".into());
        let gpu = Command::new("lspci").arg("-nn").output().ok().and_then(|output| String::from_utf8(output.stdout).ok()).and_then(|text| text.lines().find(|line| line.contains("VGA compatible controller") || line.contains("3D controller") || line.contains("Display controller")).map(|line| line.split_once(": ").map(|(_, value)| value.to_string()).unwrap_or_else(|| line.to_string()))).unwrap_or_else(|| "Графический адаптер не определён".into());
        let memory = fs::read_to_string("/proc/meminfo").ok().and_then(|text| text.lines().find_map(|line| line.strip_prefix("MemTotal:").and_then(|value| value.split_whitespace().next()?.parse::<u64>().ok()))).map(|kb| format!("{} ГБ ОЗУ", (kb as f64 / 1_048_576.0).round())).unwrap_or_else(|| "Не удалось определить ОЗУ".into());
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let disk = Command::new("df").args(["-h", "--output=size,used,avail,pcent"]).arg(&home).output().ok().and_then(|output| String::from_utf8(output.stdout).ok()).and_then(|text| text.lines().nth(1).map(str::trim).map(str::to_string)).unwrap_or_else(|| "Не удалось определить диск".into());
        let wayland = if std::env::var_os("WAYLAND_DISPLAY").is_some() { "Wayland активен" } else { "Wayland не обнаружен" }.to_string();
        let pipewire = if command_exists("pactl") && Command::new("pactl").arg("info").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success()) { "PipeWire / PulseAudio активен" } else { "PipeWire не обнаружен" }.to_string();
        let vaapi = if Path::new("/dev/dri/renderD128").exists() {
            if command_exists("vainfo") && Command::new("vainfo").args(["--display", "drm", "--device", "/dev/dri/renderD128"]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success()) { "VA-API работает на /dev/dri/renderD128".to_string() }
            else { "Устройство /dev/dri/renderD128 найдено; проверка VA-API не пройдена".to_string() }
        } else { "Устройство VA-API не найдено".to_string() };
        let tools = [("Flatpak", "flatpak"), ("ffmpeg", "ffmpeg"), ("ffprobe", "ffmpeg"), ("wf-recorder", "wf-recorder"), ("pactl", "libpulse"), ("yt-dlp", "yt-dlp"), ("espeak-ng", "espeak-ng"), ("cargo", "rust"), ("gh", "github-cli")].into_iter().map(|(name, package)| ToolStatus { name: name.into(), package: package.into(), available: command_exists(if name == "Flatpak" { "flatpak" } else { name }) }).collect();
        Self { cpu, gpu, memory, disk, vaapi, wayland, pipewire, tools }
    }
}
fn command_exists(name: &str) -> bool {
    Command::new("sh").arg("-c").arg(format!("command -v {name} >/dev/null 2>&1")).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success())
}
fn brand_mark(ui: &mut egui::Ui) {
    // Vector version of the standalone Hub icon (assets/brand/nexora-hub.png/svg): four colored launcher tiles.
    let (rect, _) = ui.allocate_exact_size(egui::vec2(32.0, 32.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 7.0, egui::Color32::from_rgb(25, 36, 62));
    let cell = 11.0_f32;
    let gap = 3.0_f32;
    let x0 = rect.left() + (rect.width() - (2.0_f32 * cell + gap)) / 2.0_f32;
    let y0 = rect.top() + (rect.height() - (2.0_f32 * cell + gap)) / 2.0_f32;
    for (dx, dy, col) in [
        (0.0_f32, 0.0_f32, egui::Color32::from_rgb(56, 189, 248)),
        (cell + gap, 0.0_f32, egui::Color32::from_rgb(52, 211, 153)),
        (0.0_f32, cell + gap, egui::Color32::from_rgb(167, 139, 250)),
        (cell + gap, cell + gap, egui::Color32::from_rgb(251, 191, 36)),
    ] {
        painter.rect_filled(egui::Rect::from_min_size(egui::pos2(x0 + dx, y0 + dy), egui::vec2(cell, cell)), 3.0_f32, col);
    }
}

struct Nexora {
    settings: Settings,
    paths: AppPaths,
    package_manager: Option<PackageManager>,
    states: HashMap<String, AppState>,
    jobs: Sender<Job>,
    events: Receiver<Event>,
    event_sender: Sender<Event>,
    page: usize,
    logs: HashMap<String, VecDeque<String>>,
    log_bytes: HashMap<String, usize>,
    pending_packages: HashSet<String>,
    icons: HashMap<String, Option<egui::TextureHandle>>,
    show_logs: Option<String>,
    app_info: Option<AppInfo>,
    confirm_package: Option<PackageInstallConfirmation>,
    add_repo: String,
    add_name: String,
    add_binary: String,
    add_dialog_open: bool,
    search: String,
    notice: String,
    self_update: bool,
    self_update_busy: bool,
    update_check: UpdateCheckUi,
    system_info: SystemInfo,
    system_checked: bool,
    system_check_pending: bool,
    workspace_cache: Vec<WorkspaceItem>,
    workspace_scanned: bool,
    workspace_loading: bool,
    shutdown: Arc<AtomicBool>,
    operations: Arc<OperationRegistry>,
}
impl Nexora {
    fn new(cc: &eframe::CreationContext<'_>, jobs: Sender<Job>, events: Receiver<Event>, event_sender: Sender<Event>, paths: AppPaths, shutdown: Arc<AtomicBool>, operations: Arc<OperationRegistry>) -> Self {
        let mut settings = load_settings(&paths);
        let package_manager = available_package_managers().first().copied();
        paths.ensure();
        for app in &settings.apps { let _ = fs::create_dir_all(paths.project(app)); }
        save_settings(&settings, &paths);
        let mut fonts = egui::FontDefinitions::default();
        if let Ok(data) = fs::read("/usr/share/fonts/noto/NotoSans-Regular.ttf").or_else(|_| fs::read("/usr/share/fonts/TTF/DejaVuSans.ttf")) {
            fonts.font_data.insert("nexora_cyrillic".into(), egui::FontData::from_owned(data).into());
            fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "nexora_cyrillic".into());
            fonts.families.entry(egui::FontFamily::Monospace).or_default().push("nexora_cyrillic".into());
        }
        egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
        cc.egui_ctx.set_fonts(fonts);
        if settings.apps.is_empty() { settings = Settings::default(); save_settings(&settings, &paths); }
        Self { settings, paths, package_manager, states: HashMap::new(), jobs, events, event_sender, page: 0, logs: HashMap::new(), log_bytes: HashMap::new(), pending_packages: HashSet::new(), icons: HashMap::new(), show_logs: None, app_info: None, confirm_package: None, add_repo: String::new(), add_name: String::new(), add_binary: String::new(), add_dialog_open: false, search: String::new(), notice: String::new(), self_update: false, self_update_busy: false, update_check: UpdateCheckUi::default(), system_info: SystemInfo::default(), system_checked: false, system_check_pending: false, workspace_cache: Vec::new(), workspace_scanned: false, workspace_loading: false, shutdown, operations }
    }
    fn enqueue_job(&mut self, job: Job) -> bool {
        let operation_name = job.operation_app_name().map(str::to_string);
        if let Some(name) = &operation_name {
            if self.operations.begin(name).is_none() {
                self.notice = format!("Для {name} уже выполняется установка или обновление");
                return false;
            }
        }
        match self.jobs.try_send(job) {
            Ok(()) => true,
            Err(crossbeam_channel::TrySendError::Full(_)) => {
                if let Some(name) = operation_name { self.operations.finish(&name); }
                self.notice = "Очередь фоновых задач заполнена; попробуйте позже".into(); false
            }
            Err(crossbeam_channel::TrySendError::Disconnected(_)) => {
                if let Some(name) = operation_name { self.operations.finish(&name); }
                self.notice = "Фоновый обработчик уже остановлен".into(); false
            }
        }
    }
    fn request_package_confirmation(&mut self, package: &str, app_name: &str) {
        if !self.pending_packages.insert(package.to_string()) { return; }
        if self.enqueue_job(Job::PlanPackage(package.to_string(), app_name.to_string())) {
            self.notice = format!("Рассчитываю план {} для пакета {package}…", self.package_manager.map(PackageManager::label).unwrap_or("пакетного менеджера"));
        } else { self.pending_packages.remove(package); }
    }
    fn request_update_check(&mut self, only: Option<AppEntry>) {
        if self.update_check.running {
            self.notice = "Проверка обновлений уже выполняется".into();
            return;
        }
        let single = only.is_some();
        let apps: Vec<AppEntry> = match only.as_ref() {
            Some(app) => self.settings.apps.iter().find(|item| item.name == app.name && item.repo == app.repo)
                .filter(|item| catalog_install_enabled(item) && !is_external_catalog_app(item) && !is_archived_catalog_app(item) && source_branch(item).is_some() && self.states.get(&item.name).is_some_and(|state| state.installed))
                .cloned().into_iter().collect(),
            None => self.settings.apps.iter().filter(|item| catalog_install_enabled(item) && !is_external_catalog_app(item) && !is_archived_catalog_app(item) && source_branch(item).is_some() && self.states.get(&item.name).is_some_and(|state| state.installed)).cloned().collect(),
        };
        if apps.is_empty() {
            self.notice = if single { "Эта программа не отмечена как установленная".into() } else { "Нет установленных программ для проверки".into() };
            return;
        }
        let total = apps.len();
        let names = apps.iter().map(|app| app.name.clone()).collect::<Vec<_>>();
        let job = match only { Some(app) => Job::CheckUpdate(app), None => Job::CheckUpdates };
        if self.enqueue_job(job) {
            self.update_check = UpdateCheckUi { running: true, completed: 0, total, current: String::new() };
            for name in names {
                let state = self.states.entry(name).or_default();
                state.update_checking = true;
                state.update_error = None;
            }
            self.notice = format!("Проверяю обновления для {total} программ…");
        }
    }
    fn start_self_update_check(&mut self) {
        if self.self_update_busy { return; }
        self.self_update_busy = true;
        self.notice = "Проверяю только ветку Nexora на GitHub…".into();
        let events = self.event_sender.clone();
        let paths = self.paths.clone();
        let shutdown = self.shutdown.clone();
        let started = thread::Builder::new().name("nexora-update-check".into()).spawn(move || {
            match check_nexora_update(&shutdown) {
                Ok((branch, update)) => {
                    let _ = events.send(Event::SelfUpdateChecked(update));
                    let message = if update {
                        format!("Для Nexora доступно обновление из {branch}. Нажмите «Обновить и перезапустить Nexora», чтобы скачать, собрать и установить его автоматически.")
                    } else {
                        format!("Nexora актуальна ({branch}).")
                    };
                    let _ = events.send(Event::Notice(message));
                }
                Err(error) => {
                    send_log(&events, &paths, "Nexora", format!("Проверка обновления не выполнена: {error}"));
                    let _ = events.send(Event::Notice(format!("Не удалось проверить обновление Nexora: {error}. Подробности — в журнале Nexora.")));
                }
            }
            let _ = events.send(Event::SelfUpdateCheckCompleted);
        });
        if let Err(error) = started {
            self.self_update_busy = false;
            let message = format!("Не удалось запустить проверку Nexora: {error}");
            send_log(&self.event_sender, &self.paths, "Nexora", message.clone());
            self.notice = message;
        }
    }
    fn load_icon(&mut self, ctx: &egui::Context, app: &AppEntry) -> Option<egui::TextureHandle> {
        if let Some(icon) = self.icons.get(&app.name) { return icon.clone(); }
        let path = self.paths.app(app).join("assets/icon.png");
        let image = if let Some(bytes) = bundled_icon_bytes(app) {
            image::load_from_memory(bytes).ok()
        } else {
            fs::metadata(&path).ok().filter(|metadata| metadata.len() <= 8 * 1024 * 1024)
                .and_then(|_| image::image_dimensions(&path).ok())
                .filter(|(width, height)| *width <= 2048 && *height <= 2048)
                .and_then(|_| image::open(&path).ok())
        };
        let decoded = image.map(|image| {
            let rgba = image.thumbnail(256, 256).to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            ctx.load_texture(format!("icon:{}", app.name), egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()), egui::TextureOptions::LINEAR)
        });
        if self.icons.len() >= 64 {
            if let Some(oldest) = self.icons.keys().next().cloned() { self.icons.remove(&oldest); }
        }
        self.icons.insert(app.name.clone(), decoded.clone());
        decoded
    }
    fn add_app(&mut self) {
        let repo = self.add_repo.trim().trim_end_matches('/').trim_end_matches(".git").to_string();
        if repo.starts_with("https://") && !repo.starts_with("https://github.com/") { self.notice = "Укажите ссылку GitHub или формат owner/repo".into(); return; }
        if !repo.starts_with("https://") && repo.split('/').count() != 2 { self.notice = "Формат репозитория: owner/repo".into(); return; }
        let short = repo.rsplit('/').next().unwrap_or("").to_string();
        if short.is_empty() { self.notice = "Введите ссылку на репозиторий GitHub".into(); return; }
        let url = if repo.starts_with("https://") { format!("{repo}.git") } else { format!("https://github.com/{repo}.git") };
        if self.add_binary.trim().is_empty() { self.notice = "Укажите точное имя исполняемого файла из проверенной документации; Nexora не угадывает executable".into(); return; }
        let binary = self.add_binary.trim().to_string();
        if binary.is_empty() || !binary.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_') {
            self.notice = "Имя исполняемого файла может содержать только латинские буквы, цифры, дефис и подчёркивание".into(); return;
        }
        let name = if self.add_name.trim().is_empty() { short.clone() } else { self.add_name.trim().to_string() };
        let name = name.chars().filter(|c| !c.is_control()).collect::<String>();
        if name.trim().is_empty() { self.notice = "Введите название приложения".into(); return; }
        let app = AppEntry { name, repo: url, binary, availability: CatalogAvailability::SourceUnverified };
        if self.settings.apps.iter().any(|item| item.repo == app.repo) { self.notice = "Это приложение уже есть в каталоге".into(); return; }
        if self.settings.apps.iter().any(|item| item.binary == app.binary) { self.notice = "Приложение с таким именем исполняемого файла уже добавлено".into(); return; }
        if self.settings.apps.iter().any(|item| safe_folder(&item.name) == safe_folder(&app.name)) { self.notice = "Название совпадает по имени папки с другой программой; выберите другое".into(); return; }
        self.settings.apps.push(app); save_settings(&self.settings, &self.paths);
        self.notice = "Приложение добавлено; источник не проверен, установка и запуск заблокированы".into();
        self.page = 0;
        self.add_dialog_open = false;
    }
    fn filtered(&self, app: &AppEntry) -> bool {
        let query = self.search.to_lowercase();
        query.is_empty() || app.name.to_lowercase().contains(query.as_str()) || description(&app.name).to_lowercase().contains(query.as_str())
    }
    fn app_card(&mut self, ui: &mut egui::Ui, app: AppEntry) {
        let state = self.states.get(&app.name).cloned().unwrap_or_default();
        let palette = launcher_ui::Palette::dark();
        let availability = catalog_availability(&app);
        let install_enabled = catalog_install_enabled(&app);
        let package_pending = system_package(&app).is_some_and(|package| self.pending_packages.contains(package));
        let source_exists = source_branch(&app).is_some() && self.paths.app(&app).join("Cargo.toml").is_file();
        let display_name = app.name.strip_prefix("Nexora").filter(|suffix| !suffix.is_empty())
            .map(|suffix| format!("Nexora {suffix}")).unwrap_or_else(|| app.name.clone());
        let texture = self.load_icon(ui.ctx(), &app);
        let card = egui::Frame::new()
            .fill(palette.raised)
            .stroke(egui::Stroke::new(1.0_f32, palette.line))
            .corner_radius(10.0)
            .inner_margin(14.0)
            .show(ui, |ui| {
                // Cards use the width assigned by the responsive grid. A hard minimum
                // here used to make narrow columns overflow and visually collide.
                ui.set_width(ui.available_width());
                ui.horizontal(|ui| {
                    card_icon(ui, &app.name, texture.as_ref());
                    ui.add_space(12.0);
                    ui.vertical(|ui| {
                        ui.set_width((ui.available_width() - 28.0).max(0.0));
                        ui.horizontal(|ui| {
                            ui.add(egui::Label::new(egui::RichText::new(&display_name).size(18.0).strong().color(palette.ink)).truncate());
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                ui.menu_button(egui::RichText::new(egui_phosphor::regular::DOTS_THREE_OUTLINE_VERTICAL).size(18.0), |ui| {
                                    if ui.button("Информация о программе").clicked() { let _ = self.enqueue_job(Job::InspectApp(app.clone())); ui.close_menu(); }
                                    if ui.add_enabled(state.installed && !state.busy && catalog_launch_enabled(&app), egui::Button::new("Запустить")).clicked() { let _ = self.enqueue_job(Job::Launch(app.clone())); ui.close_menu(); }
                                    if ui.add_enabled(state.installed && !state.busy && install_enabled && source_branch(&app).is_some() && !self.update_check.running, egui::Button::new("Проверить обновление")).clicked() { self.request_update_check(Some(app.clone())); ui.close_menu(); }
                                    if ui.add_enabled(source_exists && !state.busy && install_enabled, egui::Button::new("Пересобрать с нуля")).clicked() { if self.enqueue_job(Job::CleanBuild(app.clone())) { let state = self.states.entry(app.name.clone()).or_default(); state.busy = true; state.error = false; state.status = "Очистка и компиляция Rust (Release)…".into(); } ui.close_menu(); }
                                    if ui.button("Открыть папку исходников").clicked() { let _ = self.enqueue_job(Job::OpenApp(app.clone())); ui.close_menu(); }
                                    if ui.button("Открыть папку проектов").clicked() { let _ = self.enqueue_job(Job::OpenProject(app.clone())); ui.close_menu(); }
                                    if ui.add_enabled(state.installed && catalog_launch_enabled(&app) && !is_external_catalog_app(&app), egui::Button::new("Создать ярлык в меню приложений")).clicked() { if self.enqueue_job(Job::Shortcut(app.clone())) { self.notice = "Создаётся ярлык приложения…".into(); } ui.close_menu(); }
                                    if ui.button("Показать журнал").clicked() { self.show_logs = Some(app.name.clone()); ui.close_menu(); }
                                    if ui.add_enabled(!state.busy && state.installed && removable_hub_binary(&self.paths, &app).is_some(), egui::Button::new("Удалить программу")).clicked() { if self.enqueue_job(Job::Remove(app.clone())) { let state = self.states.entry(app.name.clone()).or_default(); state.busy = true; state.error = false; state.status = "Удаление программы…".into(); } ui.close_menu(); }
                                    if let Some(url) = official_source_url(&app) {
                                        ui.separator();
                                        let label = if is_archived_catalog_app(&app) { "Репозиторий под новым именем ↗" } else { "Официальный источник ↗" };
                                        if ui.button(label).clicked() { let _ = self.enqueue_job(Job::OpenPath(PathBuf::from(url))); ui.close_menu(); }
                                    }
                                    if let Some(url) = official_install_guide(&app) {
                                        let label = if app.name == "RUSTSTUDIO-IDE" { "Падение CI этой ветки ↗" } else if flatpak_ref(&app).is_some() { "Страница в Flathub ↗" } else { "Страница релиза ↗" };
                                        if ui.button(label).clicked() { let _ = self.enqueue_job(Job::OpenPath(PathBuf::from(url))); ui.close_menu(); }
                                    }
                                });
                            });
                        });
                        ui.add(egui::Label::new(egui::RichText::new(description(&app.name)).size(12.0).color(palette.muted)).wrap());
                    });
                });

                ui.add_space(12.0);
                ui.horizontal_wrapped(|ui| {
                    let status = catalog_status_label(&app, state.installed);
                    let status_color = if state.installed { egui::Color32::from_rgb(104, 207, 144) }
                        else if availability == CatalogAvailability::InDevelopment || availability == CatalogAvailability::SourceUnverified { egui::Color32::from_rgb(241, 181, 94) }
                        else { palette.accent };
                    egui::Frame::new().fill(palette.sunken).corner_radius(5.0).inner_margin(egui::Margin::symmetric(8, 4)).show(ui, |ui| {
                        ui.label(egui::RichText::new(status).size(11.0).strong().color(status_color));
                    });
                    let source_label = catalog_source_kind_label(&app);
                    ui.label(egui::RichText::new(source_label).size(11.0).color(palette.muted));
                    if state.update && install_enabled { ui.label(egui::RichText::new("Есть обновление").size(11.0).strong().color(egui::Color32::from_rgb(248, 160, 69))); }
                });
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
                if state.update_checking { ui.add(egui::ProgressBar::new(0.45).animate(true).text("Проверка обновлений…")); }
                if let Some(error) = &state.update_error {
                    ui.label(egui::RichText::new(error).size(11.0).color(palette.danger));
                }
                let reason = catalog_block_reason(&app);
                if !reason.is_empty() && !state.error {
                    ui.add(egui::Label::new(egui::RichText::new(&reason).size(11.5).color(egui::Color32::from_rgb(224, 195, 135))).wrap());
                }
                if state.error {
                    ui.add(egui::Label::new(egui::RichText::new(&state.status).size(11.5).color(palette.danger)).wrap());
                    ui.add(egui::Label::new(egui::RichText::new("Подробный журнал: меню «…» → «Показать журнал»").size(10.5).color(palette.muted)).wrap());
                }
                ui.add_space(10.0);
                let (label, enabled, job) = if state.busy || package_pending {
                    ("Подготовка…", false, None)
                } else if is_archived_catalog_app(&app) {
                    ("Прежняя запись", false, None)
                } else if availability == CatalogAvailability::Planned {
                    ("Планируется", false, None)
                } else if availability == CatalogAvailability::InDevelopment {
                    ("В разработке", false, None)
                } else if availability == CatalogAvailability::BrokenUpstream {
                    ("Сборка ветки сломана", false, None)
                } else if availability == CatalogAvailability::SourceUnverified {
                    ("Источник не проверен", false, None)
                } else if availability == CatalogAvailability::UnsupportedArchitecture {
                    ("Недоступно для этой архитектуры", false, None)
                } else if state.update && install_enabled {
                    ("Обновить", true, Some(Job::Update(app.clone())))
                } else if state.installed {
                    ("Открыть", catalog_launch_enabled(&app), Some(Job::Launch(app.clone())))
                } else if source_exists {
                    ("Собрать", install_enabled, Some(Job::Build(app.clone())))
                } else if install_enabled {
                    ("Установить", true, Some(Job::Install(app.clone())))
                } else { ("Недоступно", false, None) };
                let button_width = ui.available_width();
                let button = egui::Button::new(egui::RichText::new(label).size(13.0).strong())
                    .min_size(egui::vec2(button_width, 38.0))
                    .fill(if enabled { palette.action } else { palette.sunken })
                    .corner_radius(6.0);
                if ui.add_enabled(enabled, button).clicked() {
                    if let Some(job) = job {
                        if let Job::Install(ref installing) = job {
                            if let Some(package) = system_package(installing) {
                                self.request_package_confirmation(package, &installing.name);
                            } else {
                                let status = if flatpak_download(installing).is_some() { "Загрузка официального Flatpak с прогрессом…" } else { "Получение исходников и сборка…" };
                                if self.enqueue_job(job) {
                                    let state = self.states.entry(app.name.clone()).or_default();
                                    state.busy = true; state.error = false; state.status = status.into();
                                }
                            }
                        } else {
                            let is_build_job = matches!(&job, &Job::Update(_) | &Job::Build(_));
                            if self.enqueue_job(job) && is_build_job {
                                let state = self.states.entry(app.name.clone()).or_default();
                                state.busy = true; state.error = false; state.status = "Сборка программы…".into();
                            }
                        }
                    }
                }
            });
        if card.response.hovered() {
            ui.painter().rect_stroke(card.response.rect, 10.0, egui::Stroke::new(1.0_f32, palette.accent), egui::StrokeKind::Inside);
        }
        ui.add_space(10.0);
    }
    fn app_grid(&mut self, ui: &mut egui::Ui, apps: Vec<AppEntry>) {
        if apps.is_empty() {
            ui.label(egui::RichText::new("Здесь пока пусто.").size(13.0).color(egui::Color32::from_rgb(135, 135, 137)));
            return;
        }
        // Keep a readable maximum card width. Two columns are used on desktop;
        // smaller windows switch to one column instead of squeezing card content.
        ui.set_max_width(960.0);
        let columns = if ui.available_width() >= 760.0 { 2 } else { 1 };
        ui.columns(columns, |uis| {
            for (index, app) in apps.into_iter().enumerate() {
                self.app_card(&mut uis[index % columns], app);
            }
        });
    }
    fn section_title(ui: &mut egui::Ui, title: &str, count: usize) {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(title).strong().size(16.0).color(egui::Color32::from_rgb(242, 241, 238)));
            ui.label(egui::RichText::new(format!("{count}")).size(12.0).color(egui::Color32::from_rgb(135, 135, 137)));
        });
        ui.add_space(10.0);
    }
    fn add_dialog(&mut self, ctx: &egui::Context) {
        let mut open = self.add_dialog_open;
        let mut submitted = false;
        egui::Window::new("Добавить приложение из GitHub")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .default_width(520.0)
            .show(ctx, |ui| {
                ui.label(egui::RichText::new("Добавленные вручную источники остаются непроверенными: установка, сборка и запуск будут заблокированы до подтверждения репозитория и способа установки.").color(egui::Color32::from_rgb(160, 167, 180)));
                ui.add_space(12.0);
                ui.label("Репозиторий (owner/repo или HTTPS-ссылка)"); ui.text_edit_singleline(&mut self.add_repo);
                ui.add_space(8.0); ui.label("Название приложения"); ui.text_edit_singleline(&mut self.add_name);
                ui.add_space(8.0); ui.label("Имя исполняемого файла"); ui.text_edit_singleline(&mut self.add_binary);
                ui.add_space(12.0);
                if ui.add(egui::Button::new("Добавить в каталог").fill(egui::Color32::from_rgb(45, 88, 154))).clicked() { submitted = true; }
            });
        self.add_dialog_open = open && !submitted;
        if submitted { self.add_app(); }
    }
    fn workspace_card(&mut self, ui: &mut egui::Ui, item: WorkspaceItem) {
        let studio = self.settings.apps.iter().find(|app| app.name == "NexoraStudio").cloned();
        let player = self.settings.apps.iter().find(|app| app.name == "NexoraPlay").cloned();
        let title = item.path.file_name().and_then(|name| name.to_str()).unwrap_or("Файл").to_string();
        egui::Frame::group(ui.style()).fill(egui::Color32::from_rgb(21, 25, 34)).stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(40, 48, 66))).corner_radius(10.0).inner_margin(13.0).show(ui, |ui| {
            ui.horizontal(|ui| {
                let glyph = if item.kind == "Аудиозапись" { egui_phosphor::regular::WAVEFORM } else if item.kind == "Запись экрана" { egui_phosphor::regular::VIDEO_CAMERA } else { egui_phosphor::regular::FOLDER_OPEN };
                ui.label(egui::RichText::new(glyph).size(24.0).color(egui::Color32::from_rgb(107, 174, 247)));
                ui.vertical(|ui| {
                    ui.label(egui::RichText::new(title).strong().color(egui::Color32::from_rgb(237, 241, 249)));
                    ui.label(egui::RichText::new(format!("{} · {} · {}", item.kind, human_size(item.size), relative_time(item.modified))).small().color(egui::Color32::from_rgb(147, 157, 176)));
                });
            });
            ui.add_space(5.0);
            ui.label(egui::RichText::new(item.path.display().to_string()).small().color(egui::Color32::from_rgb(107, 173, 196)));
            ui.add_space(9.0);
            ui.horizontal_wrapped(|ui| {
                if ui.add_enabled(studio.as_ref().is_some_and(|app| catalog_launch_enabled(app)), egui::Button::new(format!("{} Открыть в NexoraStudio", egui_phosphor::regular::FILM_REEL))).clicked() {
                    if let Some(app) = studio.clone() {
                        if is_executable_file(&self.paths.launch_binary(&app)) { let _ = self.enqueue_job(Job::LaunchFile(app, item.path.clone())); }
                        else { self.notice = "Сначала установите NexoraStudio".into(); }
                    }
                }
                if ui.add_enabled(player.as_ref().is_some_and(|app| catalog_launch_enabled(app)), egui::Button::new(format!("{} Воспроизвести в NexoraPlay", egui_phosphor::regular::PLAY))).clicked() {
                    if let Some(app) = player.clone() {
                        if is_executable_file(&self.paths.launch_binary(&app)) { let _ = self.enqueue_job(Job::LaunchFile(app, item.path.clone())); }
                        else { self.notice = "Сначала установите NexoraPlay".into(); }
                    }
                }
                if ui.button(format!("{} Показать в папке", egui_phosphor::regular::FOLDER_OPEN)).clicked() {
                    let parent = if item.path.is_dir() { item.path.clone() } else { item.path.parent().unwrap_or(Path::new(".")).to_path_buf() };
                    let _ = self.enqueue_job(Job::OpenPath(parent));
                }
            });
        });
    }
    fn workspace_page(&mut self, ui: &mut egui::Ui) {
        ui.add_space(10.0);
        let mut refresh = false;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("МОИ ФАЙЛЫ И ПРОЕКТЫ").strong().size(13.0).color(egui::Color32::from_rgb(157, 166, 183)));
            refresh = ui.button(format!("{} Обновить список", egui_phosphor::regular::ARROW_CLOCKWISE)).clicked();
        });
        ui.label(egui::RichText::new("Проекты, записи экрана и аудиофайлы из рабочего пространства Nexora.").small().color(egui::Color32::from_rgb(145, 155, 173)));
        ui.add_space(10.0);
        if (refresh || !self.workspace_scanned) && !self.workspace_loading {
            if self.enqueue_job(Job::ScanWorkspace) { self.workspace_loading = true; }
        }
        if refresh { self.notice = "Обновление списка файлов…".into(); }
        let mut items = self.workspace_cache.clone();
        if !self.search.trim().is_empty() {
            let query = self.search.to_lowercase();
            items.retain(|item| item.path.to_string_lossy().to_lowercase().contains(query.as_str()));
        }
        if items.is_empty() {
            let message = if self.workspace_loading { "Сканирование проектов и медиафайлов…" } else { "Пока нет проектов или записей. Файлы появятся в ~/Nexora/Projects и ~/Nexora/Media." };
            ui.label(egui::RichText::new(message).color(egui::Color32::GRAY));
        }
        let columns = if ui.available_width() >= 620.0 { 2 } else { 1 };
        ui.columns(columns, |uis| { for (index, item) in items.into_iter().enumerate() { self.workspace_card(&mut uis[index % columns], item); } });
    }
    fn system_page(&mut self, ui: &mut egui::Ui) {
        if !self.system_checked && !self.system_check_pending {
            if self.enqueue_job(Job::CheckSystem) { self.system_check_pending = true; }
        }
        ui.add_space(10.0);
        let mut refresh = false;
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new("СИСТЕМА LINUX").strong().size(13.0).color(egui::Color32::from_rgb(157, 166, 183)));
            refresh = ui.button(format!("{} Проверить систему", egui_phosphor::regular::ARROW_CLOCKWISE)).clicked();
        });
        if refresh && !self.system_check_pending {
            if self.enqueue_job(Job::CheckSystem) { self.system_check_pending = true; self.notice = "Проверка системы выполняется в фоне…".into(); }
        }
        ui.add_space(9.0);
        if !self.system_checked { ui.label(egui::RichText::new("Сбор сведений о системе выполняется в фоне…").small().color(egui::Color32::GRAY)); }
        egui::Frame::group(ui.style()).fill(egui::Color32::from_rgb(21, 25, 34)).stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(40, 48, 66))).corner_radius(10.0).inner_margin(15.0).show(ui, |ui| {
            ui.label(egui::RichText::new(format!("Процессор: {}", self.system_info.cpu)).strong());
            ui.label(format!("Графика: {}", self.system_info.gpu));
            ui.add_space(4.0);
            ui.label(format!("{} · Диск: {}", self.system_info.memory, self.system_info.disk));
            ui.label(format!("{} · {} · {}", self.system_info.vaapi, self.system_info.wayland, self.system_info.pipewire));
        });
        ui.add_space(12.0);
        let query = self.search.to_lowercase();
        let tools: Vec<ToolStatus> = self.system_info.tools.iter().filter(|tool| query.is_empty() || tool.name.contains(query.as_str()) || tool.package.contains(query.as_str())).cloned().collect();
        Self::section_title(ui, "СИСТЕМНЫЕ ЗАВИСИМОСТИ", tools.len());
        let columns = 2;
        ui.columns(columns, |uis| {
            for (index, tool) in tools.into_iter().enumerate() {
                egui::Frame::group(uis[index % columns].style()).fill(egui::Color32::from_rgb(21, 25, 34)).inner_margin(10.0).show(&mut uis[index % columns], |ui| {
                    ui.horizontal(|ui| {
                        let (icon, color, state) = if tool.available { (egui_phosphor::regular::CHECK_CIRCLE, egui::Color32::from_rgb(88, 207, 142), "Установлено") } else { (egui_phosphor::regular::WARNING_CIRCLE, egui::Color32::from_rgb(242, 166, 76), "Не установлено") };
                        ui.label(egui::RichText::new(icon).size(20.0).color(color));
                        ui.vertical(|ui| { ui.label(egui::RichText::new(&tool.name).strong()); ui.label(egui::RichText::new(format!("{} · {state}", tool.package)).small().color(color)); });
                        let pending = self.pending_packages.contains(&tool.package);
                        let manager = self.package_manager;
                        let package_supported = manager.is_some() && (tool.package == "flatpak" || manager == Some(PackageManager::Pacman));
                        if !tool.available && package_supported && ui.add_enabled(!pending, egui::Button::new(if pending { "Устанавливается…" } else { "Установить" })).clicked() {
                            self.request_package_confirmation(&tool.package, &tool.name);
                        }
                    });
                });
            }
        });
        ui.add_space(8.0);
        ui.label(egui::RichText::new("Flatpak можно установить через доступный пакетный менеджер. Список остальных инструментов содержит пакетные имена Arch/CachyOS; для них Nexora не подставляет неподтверждённые имена в другой дистрибутив.").small().color(egui::Color32::GRAY));
    }
    fn architecture_page(&mut self, ui: &mut egui::Ui) {
        ui.add_space(16.0);
        ui.label(egui::RichText::new("АРХИТЕКТУРА NEXORA").size(13.0).strong().color(egui::Color32::from_rgb(156, 167, 186)));
        ui.add_space(12.0);
        let entries = [("Apps", &self.paths.apps, "Исходный код установленных приложений"), ("Bin", &self.paths.bin, "Быстрые исполняемые файлы релизных сборок"), ("Projects", &self.paths.projects, "Проекты пользователя для приложений Nexora"), ("Media", &self.paths.media, "Записи экрана и звука"), ("Config", &self.paths.config, "Реестр приложений и настройки Nexora"), ("Logs", &self.paths.logs, "Журналы сборок и обновлений")];
        for (name, path, explanation) in entries {
            egui::Frame::group(ui.style()).fill(egui::Color32::from_rgb(20, 23, 31)).stroke(egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(43, 49, 63))).corner_radius(9.0).inner_margin(14.0).show(ui, |ui| {
                ui.horizontal(|ui| { ui.label(egui::RichText::new(egui_phosphor::regular::FOLDER_OPEN).size(21.0).color(egui::Color32::from_rgb(91, 160, 230))); ui.vertical(|ui| { ui.label(egui::RichText::new(name).strong()); ui.label(egui::RichText::new(explanation).small().color(egui::Color32::GRAY)); ui.label(egui::RichText::new(path.display().to_string()).small().monospace().color(egui::Color32::from_rgb(109, 183, 202))); }); ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if ui.button("Открыть").clicked() { let _ = self.jobs.try_send(Job::OpenPath(path.to_path_buf())); } }); });
            });
            ui.add_space(8.0);
        }
        ui.label(egui::RichText::new("Новые установки хранятся в ~/.local/share/nexora. Старые папки (~/Nexora, ~/NexoraApps, ~/KadrixStudio, ~/NexoraStudio) не перемещаются и не удаляются; старые apps.json/settings.json только читаются, если новых файлов ещё нет.").small().color(egui::Color32::GRAY));
    }
    fn settings_page(&mut self, ui: &mut egui::Ui) {
        ui.add_space(16.0);
        egui::Frame::group(ui.style()).inner_margin(20.0).show(ui, |ui| {
            ui.set_max_width(720.0);
            ui.heading("Настройки Nexora"); ui.add_space(12.0);
            let auto_changed = ui.checkbox(&mut self.settings.auto_check_updates, "Автоматически проверять обновления установленных программ").changed();
            if auto_changed {
                if self.enqueue_job(Job::SaveSettings(self.settings.clone())) {
                    save_settings(&self.settings, &self.paths);
                    self.notice = if self.settings.auto_check_updates { "Автоматическая проверка обновлений включена".into() } else { "Автоматическая проверка отключена; ручная проверка доступна".into() };
                }
            }
            ui.label("Интервал автоматической проверки GitHub");
            ui.add_enabled(self.settings.auto_check_updates, egui::Slider::new(&mut self.settings.auto_check_seconds, 300..=3600).suffix(" сек"));
            ui.checkbox(&mut self.settings.native_cpu, "Оптимизировать сборки для процессора (target-cpu=native)");
            ui.add_space(14.0);
            if ui.button("Сохранить настройки").clicked() { save_settings(&self.settings, &self.paths); let _ = self.enqueue_job(Job::SaveSettings(self.settings.clone())); self.notice = "Настройки сохранены".into(); }
            ui.add_space(16.0);
            ui.separator();
            ui.label(egui::RichText::new("Дополнительно").strong());
            ui.add_space(8.0);
            ui.horizontal_wrapped(|ui| {
                if ui.button("Проверить систему").clicked() { self.page = 3; }
                if ui.button("Папки Nexora").clicked() { self.page = 4; }
                if ui.button("Добавить программу из GitHub").clicked() { self.page = 0; self.add_dialog_open = true; }
                let check_label = if self.self_update_busy { "Идёт обновление…" } else { "Проверить наличие обновления" };
                if ui.add_enabled(!self.self_update_busy, egui::Button::new(check_label)).clicked() {
                    self.start_self_update_check();
                }
                let update_label = if self.self_update_busy { "Обновляю и перезапускаю Nexora…" } else { "Обновить и перезапустить Nexora" };
                if ui.add_enabled(!self.self_update_busy, egui::Button::new(update_label).fill(egui::Color32::from_rgb(49, 77, 128))).clicked() {
                    if self.enqueue_job(Job::SelfUpdate) {
                        self.self_update_busy = true;
                        self.notice = "Получаю обновления GitHub, собираю программу и перезапущу её после установки…".into();
                    }
                }
            });
            ui.label(egui::RichText::new("Одно нажатие: безопасно синхронизирует Git-ветку, собирает релиз и заменяет установленный файл. Cargo требуется; локальные отслеживаемые изменения не перезаписываются.").small().color(egui::Color32::GRAY));
        });
    }
}
impl Drop for Nexora {
    fn drop(&mut self) { self.shutdown.store(true, Ordering::Release); }
}
impl eframe::App for Nexora {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let palette = launcher_ui::apply(ctx);
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Scanned(mut states) => {
                    for (name, previous) in &self.states {
                        if let Some(current) = states.get_mut(name) {
                            if previous.busy { current.busy = true; current.progress = previous.progress; current.status = previous.status.clone(); }
                            if previous.error { current.error = true; current.status = previous.status.clone(); }
                            if previous.update_checking { current.update_checking = true; }
                            if previous.update_error.is_some() { current.update_error = previous.update_error.clone(); }
                        }
                    }
                    self.states = states;
                }
                Event::UpdateCheckStarted { apps, total } => {
                    self.update_check = UpdateCheckUi { running: true, completed: 0, total, current: String::new() };
                    for name in apps {
                        let state = self.states.entry(name).or_default();
                        state.update_checking = true;
                        state.update_error = None;
                    }
                }
                Event::UpdateCheckProgress { app, completed, total } => {
                    self.update_check.completed = completed;
                    self.update_check.total = total;
                    if !app.is_empty() { self.update_check.current = app; }
                }
                Event::UpdateCheckResult { app, update, error } => {
                    let state = self.states.entry(app).or_default();
                    state.update_checking = false;
                    if let Some(update) = update { state.update = update; }
                    state.update_error = error;
                }
                Event::UpdateCheckFinished { timestamp, checked, total, errors } => {
                    self.settings.last_update_check = Some(timestamp);
                    self.update_check.running = false;
                    self.update_check.completed = checked;
                    self.update_check.total = total;
                    self.update_check.current.clear();
                    for state in self.states.values_mut() { state.update_checking = false; }
                    self.notice = if total == 0 {
                        "Нет установленных программ для проверки обновлений".into()
                    } else if errors == 0 {
                        format!("Проверка завершена: проверено {checked} из {total} программ, ошибок нет")
                    } else {
                        format!("Проверка завершена: проверено {checked} из {total}; ошибок: {errors}. Подробности указаны в карточках программ и журнале")
                    };
                }
                Event::AppInfoReady(info) => { self.app_info = Some(info); }
                Event::Log(app, line) => {
                    if !self.logs.contains_key(&app) && self.logs.len() >= 32 {
                        if let Some(oldest) = self.logs.keys().next().cloned() { self.logs.remove(&oldest); self.log_bytes.remove(&oldest); }
                    }
                    let bytes = line.len();
                    let total = self.log_bytes.entry(app.clone()).or_default();
                    *total = (*total).saturating_add(bytes);
                    let lines = self.logs.entry(app).or_default();
                    lines.push_back(line);
                    while lines.len() > 700 || *total > 256 * 1024 {
                        if let Some(removed) = lines.pop_front() { *total = (*total).saturating_sub(removed.len()); } else { break; }
                    }
                }
                Event::Progress(app, progress, status) => { let state = self.states.entry(app).or_default(); state.busy = true; state.error = false; state.progress = progress; state.status = status; }
                Event::Finished(app, ok, status) => {
                    self.operations.finish(&app);
                    self.icons.remove(&app);
                    let state = self.states.entry(app.clone()).or_default();
                    state.busy = false; state.progress = if ok { 1.0 } else { 0.0 }; state.error = !ok; state.status = status.clone();
                    if operation_install_succeeded(ok, &status) { state.installed = true; state.update = false; state.update_error = None; }
                    if status.starts_with("Программа удалена") { state.installed = false; state.update = false; }
                    self.notice = status; let _ = self.enqueue_job(Job::Scan);
                }
                Event::SelfUpdateChecked(update) => self.self_update = update,
                Event::SelfUpdateCheckCompleted => self.self_update_busy = false,
                Event::SelfUpdateCompleted(update) => { self.self_update = update; self.self_update_busy = false; },
                Event::WorkspaceScanned(items) => { self.workspace_cache = items; self.workspace_scanned = true; self.workspace_loading = false; },
                Event::SystemChecked(info) => { self.system_info = info; self.system_checked = true; self.system_check_pending = false; },
                Event::PackagePlanReady(package, result) => {
                    self.pending_packages.remove(&package);
                    match result {
                        Ok(confirmation) => self.confirm_package = Some(confirmation),
                        Err(error) => self.notice = error,
                    }
                }
                Event::PackageFinished(package, success, message) => {
                    self.pending_packages.remove(&package);
                    self.states.remove(&package);
                    self.system_checked = false;
                    self.notice = message;
                    if success {
                        if let Some(app) = self.app_info.as_ref().map(|info| info.app.clone()) { let _ = self.enqueue_job(Job::InspectApp(app)); }
                    }
                    let _ = self.enqueue_job(Job::Scan);
                },
                Event::Notice(message) => self.notice = message,
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::K) && i.modifiers.ctrl) { ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("search_apps"))); }
        let has_active_work = self.states.values().any(|state| state.busy);
        ctx.request_repaint_after(if has_active_work { Duration::from_millis(120) } else { Duration::from_secs(1) });
        egui::TopBottomPanel::top("nexora_topbar")
            .frame(egui::Frame::new().fill(palette.background).inner_margin(egui::Margin::symmetric(22, 11)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let title = match self.page {
                        0 => "Программы",
                        1 => "Мои файлы и проекты",
                        2 => "Настройки Nexora",
                        3 => "Система Linux",
                        4 => "Папки Nexora",
                        _ => "Программы",
                    };
                    ui.label(egui::RichText::new(title).size(20.0).strong().color(palette.ink));
                    ui.add_space(18.0);
                    ui.label(egui::RichText::new(egui_phosphor::regular::MAGNIFYING_GLASS).size(16.0).color(palette.muted));
                    let search_width = (ui.available_width() * 0.42).clamp(220.0, 440.0);
                    let search = egui::TextEdit::singleline(&mut self.search)
                        .id(egui::Id::new("search_apps"))
                        .hint_text("Поиск приложений, проектов и действий…  Ctrl+K")
                        .desired_width(search_width)
                        .margin(egui::Margin::symmetric(12, 9));
                    ui.add(search);
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        let pending_updates = self.settings.apps.iter().filter(|app| catalog_install_enabled(app) && self.states.get(&app.name).is_some_and(|state| state.update && !state.busy)).cloned().collect::<Vec<_>>();
                        let updates = pending_updates.len();
                        if updates == 0 {
                            ui.label(egui::RichText::new("Всё актуально").small().color(egui::Color32::from_rgb(126, 190, 157)));
                        } else if ui.add(egui::Button::new(format!("{} Обновить всё · {updates}", egui_phosphor::regular::LIGHTNING)).fill(palette.action)).clicked() {
                            for app in pending_updates {
                                if self.enqueue_job(Job::Update(app.clone())) {
                                    let state = self.states.entry(app.name.clone()).or_default(); state.busy = true; state.error = false; state.status = "Обновление…".into();
                                }
                            }
                        }
                    });
                });
            });
        egui::TopBottomPanel::bottom("status_bar").frame(egui::Frame::new().fill(egui::Color32::from_rgb(14, 16, 21)).inner_margin(egui::Margin::symmetric(16, 7))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("СТАТУС ИСТОЧНИКА УКАЗАН В КАЖДОЙ КАРТОЧКЕ · ПРОЕКТЫ И МЕДИА ХРАНЯТСЯ ОТДЕЛЬНО").size(10.0).color(egui::Color32::from_rgb(135, 135, 137)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.label(egui::RichText::new(format!("{} приложений", self.settings.apps.len())).small().color(egui::Color32::GRAY)); });
            });
        });
        egui::SidePanel::left("nexora_sidebar").exact_width(218.0).resizable(false)
            .frame(egui::Frame::new().fill(palette.background).inner_margin(egui::Margin::symmetric(14, 20)))
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    brand_mark(ui);
                    ui.vertical(|ui| {
                        ui.spacing_mut().item_spacing.y = 0.0;
                        ui.label(egui::RichText::new("NEXORA").size(17.0).strong().color(palette.ink));
                        ui.label(egui::RichText::new("РАБОЧЕЕ ПРОСТРАНСТВО").size(8.0).color(palette.faint));
                    });
                });
                ui.add_space(28.0);
                ui.label(egui::RichText::new("МОИ ИНСТРУМЕНТЫ").monospace().size(9.0).color(palette.faint));
                ui.add_space(8.0);
                for (page, icon, label) in [
                    (0, egui_phosphor::regular::SQUARES_FOUR, "Программы"),
                    (1, egui_phosphor::regular::FOLDER_OPEN, "Мои файлы и проекты"),
                    (2, egui_phosphor::regular::GEAR, "Настройки"),
                ] {
                    if launcher_ui::nav_button(ui, palette, icon, label, self.page == page).clicked() { self.page = page; }
                }
                ui.add_space(18.0);
                ui.separator();
                ui.add_space(14.0);
                ui.label(egui::RichText::new("СИСТЕМА И ДАННЫЕ").monospace().size(9.0).color(palette.faint));
                ui.add_space(8.0);
                for (page, icon, label) in [
                    (3, egui_phosphor::regular::CPU, "Система Linux"),
                    (4, egui_phosphor::regular::FOLDER_SIMPLE, "Папки Nexora"),
                ] {
                    if launcher_ui::nav_button(ui, palette, icon, label, self.page == page).clicked() { self.page = page; }
                }
                ui.with_layout(egui::Layout::bottom_up(egui::Align::Min), |ui| {
                    ui.label(egui::RichText::new("Dolphin остаётся файловым менеджером. Nexora хранит только ярлыки и проекты приложений.").size(10.0).color(palette.faint));
                    ui.add_space(8.0);
                    ui.separator();
                    ui.add_space(8.0);
                    ui.label(egui::RichText::new("Свободные инструменты для творчества.").size(11.0).color(palette.muted));
                });
            });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(egui::Color32::from_rgb(13, 15, 20)).inner_margin(egui::Margin::symmetric(24, 14))).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                if !self.notice.is_empty() { ui.add(egui::Label::new(egui::RichText::new(&self.notice).small().color(egui::Color32::from_rgb(114, 187, 224))).wrap()); ui.add_space(5.0); }
                let mut installed = Vec::new();
                let mut available = Vec::new();
                let mut development = Vec::new();
                let mut planned = Vec::new();
                let mut broken = Vec::new();
                let mut unverified = Vec::new();
                let mut unsupported = Vec::new();
                let mut archived = Vec::new();
                for app in self.settings.apps.iter().filter(|app| self.filtered(app)) {
                    if is_archived_catalog_app(app) { archived.push(app.clone()); continue; }
                    let is_installed = self.states.get(&app.name).is_some_and(|state| state.installed);
                    match catalog_availability(app) {
                        CatalogAvailability::Available if is_installed => installed.push(app.clone()),
                        CatalogAvailability::Available => available.push(app.clone()),
                        CatalogAvailability::InDevelopment => development.push(app.clone()),
                        CatalogAvailability::Planned => planned.push(app.clone()),
                        CatalogAvailability::BrokenUpstream => broken.push(app.clone()),
                        CatalogAvailability::UnsupportedArchitecture => unsupported.push(app.clone()),
                        CatalogAvailability::SourceUnverified => unverified.push(app.clone()),
                    }
                }
                match self.page {
                    0 => {
                        ui.label(egui::RichText::new("Устанавливаются только приложения с проверенным официальным источником и подтверждённым бинарником. Планируемые, невлитые в main и временно не собирающиеся приложения сохранены с конкретной причиной блокировки.").size(13.0).color(egui::Color32::from_rgb(173, 172, 170)));
                        ui.add_space(10.0);
                        ui.horizontal_wrapped(|ui| {
                            let last_check = self.settings.last_update_check
                                .map(|timestamp| relative_time(Some(std::time::UNIX_EPOCH + Duration::from_secs(timestamp))))
                                .unwrap_or_else(|| "ещё не выполнялась".into());
                            ui.label(egui::RichText::new(format!("Обновления проверялись: {last_check}")).size(11.0).color(egui::Color32::from_rgb(135, 135, 137)));
                            if ui.add_enabled(!self.update_check.running, egui::Button::new(format!("{} Проверить обновления", egui_phosphor::regular::ARROW_CLOCKWISE))).clicked() {
                                self.request_update_check(None);
                            }
                            if ui.button(format!("{} Добавить приложение", egui_phosphor::regular::PLUS)).clicked() { self.add_dialog_open = true; }
                        });
                        if self.update_check.running {
                            let fraction = if self.update_check.total == 0 { 0.0 } else { self.update_check.completed as f32 / self.update_check.total as f32 };
                            let current = if self.update_check.current.is_empty() { "Подготовка…".into() } else { format!("Проверяется: {}", self.update_check.current) };
                            ui.add(egui::ProgressBar::new(fraction).animate(true).text(format!("{current} · {}/{}", self.update_check.completed, self.update_check.total)));
                        }
                        ui.add_space(18.0);
                        let mut shown = false;
                        for (title, apps) in [
                            ("Установленные", installed),
                            ("Доступно для установки", available),
                            ("В разработке", development),
                            ("Планируется", planned),
                            ("Сборка ветки сломана в исходниках", broken),
                            ("Источник не проверен", unverified),
                            ("Недоступно для этой архитектуры", unsupported),
                            ("Прежние карточки из старых настроек (сохранены, не ставятся)", archived),
                        ] {                            if apps.is_empty() { continue; }
                            if shown { ui.add_space(20.0); }
                            Self::section_title(ui, title, apps.len());
                            self.app_grid(ui, apps);
                            shown = true;
                        }
                        if !shown {
                            ui.add_space(28.0);
                            ui.label(egui::RichText::new("Ничего не найдено").size(24.0).strong().color(egui::Color32::from_rgb(242, 241, 238)));
                            ui.label(egui::RichText::new("Измените поисковый запрос или добавьте карточку приложения.").size(13.0).color(egui::Color32::from_rgb(173, 172, 170)));
                        }
                    }
                    1 => self.workspace_page(ui),
                    2 => self.settings_page(ui),
                    3 => self.system_page(ui),
                    4 => self.architecture_page(ui),
                    _ => self.settings_page(ui),
                }
            });
        });
        if self.add_dialog_open { self.add_dialog(ctx); }
        if let Some(info) = self.app_info.clone() {
            let mut open = true;
            egui::Window::new(format!("Информация о программе — {}", info.app.name)).open(&mut open).default_size([700.0, 620.0]).resizable(true).show(ctx, |ui| {
                ui.heading("Источник и статус");
                ui.label(egui::RichText::new(catalog_status_label(&info.app, self.states.get(&info.app.name).is_some_and(|st| st.installed))).strong());
                ui.label(format!("Запись repo: {}", if info.app.repo.is_empty() { "не задан (планируемая карточка)" } else { &info.app.repo }));
                ui.label(format!("Настроенный бинарник: {}", if info.app.binary.is_empty() { "не назначен" } else { &info.app.binary }));
                if let Some(url) = official_source_url(&info.app) { ui.label(format!("Официальный источник: {url}")); }
                if let Some(license) = official_license(&info.app) { ui.label(format!("Лицензия (upstream): {license}")); }
                let reason = catalog_block_reason(&info.app);
                if !reason.is_empty() { ui.add(egui::Label::new(egui::RichText::new(reason).small().color(egui::Color32::from_rgb(238, 195, 116))).wrap()); }
                ui.add_space(10.0);
                ui.separator();
                ui.heading("Размеры");
                ui.label("Размер исполняемого файла — основной бинарник программы. Установленные файлы — только файлы, размещённые Nexora (бинарник, ярлык и значок); пользовательские проекты, медиа и записи не учитываются. Это отдельные показатели, их нельзя складывать: бинарник входит в установленные файлы, а сборка может содержать ту же программу.");
                let show_size = |ui: &mut egui::Ui, title: &str, measure: &SizeMeasure| {
                    let value = measure.bytes.map(human_size).unwrap_or_else(|| "Неизвестно".into());
                    ui.horizontal_wrapped(|ui| {
                        ui.strong(title);
                        ui.label(value);
                        if let Some(reason) = &measure.reason { ui.label(egui::RichText::new(format!("— {reason}")).small().color(egui::Color32::from_rgb(166, 173, 188))); }
                    });
                };
                show_size(ui, "Исполняемый файл:", &info.executable);
                show_size(ui, "Установленные файлы программы:", &info.installed_files);
                show_size(ui, "Исходники (без .git и target):", &info.source_files);
                show_size(ui, "Git-метаданные:", &info.git_metadata);
                show_size(ui, "Результаты сборки (target):", &info.build_output);
                ui.add_space(12.0);
                ui.separator();
                ui.heading("Известные системные компоненты");
                ui.label("Список неполный: показаны прямые ELF-библиотеки, а плагины, динамическая загрузка и транзитивные зависимости могут отсутствовать. Общие библиотеки обслуживают несколько программ; их полный размер нельзя приписывать одной программе или суммировать повторно.");
                if let Some(note) = &info.dependencies.note { ui.label(egui::RichText::new(note).small().color(egui::Color32::from_rgb(156, 168, 190))); }
                egui::ScrollArea::vertical().max_height(260.0).show(ui, |ui| {
                    if info.dependencies.components.is_empty() { ui.label("Сведения о библиотеках недоступны."); }
                    for dependency in &info.dependencies.components {
                        let (status, color) = match dependency.status {
                            DependencyStatus::Available => ("Доступен", egui::Color32::from_rgb(95, 211, 147)),
                            DependencyStatus::Missing => ("Не найден", egui::Color32::from_rgb(245, 133, 112)),
                            DependencyStatus::Unknown => ("Не удалось проверить", egui::Color32::from_rgb(238, 184, 87)),
                        };
                        ui.horizontal_wrapped(|ui| {
                            ui.label(egui::RichText::new(status).color(color));
                            ui.strong(&dependency.component);
                            ui.label(format!("({}) — {}", dependency.library, dependency.purpose));
                            if let Some(package) = &dependency.package { ui.label(egui::RichText::new(format!("Подсказка для Arch/CachyOS: {package}")).small()); }
                        });
                    }
                    if !info.dependencies.packages.is_empty() {
                        ui.separator();
                        ui.strong("Подсказки пакетов Arch/CachyOS");
                        for package in &info.dependencies.packages {
                            ui.horizontal_wrapped(|ui| {
                                let installed = if !package.checked { "не удалось проверить" } else if package.installed { "установлен" } else { "не найден" };
                                ui.label(format!("{} — {installed}", package.name));
                                if let Some(size) = &package.installed_size { ui.label(format!("размер системного пакета: {size}")); }
                                let has_missing = info.dependencies.components.iter().any(|dependency| dependency.status == DependencyStatus::Missing && dependency.package.as_deref() == Some(package.name.as_str()));
                                let pending = self.pending_packages.contains(&package.name);
                                let can_install_here = self.package_manager == Some(PackageManager::Pacman);
                                if has_missing && !package.installed && can_install_here && ui.add_enabled(!pending, egui::Button::new(if pending { "Установка…" } else { "Установить пакет…" })).clicked() {
                                    self.request_package_confirmation(&package.name, &info.app.name);
                                }
                            });
                        }
                    }
                });
            });
            if !open { self.app_info = None; }
        }
        if let Some(confirmation) = self.confirm_package.clone() {
            let mut open = true;
            egui::Window::new("Подтверждение установки системного пакета").open(&mut open).collapsible(false).resizable(false).show(ctx, |ui| {
                ui.label(format!("Установить пакет {} для программы {}?", confirmation.package, confirmation.app_name));
                ui.label(format!("План {}, рассчитанный сейчас:", confirmation.manager.label()));
                egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| { ui.label(egui::RichText::new(&confirmation.plan).monospace()); });
                ui.label("После подтверждения Nexora повторно сверит план и только при его совпадении запросит административное подтверждение через pkexec. Системные пакеты не удаляются вместе с приложением.");
                ui.horizontal(|ui| {
                    if ui.button("Установить пакет").clicked() {
                        if self.enqueue_job(Job::InstallPackage(confirmation.clone())) {
                            self.pending_packages.insert(confirmation.package.clone());
                            self.show_logs = Some(confirmation.package.clone());
                        }
                        self.confirm_package = None;
                    }
                    if ui.button("Отмена").clicked() { self.confirm_package = None; }
                });
            });
            if !open { self.confirm_package = None; }
        }
        if let Some(name) = self.show_logs.clone() {
            let mut open = true;
            egui::Window::new(format!("Журнал сборки — {name}")).open(&mut open).default_size([760.0, 470.0]).show(ctx, |ui| {
                egui::ScrollArea::vertical().stick_to_bottom(true).show(ui, |ui| {
                    for line in self.logs.get(&name).into_iter().flatten() { ui.label(egui::RichText::new(line).monospace().size(12.0)); }
                });
            });
            if !open { self.show_logs = None; }
        }
    }
}
#[cfg(test)]
#[path = "size_dependency_tests.rs"]
mod size_dependency_tests;

fn main() -> eframe::Result<()> {
    let paths = AppPaths::new();
    paths.ensure();
    let (jobs_tx, jobs_rx) = bounded(32);
    let (events_tx, events_rx) = bounded(1024);
    let worker_paths = paths.clone();
    let ui_events = events_tx.clone();
    let shutdown = Arc::new(AtomicBool::new(false));
    let worker_shutdown = shutdown.clone();
    let operations = Arc::new(OperationRegistry::default());
    let worker_operations = operations.clone();
    thread::Builder::new().name("nexora-worker".into()).spawn(move || worker(jobs_rx, events_tx, worker_paths, worker_shutdown, worker_operations)).expect("Не удалось запустить обработчик приложений");
    let icon_image = image::load_from_memory(HUB_ICON_PNG)
        .expect("Не удалось загрузить значок Nexora Hub").to_rgba8();
    let (icon_width, icon_height) = icon_image.dimensions();
    let window_icon = egui::IconData { rgba: icon_image.into_raw(), width: icon_width, height: icon_height };
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default()
            .with_inner_size([1200.0, 760.0])
            .with_min_inner_size([800.0, 600.0])
            .with_title("Nexora")
            .with_app_id("nexora")
            .with_icon(Arc::new(window_icon)),
        ..Default::default()
    };
    eframe::run_native("Nexora", options, Box::new(move |cc| Ok(Box::new(Nexora::new(cc, jobs_tx, events_rx, ui_events, paths, shutdown, operations)))))
}

#[cfg(test)]
mod tests {
    use super::{
        archived_repo_target, build_desktop_entry, build_process_error_summary, bundled_icon_bytes,
        catalog_availability, catalog_block_reason, catalog_install_enabled, catalog_launch_enabled,
        catalog_status_label, description, explain_git_fetch_error, external_flatpak_id,
        find_built_binary, flatpak_download, flatpak_ref, install_executables_atomically,
        install_executables_atomically_with, is_archived_catalog_app, is_executable_file,
        is_safe_binary_name, migrate_saved_apps, operation_install_succeeded, official_license,
        official_source_url, parse_cargo_metadata_bin_names, pinned_branch, redact_git_credentials,
        removable_hub_binary, remove_shortcut_in, replace_executable, safe_folder, sha256_file,
        stream_command, system_package, source_branch, verify_and_install_binary_file,
        verify_git_source_refs, AppEntry, AppPaths, CancelSignal, CatalogAvailability, OperationRegistry,
        Settings, NEVER_CANCELLED, GRAB_RELEASE_URL, GRAB_RELEASE_SHA256, GRAB_REPO, RUSTSTUDIO_BINARY,
        RUSTSTUDIO_BRANCH, RUSTSTUDIO_REPO, STUDIO_BRANCH, HUB_ICON_PNG, STUDIO_REPO, VOICE_REPO,
        binary_release_download, update_install_target, hub_shortcut_locations,
    };
    use std::{
        fs,
        path::{Path, PathBuf},
        sync::atomic::{AtomicBool, AtomicUsize, Ordering},
        time::{Duration, SystemTime, UNIX_EPOCH},
    };

    static TEST_COUNTER: AtomicUsize = AtomicUsize::new(0);

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap_or_default().as_nanos();
        let index = TEST_COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("nexora-test-{label}-{}-{nonce}-{index}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn test_paths(root: &Path) -> AppPaths {
        AppPaths {
            root: root.to_path_buf(),
            apps: root.join("Apps"),
            bin: root.join("Bin"),
            projects: root.join("Projects"),
            media: root.join("Media"),
            config: root.join("Config"),
            logs: root.join("Logs"),
        }
    }

    fn entry_of<'a>(apps: &'a [AppEntry], name: &str) -> &'a AppEntry {
        apps.iter().find(|app| app.name == name).unwrap_or_else(|| panic!("catalog entry {name} missing"))
    }

    #[test]
    fn self_update_targets_user_install_and_refuses_unmanaged_appimage_path() {
        let root = unique_temp_dir("update-target");
        let source = root.join("source");
        let user_bin = root.join("home/.local/bin/nexora");
        let appimage = root.join("downloads/Nexora.AppImage");
        fs::create_dir_all(source.join("target/release")).unwrap();
        fs::create_dir_all(user_bin.parent().unwrap()).unwrap();
        fs::create_dir_all(appimage.parent().unwrap()).unwrap();
        fs::write(&user_bin, b"installed").unwrap();
        assert_eq!(update_install_target(&appimage, &source, &user_bin).unwrap(), user_bin);
        fs::remove_file(&user_bin).unwrap();
        let source_binary = source.join("target/release/nexora");
        assert_eq!(update_install_target(&source_binary, &source, &user_bin).unwrap(), source_binary);
        assert!(update_install_target(&appimage, &source, &user_bin).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn catalog_has_sixteen_expected_cards_with_honest_availability() {
        let apps = Settings::default().apps;
        assert_eq!(apps.len(), 16);
        let mut names: Vec<String> = apps.iter().map(|a| a.name.clone()).collect();
        names.sort();
        names.dedup();
        assert_eq!(names.len(), 16, "catalog card names must be unique");
        assert!(!apps.iter().any(is_archived_catalog_app), "archived cards are never added to default catalog");

        for name in ["NexoraStudio", "NexoraVoice", "OBS Studio", "VLC", "EasyEffects"] {
            let app = entry_of(&apps, name);
            assert_eq!(catalog_availability(app), CatalogAvailability::Available, "{name}");
            assert!(catalog_install_enabled(app), "{name} install enabled");
            assert!(catalog_launch_enabled(app), "{name} launch enabled");
            assert!(catalog_block_reason(app).is_empty(), "{name} has no block reason");
        }
        for name in ["WordCraft", "PdfCraft", "GridCraft", "DeckCraft"] {
            let app = entry_of(&apps, name);
            if cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
                assert_eq!(catalog_availability(app), CatalogAvailability::Available);
            } else {
                assert_eq!(catalog_availability(app), CatalogAvailability::UnsupportedArchitecture);
            }
        }
        let grab = entry_of(&apps, "NexoraGrab");
        if cfg!(target_arch = "x86_64") {
            assert_eq!(catalog_availability(grab), CatalogAvailability::Available);
            assert!(catalog_install_enabled(grab));
        } else {
            assert_eq!(catalog_availability(grab), CatalogAvailability::UnsupportedArchitecture);
            assert!(!catalog_install_enabled(grab));
        }

        for name in ["NexoraMusic", "NexoraAudio", "NexoraFonts"] {
            let app = entry_of(&apps, name);
            assert_eq!(catalog_availability(app), CatalogAvailability::InDevelopment, "{name}");
            assert_eq!(catalog_status_label(app, false), "В разработке");
            assert!(app.binary.is_empty(), "{name} does not pretend to have an installable binary");
            assert!(app.repo.starts_with("https://github.com/loukiz123-maker/"), "{name} links real owner repo");
            assert!(!catalog_install_enabled(app) && !catalog_launch_enabled(app));
            assert!(catalog_block_reason(app).contains("main"), "{name} block reason mentions main branch state");
        }
        for name in ["NexoraBrowser", "NexoraColor"] {
            let app = entry_of(&apps, name);
            assert_eq!(catalog_availability(app), CatalogAvailability::Planned, "{name}");
            assert_eq!(catalog_status_label(app, false), "Планируется");
            assert!(!catalog_install_enabled(app) && !catalog_launch_enabled(app));
            assert!(!catalog_block_reason(app).is_empty());
        }
        assert!(entry_of(&apps, "NexoraBrowser").repo.is_empty(), "NexoraBrowser has no repo in Hub catalog");

        let rs = entry_of(&apps, "RUSTSTUDIO-IDE");
        assert_eq!(rs.repo, RUSTSTUDIO_REPO);
        assert_eq!(rs.binary, RUSTSTUDIO_BINARY);
        assert_eq!(catalog_availability(rs), CatalogAvailability::BrokenUpstream);
        assert_eq!(catalog_status_label(rs, false), "Сборка ветки сломана");
        assert!(!catalog_install_enabled(rs) && !catalog_launch_enabled(rs));
        let rs_reason = catalog_block_reason(rs);
        for needle in [RUSTSTUDIO_BRANCH, "f76901a", "101", "E0062", "E0599", "05ad30d"] {
            assert!(rs_reason.contains(needle), "RUSTSTUDIO reason must include {needle}: {rs_reason}");
        }
    }

    #[test]
    fn release_and_flatpak_install_descriptors_are_pinned() {
        let apps = Settings::default().apps;
        let grab = entry_of(&apps, "NexoraGrab");
        if cfg!(target_arch = "x86_64") {
            assert_eq!(binary_release_download(grab), Some((GRAB_RELEASE_URL, GRAB_RELEASE_SHA256)));
            assert_eq!(GRAB_RELEASE_SHA256.len(), 64);
            assert!(GRAB_RELEASE_SHA256.chars().all(|c| c.is_ascii_hexdigit()));
        } else {
            assert_eq!(binary_release_download(grab), None);
        }
        let mut fake_grab = grab.clone();
        fake_grab.repo = "https://github.com/someone-else/NexoraGrab.git".into();
        assert_eq!(binary_release_download(&fake_grab), None);

        let expected_ids = [
            ("OBS Studio", Some("com.obsproject.Studio")),
            ("EasyEffects", Some("com.github.wwmm.easyeffects")),
            ("WordCraft", Some("ai.storyteller.wordcraft")),
            ("PdfCraft", Some("ai.storyteller.pdfcraft")),
            ("GridCraft", Some("ai.storyteller.gridcraft")),
            ("DeckCraft", Some("ai.storyteller.deckcraft")),
            ("VLC", None),
        ];
        for (name, id) in expected_ids {
            let app = entry_of(&apps, name);
            assert_eq!(external_flatpak_id(app), id, "{name} exact upstream Flatpak ID");
        }
        assert_eq!(flatpak_ref(entry_of(&apps, "EasyEffects")), Some("com.github.wwmm.easyeffects"));
        assert_eq!(system_package(entry_of(&apps, "VLC")), Some("vlc"));
    }

    #[test]
    fn requested_catalog_apps_have_official_sources_and_license_metadata() {
        let apps = Settings::default().apps;
        for name in ["OBS Studio", "VLC", "WordCraft", "PdfCraft", "GridCraft", "DeckCraft", "EasyEffects"] {
            let app = entry_of(&apps, name);
            assert!(official_source_url(app).is_some(), "{name} source URL");
            assert!(official_license(app).is_some(), "{name} license");
        }
        assert_eq!(official_license(entry_of(&apps, "OBS Studio")), Some("GPL-2.0"));
        assert_eq!(official_license(entry_of(&apps, "EasyEffects")), Some("GPL-3.0"));
        for name in ["WordCraft", "PdfCraft", "GridCraft", "DeckCraft"] {
            assert_eq!(official_license(entry_of(&apps, name)), Some("MIT OR Apache-2.0"));
            let app = entry_of(&apps, name);
            if cfg!(any(target_arch = "x86_64", target_arch = "aarch64")) {
                let (url, sha256) = flatpak_download(app).expect("standalone Flatpak is configured");
                assert!(url.starts_with("https://github.com/storytold/"));
                assert_eq!(sha256.len(), 64);
                assert!(sha256.chars().all(|c| c.is_ascii_hexdigit()));
            } else { assert!(flatpak_download(app).is_none()); }
        }
    }

    #[test]
    fn trust_is_derived_from_canonical_source_not_from_json_flag() {
        let apps = Settings::default().apps;
        let studio = entry_of(&apps, "NexoraStudio");
        assert_eq!(studio.binary, "kadrix-studio");
        assert_eq!(source_branch(studio), Some(STUDIO_BRANCH));
        assert_eq!(pinned_branch(studio), Some(STUDIO_BRANCH));

        let mut wrong_bin = studio.clone();
        wrong_bin.binary = "nexora-studio".into();
        assert_eq!(catalog_availability(&wrong_bin), CatalogAvailability::SourceUnverified);
        assert!(!catalog_install_enabled(&wrong_bin));

        let mut custom_repo = studio.clone();
        custom_repo.repo = "https://github.com/untrusted-person/fork.git".into();
        assert_eq!(catalog_availability(&custom_repo), CatalogAvailability::SourceUnverified);

        let forged: AppEntry = serde_json::from_str(r#"{"name":"Random","repo":"https://example.invalid/a.git","binary":"a","availability":"available"}"#).unwrap();
        assert_eq!(catalog_availability(&forged), CatalogAvailability::SourceUnverified);
        assert!(!catalog_install_enabled(&forged));
        assert!(!catalog_launch_enabled(&forged));

        let default_entry: AppEntry = serde_json::from_str(r#"{"name":"Custom","repo":"https://example.invalid/x.git","binary":"x"}"#).unwrap();
        assert_eq!(default_entry.availability, CatalogAvailability::SourceUnverified);

        let color = entry_of(&apps, "NexoraColor");
        assert_eq!(pinned_branch(color), None);
        assert_eq!(source_branch(entry_of(&apps, "RUSTSTUDIO-IDE")), None);
    }

    #[test]
    fn descriptions_match_user_assignments_without_invented_features() {
        assert!(description("NexoraAudio").contains("существующих аудиофайлов"));
        assert!(description("NexoraFonts").contains("Изучение шрифтов"));
        assert!(description("NexoraVoice").contains("Синтез речи"));
        assert!(description("NexoraBrowser").contains("Gecko"));
        assert!(description("NexoraColor").contains("не решено"));
        assert!(description("NexoraMusic").contains("без эквалайзера"));
        assert_ne!(description("NexoraAudio"), description("NexoraVoice"));
        assert_ne!(description("NexoraAudio"), "Приложение из каталога Nexora");
    }

    #[test]
    fn migration_upgrades_old_defaults_and_preserves_custom_and_archived_records() {
        let saved = vec![
            AppEntry { name: "NexoraStudio".into(), repo: STUDIO_REPO.into(), binary: "nexora-studio".into(), availability: CatalogAvailability::Available },
            AppEntry { name: "KadrixStudio-Pro".into(), repo: "https://github.com/loukiz123-maker/KadrixStudio.git".into(), binary: "kadrix-studio".into(), availability: CatalogAvailability::SourceUnverified },
            AppEntry { name: "NexoraMusic".into(), repo: "https://github.com/loukiz123-maker/NexoraMusic.git".into(), binary: "nexora-music".into(), availability: CatalogAvailability::SourceUnverified },
            AppEntry { name: "NexoraGrab".into(), repo: GRAB_REPO.into(), binary: "nexora-grab".into(), availability: CatalogAvailability::SourceUnverified },
            AppEntry { name: "NexoraVoice".into(), repo: VOICE_REPO.into(), binary: "".into(), availability: CatalogAvailability::SourceUnverified },
            AppEntry { name: "OBS Studio".into(), repo: "pacman://obs-studio".into(), binary: "obs".into(), availability: CatalogAvailability::SourceUnverified },
            AppEntry { name: "VLC".into(), repo: "pacman://vlc".into(), binary: "vlc".into(), availability: CatalogAvailability::SourceUnverified },
            AppEntry { name: "NexoraShot".into(), repo: VOICE_REPO.into(), binary: "nexorashot".into(), availability: CatalogAvailability::SourceUnverified },
            AppEntry { name: "NexoraRec".into(), repo: "https://github.com/loukiz123-maker/NexoraRec.git".into(), binary: "nexora-rec".into(), availability: CatalogAvailability::SourceUnverified },
            AppEntry { name: "Моя программа".into(), repo: "https://github.com/custom-user/custom-repo.git".into(), binary: "custom-app".into(), availability: CatalogAvailability::SourceUnverified },
        ];
        let migrated = migrate_saved_apps(saved);
        assert_eq!(migrated.iter().filter(|a| a.name == "NexoraStudio").count(), 1, "KadrixStudio merged into single NexoraStudio");
        assert_eq!(entry_of(&migrated, "NexoraStudio").binary, "kadrix-studio");
        assert_eq!(catalog_availability(entry_of(&migrated, "NexoraStudio")), CatalogAvailability::Available);
        assert_eq!(entry_of(&migrated, "NexoraMusic").binary, "");
        assert_eq!(catalog_availability(entry_of(&migrated, "NexoraMusic")), CatalogAvailability::InDevelopment);
        assert_eq!(entry_of(&migrated, "NexoraGrab").binary, "nexoragrab");
        assert_eq!(entry_of(&migrated, "NexoraVoice").binary, "nexoravoice");
        assert_eq!(catalog_availability(entry_of(&migrated, "NexoraVoice")), CatalogAvailability::Available);
        assert_eq!(flatpak_ref(entry_of(&migrated, "OBS Studio")), Some("com.obsproject.Studio"));
        assert_eq!(system_package(entry_of(&migrated, "VLC")), Some("vlc"));

        // Archived legacy entries stay preserved and never suppress the current canonical card.
        assert!(migrated.iter().any(|a| a.name == "NexoraShot"));
        assert!(migrated.iter().any(|a| a.name == "NexoraRec"));
        for app in migrated.iter().filter(|a| is_archived_catalog_app(a)) {
            assert!(!catalog_install_enabled(app) && !catalog_launch_enabled(app));
            assert_eq!(catalog_status_label(app, false), "Прежняя карточка");
            assert!(!catalog_block_reason(app).is_empty());
        }
        assert_eq!(archived_repo_target("NexoraRec"), Some("NexoraAssets"));
        assert_eq!(archived_repo_target("NexoraFX"), Some("NexoraAudio"));
        assert_eq!(archived_repo_target("NexoraPlay"), Some("NexoraColor"));
        assert_eq!(archived_repo_target("NexoraShot"), Some("NexoraVoice"));
        assert_eq!(archived_repo_target("NexoraConvert"), Some("NexoraFonts"));

        let custom = entry_of(&migrated, "Моя программа");
        assert_eq!(custom.repo, "https://github.com/custom-user/custom-repo.git");
        assert_eq!(custom.binary, "custom-app");
        assert_eq!(catalog_availability(custom), CatalogAvailability::SourceUnverified);
    }

    #[test]
    fn migration_never_hijacks_custom_repo_or_custom_binary() {
        let only_custom_studio_name = vec![AppEntry {
            name: "NexoraStudio".into(),
            repo: "https://github.com/someone-else/NexoraStudio-fork.git".into(),
            binary: "my-own-studio".into(),
            availability: CatalogAvailability::Available,
        }];
        let migrated = migrate_saved_apps(only_custom_studio_name);
        let item = entry_of(&migrated, "NexoraStudio");
        assert_eq!(item.repo, "https://github.com/someone-else/NexoraStudio-fork.git");
        assert_eq!(item.binary, "my-own-studio");
        assert_eq!(catalog_availability(item), CatalogAvailability::SourceUnverified);

        let foreign_kadrix = vec![AppEntry {
            name: "KadrixStudio".into(),
            repo: "https://github.com/unrelated-user/KadrixStudio.git".into(),
            binary: "kadrix-studio".into(),
            availability: CatalogAvailability::SourceUnverified,
        }];
        let migrated = migrate_saved_apps(foreign_kadrix);
        assert!(migrated.iter().any(|a| a.name == "KadrixStudio" && a.repo == "https://github.com/unrelated-user/KadrixStudio.git"));
        assert_eq!(catalog_availability(migrated.iter().find(|a| a.name == "KadrixStudio").unwrap()), CatalogAvailability::SourceUnverified);
    }

    #[test]
    fn legacy_nexora_apps_are_not_added_to_the_default_catalog() {
        let apps = Settings::default().apps;
        assert!(!apps.iter().any(is_archived_catalog_app));
    }

    #[test]
    fn all_canonical_and_archived_card_icons_are_valid_and_pairwise_distinct() {
        let apps = Settings::default().apps;
        let mut entries: Vec<AppEntry> = apps.clone();
        for name in ["NexoraRec", "NexoraFX", "NexoraPlay", "NexoraShot", "NexoraConvert"] {
            entries.push(AppEntry { name: name.into(), repo: String::new(), binary: String::new(), availability: CatalogAvailability::SourceUnverified });
        }
        assert_eq!(entries.len(), 21);
        let mut seen = std::collections::HashSet::new();
        for app in &entries {
            let bytes = bundled_icon_bytes(app).unwrap_or_else(|| panic!("{} has a card icon", app.name));
            let image = image::load_from_memory(bytes).unwrap_or_else(|e| panic!("{} icon decodes as PNG: {e}", app.name));
            assert_eq!(image.width(), image.height(), "{} icon square", app.name);
            assert!(image.width() >= 256, "{} icon >=256px ({}px)", app.name, image.width());
            assert!(seen.insert(bytes.to_vec()), "icon collision for {}", app.name);
        }
        assert_eq!(seen.len(), 21, "all 16 canonical and 5 historical icons have pairwise distinct bytes");
    }

    #[test]
    fn third_party_cards_use_official_upstream_branding_dimensions() {
        let apps = Settings::default().apps;
        // These exact sizes belong to official upstream PNGs in assets/brand/ (not generated initial tiles).
        for (name, expected_px) in [("OBS Studio", 512), ("VLC", 256), ("WordCraft", 512), ("PdfCraft", 512), ("GridCraft", 512), ("DeckCraft", 512), ("EasyEffects", 512)] {
            let bytes = bundled_icon_bytes(entry_of(&apps, name)).unwrap();
            let image = image::load_from_memory(bytes).unwrap();
            assert_eq!(image.width(), expected_px, "{name} upstream brand asset width");
            assert_eq!(image.height(), expected_px, "{name} upstream brand asset height");
        }
    }

    #[test]
    fn hub_window_icon_is_its_own_original_asset_and_all_svg_companions_exist() {
        let hub_img = image::load_from_memory(HUB_ICON_PNG).expect("Hub window icon is valid PNG");
        assert_eq!((hub_img.width(), hub_img.height()), (512, 512));
        for app in Settings::default().apps.iter() {
            assert_ne!(Some(HUB_ICON_PNG), bundled_icon_bytes(app), "Hub icon never doubles as a card tile for {}", app.name);
        }
        for svg in [
            include_str!("../assets/brand/nexora-hub.svg"),
            include_str!("../assets/brand/nexora-studio.svg"),
            include_str!("../assets/brand/nexora-music.svg"),
            include_str!("../assets/brand/nexora-grab.svg"),
            include_str!("../assets/brand/nexora-voice.svg"),
            include_str!("../assets/brand/nexora-browser.svg"),
            include_str!("../assets/brand/nexora-audio.svg"),
            include_str!("../assets/brand/nexora-fonts.svg"),
            include_str!("../assets/brand/nexora-color.svg"),
            include_str!("../assets/brand/ruststudio-ide.svg"),
        ] {
            assert!(svg.starts_with("<svg") && svg.trim_end().ends_with("</svg>"));
            assert!(svg.contains("viewBox=\"0 0 512 512\""));
        }
        assert!(include_str!("../assets/brand/easyeffects.svg").contains("<svg"));
    }

    #[test]
    fn find_built_binary_requires_exact_safe_configured_name() {
        let root = unique_temp_dir("find-binary");
        let release = root.join("target/release");
        fs::create_dir_all(&release).unwrap();
        let wrong = release.join("nexora-studio");
        fs::write(&wrong, b"old wrong name").unwrap();
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&wrong, fs::Permissions::from_mode(0o755)).unwrap();
        }
        let mut app = AppEntry { name: "NexoraStudio".into(), repo: STUDIO_REPO.into(), binary: "kadrix-studio".into(), availability: CatalogAvailability::Available };
        assert!(find_built_binary(&app, &root).is_err(), "must not substitute a differently named leftover file");
        let right = release.join("kadrix-studio");
        fs::write(&right, b"right binary").unwrap();
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            fs::set_permissions(&right, fs::Permissions::from_mode(0o755)).unwrap();
        }
        assert_eq!(find_built_binary(&app, &root).unwrap(), right);
        app.binary = "../escape".into();
        assert!(!is_safe_binary_name(&app.binary));
        assert!(find_built_binary(&app, &root).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn parse_cargo_metadata_bin_names_handles_workspaces_and_ignores_libs() {
        let workspace_json = r#"{"packages":[
            {"name":"nexoravoice-core","targets":[{"name":"nexoravoice_core","kind":["lib"]}]},
            {"name":"nexoravoice","targets":[{"name":"nexoravoice","kind":["bin"],"src_path":"crates/nexoravoice/src/main.rs"},{"name":"nexoravoice","kind":["test"]}]}
        ]}"#;
        assert_eq!(parse_cargo_metadata_bin_names(workspace_json).unwrap(), vec!["nexoravoice".to_string()]);
        let studio_json = r#"{"packages":[{"name":"kadrix-studio","targets":[{"name":"kadrix-studio","kind":["bin"]}]}]}"#;
        assert_eq!(parse_cargo_metadata_bin_names(studio_json).unwrap(), vec!["kadrix-studio".to_string()]);
        assert!(parse_cargo_metadata_bin_names("not json").is_err());
    }

    #[test]
    fn git_source_verification_checks_origin_branch_and_upstream_locally() {
        let root = unique_temp_dir("git-verify");
        let repo = root.join("source");
        fs::create_dir_all(&repo).unwrap();
        let git_ok = |args: &[&str]| {
            let mut cmd = std::process::Command::new("git");
            cmd.args(args).current_dir(&repo).env("GIT_TERMINAL_PROMPT", "0");
            let output = cmd.output().expect("git should run");
            assert!(output.status.success(), "git {:?} failed: {}", args, String::from_utf8_lossy(&output.stderr));
        };
        git_ok(&["init", "-q", "-b", "main"]);
        git_ok(&["config", "user.email", "test@example.invalid"]);
        git_ok(&["config", "user.name", "Test User"]);
        fs::write(repo.join("Cargo.toml"), b"[package]\nname = \"kadrix-studio\"\nversion = \"0.1.0\"\nedition = \"2021\"\n").unwrap();
        git_ok(&["add", "Cargo.toml"]);
        git_ok(&["commit", "-q", "-m", "init"]);
        git_ok(&["remote", "add", "origin", STUDIO_REPO]);
        git_ok(&["update-ref", "refs/remotes/origin/main", "HEAD"]);
        git_ok(&["branch", "--set-upstream-to=origin/main", "main"]);

        assert!(verify_git_source_refs(&repo, STUDIO_REPO, STUDIO_BRANCH).is_ok());
        // URL with or without .git refers to the same official repository.
        git_ok(&["remote", "set-url", "origin", "https://github.com/loukiz123-maker/NexoraStudio"]);
        assert!(verify_git_source_refs(&repo, STUDIO_REPO, STUDIO_BRANCH).is_ok());

        let wrong_repo_err = verify_git_source_refs(&repo, VOICE_REPO, STUDIO_BRANCH).unwrap_err();
        assert!(wrong_repo_err.contains("origin"));

        git_ok(&["checkout", "-q", "-b", "arena/experimental"]);
        let branch_err = verify_git_source_refs(&repo, STUDIO_REPO, STUDIO_BRANCH).unwrap_err();
        assert!(branch_err.contains("main"));

        git_ok(&["checkout", "-q", "main"]);
        git_ok(&["remote", "set-url", "origin", "https://github.com/someone-else/NexoraStudio.git"]);
        assert!(verify_git_source_refs(&repo, STUDIO_REPO, STUDIO_BRANCH).is_err());
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn removable_hub_binary_and_shortcut_removal_only_touch_hub_owned_files() {
        let root = unique_temp_dir("hub-ownership");
        let paths = test_paths(&root);
        fs::create_dir_all(&paths.bin).unwrap();
        let apps = Settings::default().apps;
        let studio = entry_of(&apps, "NexoraStudio");
        let target = removable_hub_binary(&paths, studio).unwrap();
        assert_eq!(target.parent(), Some(paths.bin.as_path()));
        assert_eq!(target.file_name().unwrap(), "kadrix-studio");

        for name in ["OBS Studio", "VLC", "EasyEffects", "WordCraft", "NexoraMusic", "RUSTSTUDIO-IDE"] {
            assert!(removable_hub_binary(&paths, entry_of(&apps, name)).is_none(), "{name} not removable via Hub binary removal");
        }
        // Planned/non-available cards have no removable binary.
        assert!(removable_hub_binary(&paths, entry_of(&apps, "NexoraBrowser")).is_none());

        let home = root.join("home");
        let (desktop_path, icon_path) = hub_shortcut_locations(&home, studio);
        fs::create_dir_all(desktop_path.parent().unwrap()).unwrap();
        fs::create_dir_all(icon_path.parent().unwrap()).unwrap();

        // A user's own desktop file with the same filename but no Hub marker is never deleted.
        fs::write(&desktop_path, b"[Desktop Entry]\nName=Someone Else\n").unwrap();
        fs::write(&icon_path, b"hub icon").unwrap();
        remove_shortcut_in(studio, &home).unwrap();
        assert!(desktop_path.exists(), "unmarked user shortcut must survive remove_shortcut_in");
        assert!(!icon_path.exists(), "Hub icon directory is managed by Hub");

        // Package-provided desktop files (e.g. kadrix-studio.desktop from PKGBUILD) are in different names anyway, also survive:
        let pkg_desktop = home.join(".local/share/applications/kadrix-studio.desktop");
        fs::write(&pkg_desktop, b"[Desktop Entry]\nName=NexoraStudio\n").unwrap();
        let exe = paths.bin.join("kadrix-studio");
        let project = paths.projects.join("NexoraStudio");
        fs::write(&desktop_path, build_desktop_entry(studio, &exe, &icon_path, &project)).unwrap();
        let text = fs::read_to_string(&desktop_path).unwrap();
        assert!(text.contains("X-Nexora-Card=NexoraStudio\n"));
        assert!(text.contains("StartupWMClass=kadrix-studio\n"));
        assert!(text.contains("Exec=\"") && text.contains("Terminal=false\n"));
        remove_shortcut_in(studio, &home).unwrap();
        assert!(!desktop_path.exists());
        assert!(pkg_desktop.exists(), "package-owned .desktop must never be deleted");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn verify_and_install_binary_file_checks_sha256_before_replacing_old() {
        if !super::command_exists("sha256sum") && !super::command_exists("openssl") { return; }
        let root = unique_temp_dir("sha-install");
        let target = root.join("Bin/app");
        fs::create_dir_all(target.parent().unwrap()).unwrap();
        fs::write(&target, b"old working binary").unwrap();
        let abc = root.join("abc.txt");
        fs::write(&abc, b"abc").unwrap();
        assert_eq!(sha256_file(&abc).unwrap(), "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad");

        let staged = root.join("downloaded.bin");
        fs::write(&staged, b"new verified binary\n").unwrap();
        let wrong_sha = "0000000000000000000000000000000000000000000000000000000000000000";
        assert!(verify_and_install_binary_file(&staged, wrong_sha, &target).is_err());
        assert_eq!(fs::read(&target).unwrap(), b"old working binary", "mismatching SHA must leave old binary untouched");

        let expected = sha256_file(&staged).unwrap();
        assert_eq!(expected.len(), 64);
        assert!(verify_and_install_binary_file(&staged, &expected, &target).is_ok());
        assert_eq!(fs::read(&target).unwrap(), b"new verified binary\n");
        assert_eq!(fs::read(&staged).unwrap(), b"new verified binary\n", "source must not be truncated or overwritten");
        assert!(is_executable_file(&target));
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn multi_copy_install_replaces_each_target_and_preserves_source() {
        let directory = unique_temp_dir("multi-install");
        let source = directory.join("built");
        let first = directory.join("nexora-bin/app");
        let second = directory.join("local-bin/app");
        fs::create_dir_all(directory.join("nexora-bin")).unwrap();
        fs::create_dir_all(directory.join("local-bin")).unwrap();
        fs::write(&source, b"new executable").unwrap();
        fs::write(&first, b"old one").unwrap();
        fs::write(&second, b"old two").unwrap();
        let warnings = install_executables_atomically(&source, &[first.clone(), second.clone()]).unwrap();
        assert!(warnings.is_empty());
        assert_eq!(fs::read(&first).unwrap(), b"new executable");
        assert_eq!(fs::read(&second).unwrap(), b"new executable");
        assert_eq!(fs::read(&source).unwrap(), b"new executable");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn multi_copy_install_rolls_back_earlier_target_after_later_failure() {
        let directory = unique_temp_dir("rollback");
        let source = directory.join("built");
        let first = directory.join("first");
        let second = directory.join("second");
        fs::write(&source, b"new executable").unwrap();
        fs::write(&first, b"old first").unwrap();
        fs::write(&second, b"old second").unwrap();
        let result = install_executables_atomically_with(&source, &[first.clone(), second.clone()], |index, _| {
            if index == 1 { Err("injected replacement failure".into()) } else { Ok(()) }
        });
        assert!(result.unwrap_err().contains("прежние исполняемые файлы восстановлены"));
        assert_eq!(fs::read(&first).unwrap(), b"old first");
        assert_eq!(fs::read(&second).unwrap(), b"old second");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn install_ui_state_requires_a_success_status_not_only_a_success_flag() {
        assert!(operation_install_succeeded(true, "Установка завершена"));
        assert!(!operation_install_succeeded(false, "Установка завершена"));
        assert!(!operation_install_succeeded(true, "Бинарники установлены, но ярлык не обновлён"));
    }

    #[test]
    fn operation_registry_rejects_parallel_work_and_exposes_cancellation() {
        let registry = OperationRegistry::default();
        let token = registry.begin("NexoraStudio").unwrap();
        assert!(registry.begin("NexoraStudio").is_none());
        assert!(registry.begin("AnotherApp").is_some());
        assert!(registry.cancel("NexoraStudio"));
        assert!(token.load(Ordering::Acquire));
        registry.finish("NexoraStudio");
        assert!(registry.begin("NexoraStudio").is_some());
    }

    #[test]
    fn package_manager_signal_token_never_cancels() {
        let shutdown = AtomicBool::new(true);
        assert!(CancelSignal { shutdown: &shutdown, operation: None }.is_cancelled());
        assert!(!CancelSignal { shutdown: &NEVER_CANCELLED, operation: None }.is_cancelled());
    }

    #[test]
    fn atomic_replace_helper_child() {
        if std::env::var_os("NEXORA_ATOMIC_REPLACE_CHILD").is_none() { return; }
        std::thread::sleep(Duration::from_millis(2500));
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn atomic_update_replaces_an_executable_while_its_old_process_keeps_running() {
        let directory = unique_temp_dir("running-update");
        let source = directory.join("new-binary");
        let target = directory.join("running-binary");
        // Deterministic helper script as new version:
        fs::write(&source, b"#!/bin/sh\nexit 0\n").unwrap();
        let exe = std::env::current_exe().unwrap();
        fs::copy(&exe, &target).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&source, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();

        let mut running = std::process::Command::new(&target)
            .args(["--exact", "tests::atomic_replace_helper_child", "--test-threads", "1"])
            .env("NEXORA_ATOMIC_REPLACE_CHILD", "1")
            .stdin(std::process::Stdio::null())
            .stdout(std::process::Stdio::null())
            .stderr(std::process::Stdio::null())
            .spawn()
            .expect("helper child should spawn");
        std::thread::sleep(Duration::from_millis(200));
        assert!(running.try_wait().unwrap().is_none(), "helper child must still be sleeping at 200ms (sleeps 2.5s)");
        replace_executable(&source, &target).unwrap();
        assert_eq!(fs::read(&target).unwrap(), b"#!/bin/sh\nexit 0\n", "new path already contains new executable");
        assert!(running.wait().unwrap().success(), "already running old inode must finish normally with exit 0");
        assert!(std::process::Command::new(&target).status().unwrap().success(), "new executable launches cleanly");
        fs::remove_dir_all(directory).unwrap();
    }

    #[test]
    fn self_update_replaces_binary_without_truncating_the_source() {
        let directory = unique_temp_dir("self-update-copy");
        fs::create_dir_all(&directory).unwrap();
        let source = directory.join("built-nexora");
        let target = directory.join("installed-nexora");
        fs::write(&source, b"new binary").unwrap();
        fs::write(&target, b"old binary").unwrap();
        replace_executable(&source, &target).unwrap();
        assert_eq!(fs::read(&source).unwrap(), b"new binary");
        assert_eq!(fs::read(&target).unwrap(), b"new binary");
        assert!(is_executable_file(&target));
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn stream_command_keeps_lines_intact_and_returns_diagnostics_on_exit_101() {
        let root = unique_temp_dir("stream-diag");
        let paths = test_paths(&root);
        let (tx, _rx) = crossbeam_channel::unbounded();
        let shutdown = AtomicBool::new(false);
        let cancel = CancelSignal { shutdown: &shutdown, operation: None };
        let mut command = std::process::Command::new("sh");
        command.args(["-c", "i=0; while [ $i -lt 2500 ]; do printf 'x'; i=$((i+1)); done; printf '\\n'; echo 'error[E0308]: mismatched types near DIVERGENCE_TOKEN_42' >&2; exit 101"]);
        let err = stream_command(command, "DiagTest", &paths, &tx, "Тестовая сборка", &cancel).unwrap_err();
        assert!(err.contains("101"), "exit code visible: {err}");
        assert!(err.contains("DIVERGENCE_TOKEN_42"), "compiler error from stderr visible in UI error: {err}");
        assert!(err.contains("Полный журнал:"), "log file path included");
        let log_file = root.join("Logs/DiagTest/build.log");
        let log_content = fs::read_to_string(&log_file).unwrap();
        assert!(log_content.lines().any(|l| l.len() == 2500), "long line kept as one logical line in log file");
        fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn process_error_summary_prioritizes_errors_and_includes_path() {
        let recent = vec![
            "Compiling crate v1".to_string(),
            "error[E0599]: no method named `clicked` found for `InnerResponse<R>`".to_string(),
            "some note after".to_string(),
        ];
        let s = build_process_error_summary("Сборка", 101, Path::new("/tmp/build.log"), &recent);
        assert!(s.contains("101") && s.contains("error[E0599]") && s.contains("/tmp/build.log"));
        let noisy = vec!["x".repeat(4000), "useful error[E0001]: cause near end".to_string()];
        let summary = build_process_error_summary("Сборка", 101, Path::new("/tmp/build.log"), &noisy);
        assert!(summary.contains("cause near end"), "important error at end must not be cut by preceding long noise");
        assert!(summary.len() < 2600, "summary stays compact");
    }

    #[test]
    fn folder_and_git_string_helpers_work() {
        assert_eq!(safe_folder("Мой проект Nexora"), "Мой-проект-Nexora");
        assert_ne!(safe_folder("🔥"), safe_folder("🎬"));
        assert_eq!(safe_folder("NexoraStudio"), "NexoraStudio");
        assert!(explain_git_fetch_error("Could not resolve host: github.com", 128).contains("Нет соединения"));
        assert!(explain_git_fetch_error("fatal: Authentication failed", 128).contains("приватный репозиторий"));
        assert_eq!(redact_git_credentials("fatal: https://user:secret@github.com/org/repo.git"), "fatal: https://[данные скрыты]@github.com/org/repo.git");
        let settings = Settings::default();
        assert!(settings.auto_check_updates && settings.last_update_check.is_none());
    }
}
