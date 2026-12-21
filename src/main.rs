mod launcher_ui;

use crossbeam_channel::{bounded, Receiver, Sender};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    collections::{HashMap, HashSet, VecDeque},
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Child, Command, Stdio},
    sync::{atomic::{AtomicBool, Ordering}, Arc, Mutex, OnceLock},
    thread,
    time::Duration,
};

const NEXORA_REPO: &str = "https://github.com/loukiz123-maker/Nexora.git";
const STUDIO_REPO: &str = "https://github.com/loukiz123-maker/NexoraStudio.git";
const STUDIO_FALLBACK_REPO: &str = "https://github.com/loukiz123-maker/KadrixStudio.git";
const RUSTSTUDIO_REPO: &str = "https://github.com/loukiz123-maker/RUSTSTUDIO-IDE.git";
const RUSTSTUDIO_BINARY: &str = "ruststudio";
const RUSTSTUDIO_BRANCH: &str = "arena/c73f8233-ruststudio-ide";
const RUSTSTUDIO_ICON: &[u8] = include_bytes!("../assets/icons/ruststudio-ide.png");
fn bundled_icon_bytes(app: &AppEntry) -> Option<&'static [u8]> {
    match app.name.as_str() {
        "NexoraStudio" => Some(&include_bytes!("../assets/icons/nexora-studio.png")[..]),
        "NexoraRec" => Some(&include_bytes!("../assets/icons/nexora-rec.png")[..]),
        "NexoraFX" => Some(&include_bytes!("../assets/icons/nexora-fx.png")[..]),
        "NexoraPlay" => Some(&include_bytes!("../assets/icons/nexora-play.png")[..]),
        "NexoraMusic" => Some(&include_bytes!("../assets/icons/nexora-music.png")[..]),
        "NexoraShot" => Some(&include_bytes!("../assets/icons/nexora-shot.png")[..]),
        "NexoraGrab" => Some(&include_bytes!("../assets/icons/nexora-grab.png")[..]),
        "NexoraConvert" => Some(&include_bytes!("../assets/icons/nexora-convert.png")[..]),
        "OBS Studio" => Some(&include_bytes!("../assets/icons/obs-studio.png")[..]),
        "VLC" => Some(&include_bytes!("../assets/icons/vlc.png")[..]),
        "WordCraft" => Some(&include_bytes!("../assets/icons/wordcraft.png")[..]),
        "PdfCraft" => Some(&include_bytes!("../assets/icons/pdfcraft.png")[..]),
        "GridCraft" => Some(&include_bytes!("../assets/icons/gridcraft.png")[..]),
        "DeckCraft" => Some(&include_bytes!("../assets/icons/deckcraft.png")[..]),
        "EasyEffects" => Some(&include_bytes!("../assets/icons/easyeffects.png")[..]),
        "NexoraBrowser" => Some(&include_bytes!("../assets/icons/nexora-browser.png")[..]),
        "NexoraAudio" => Some(&include_bytes!("../assets/icons/nexora-audio.png")[..]),
        "NexoraFonts" => Some(&include_bytes!("../assets/icons/nexora-fonts.png")[..]),
        "NexoraVoice" => Some(&include_bytes!("../assets/icons/nexora-voice.png")[..]),
        "NexoraColor" => Some(&include_bytes!("../assets/icons/nexora-color.png")[..]),
        "RUSTSTUDIO-IDE" => Some(RUSTSTUDIO_ICON),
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
    UnsupportedArchitecture,
}
#[derive(Clone, Serialize, Deserialize)]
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
fn flatpak_download(app: &AppEntry) -> Option<(&str, &str)> {
    let value = app.repo.strip_prefix("flatpak://")?;
    let (url, checksum) = value.split_once('|')?;
    if cfg!(target_arch = "aarch64") {
        return match app.name.as_str() {
            "WordCraft" => Some(("https://github.com/storytold/wordcraft/releases/download/v0.21.0/wordcraft-0.21.0-linux-aarch64.flatpak", "4688258aec5609a78a6bc4eb30c8e68ed61e5b55ef132c5d229d512c36731b83")),
            "PdfCraft" => Some(("https://github.com/storytold/pdfcraft/releases/download/v0.23.2/pdfcraft-0.23.2-linux-aarch64.flatpak", "88d4e8b44480738f242aeeaecc47e0235159599704b7d346697bba7171cf3906")),
            "GridCraft" => Some(("https://github.com/storytold/gridcraft/releases/download/v0.20.0/gridcraft-0.20.0-linux-aarch64.flatpak", "b17a12bc82a1f0d0d208ac40f4bc3d4f00c2982e429d58f954347eacda055e2e")),
            "DeckCraft" => Some(("https://github.com/storytold/deckcraft/releases/download/v0.20.0/deckcraft-0.20.0-linux-aarch64.flatpak", "a11f309a7466707b1c65aa966a18d5bff687689d6f863a778cccaef1ee06a754")),
            _ => Some((url, checksum)),
        };
    }
    if cfg!(target_arch = "x86_64") { Some((url, checksum)) } else { None }
}
fn is_external_catalog_app(app: &AppEntry) -> bool { system_package(app).is_some() || flatpak_ref(app).is_some() || app.repo.starts_with("flatpak://") }
fn is_archived_catalog_app(app: &AppEntry) -> bool {
    matches!(app.name.as_str(), "NexoraRec" | "NexoraPlay" | "NexoraFX" | "NexoraConvert" | "NexoraShot")
}
fn catalog_availability(app: &AppEntry) -> CatalogAvailability {
    if app.name == "NexoraBrowser" { return CatalogAvailability::InDevelopment; }
    if is_archived_catalog_app(app) { return CatalogAvailability::SourceUnverified; }
    let canonical = bundled_catalog_entries().iter().find(|entry| entry.name == app.name);
    let Some(canonical) = canonical else { return CatalogAvailability::SourceUnverified; };
    if app.repo != canonical.repo || app.binary != canonical.binary { return CatalogAvailability::SourceUnverified; }
    if app.name == "RUSTSTUDIO-IDE" && app.availability != CatalogAvailability::Available {
        return CatalogAvailability::SourceUnverified;
    }
    if canonical.availability != CatalogAvailability::Available { return canonical.availability; }
    if canonical.repo.starts_with("flatpak://") && flatpak_download(&canonical).is_none() { return CatalogAvailability::UnsupportedArchitecture; }
    CatalogAvailability::Available
}
fn catalog_install_enabled(app: &AppEntry) -> bool {
    if catalog_availability(app) != CatalogAvailability::Available { return false; }
    if system_package(app).is_some() { return true; }
    if let Some(app_id) = flatpak_ref(app) { return matches!(app_id, "com.obsproject.Studio" | "com.github.wwmm.easyeffects"); }
    if app.repo.starts_with("flatpak://") { return flatpak_download(app).is_some(); }
    app.repo.starts_with("https://")
}
fn catalog_launch_enabled(app: &AppEntry) -> bool { catalog_availability(app) == CatalogAvailability::Available }
fn catalog_status_label(app: &AppEntry, installed: bool) -> &'static str {
    match catalog_availability(app) {
        CatalogAvailability::InDevelopment => "В разработке",
        CatalogAvailability::SourceUnverified if installed => "Установлено",
        CatalogAvailability::SourceUnverified => "Источник не проверен",
        CatalogAvailability::UnsupportedArchitecture => if installed { "Установлено" } else { "Недоступно для этой архитектуры" },
        CatalogAvailability::Available if installed => "Установлено",
        CatalogAvailability::Available => "Доступно",
    }
}
fn official_source_url(app: &AppEntry) -> Option<&'static str> {
    match app.name.as_str() {
        "OBS Studio" => Some("https://obsproject.com/download"),
        "VLC" => Some("https://www.videolan.org/vlc/"),
        "WordCraft" => Some("https://github.com/storytold/wordcraft"),
        "PdfCraft" => Some("https://github.com/storytold/pdfcraft"),
        "GridCraft" => Some("https://github.com/storytold/gridcraft"),
        "DeckCraft" => Some("https://github.com/storytold/deckcraft"),
        "EasyEffects" => Some("https://github.com/wwmm/easyeffects"),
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
    match flatpak_ref(app) {
        Some("com.obsproject.Studio") => Some("https://flathub.org/apps/com.obsproject.Studio"),
        Some("com.github.wwmm.easyeffects") => Some("https://flathub.org/apps/com.github.wwmm.easyeffects"),
        _ => None,
    }
}
fn arch_package_url(app: &AppEntry) -> Option<&'static str> {
    match app.name.as_str() {
        "OBS Studio" => Some("https://archlinux.org/packages/extra/x86_64/obs-studio/"),
        "VLC" => Some("https://archlinux.org/packages/extra/x86_64/vlc/"),
        _ => None,
    }
}
fn official_license(app: &AppEntry) -> Option<&'static str> {
    match app.name.as_str() {
        "OBS Studio" => Some("GPL-2.0-only"),
        "VLC" => Some("GPL-2.0-or-later / LGPL-2.1-or-later"),
        "WordCraft" | "PdfCraft" | "GridCraft" | "DeckCraft" => Some("MIT OR Apache-2.0"),
        "EasyEffects" => Some("GPL-3.0"),
        _ => None,
    }
}
fn pinned_branch(app: &AppEntry) -> Option<&'static str> {
    if app.name == "RUSTSTUDIO-IDE"
        && app.repo.trim_end_matches(".git") == RUSTSTUDIO_REPO.trim_end_matches(".git")
        && app.availability == CatalogAvailability::Available {
        Some(RUSTSTUDIO_BRANCH)
    } else { None }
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
    disk_size: u64,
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
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let legacy_root = home.join("Nexora");
        if legacy_root != self.root {
            for name in ["Apps", "Bin", "Projects", "Media", "Config", "Logs"] {
                self.migrate_directory(&legacy_root.join(name), &self.root.join(name));
            }
        }
        for dir in [&self.apps, &self.bin, &self.projects, &self.media, &self.config, &self.logs] { let _ = fs::create_dir_all(dir); }
        let _ = fs::create_dir_all(self.media.join("Recordings"));
        let _ = fs::create_dir_all(self.media.join("Audio"));
        let studio_target = self.apps.join("NexoraStudio");
        self.migrate_directory(&home.join("KadrixStudio"), &studio_target);
        self.migrate_directory(&home.join("NexoraStudio"), &studio_target);
        let old_apps = home.join("NexoraApps");
        if let Ok(entries) = fs::read_dir(&old_apps) {
            for entry in entries.flatten() {
                if entry.path().is_dir() {
                    let old_name = entry.file_name().to_string_lossy().into_owned();
                    let name = if old_name == "KadrixStudio" || old_name == "KadrixStudio-Pro" { "NexoraStudio".to_string() } else { old_name };
                    self.migrate_directory(&entry.path(), &self.apps.join(name));
                }
            }
        }
    }
    fn migrate_directory(&self, old: &Path, new: &Path) {
        if !old.exists() || old == new || new.exists() { return; }
        if let Some(parent) = new.parent() { let _ = fs::create_dir_all(parent); }
        if fs::rename(old, new).is_err() {
            #[cfg(unix)] {
                use std::os::unix::fs::symlink;
                let _ = symlink(old, new);
            }
        }
    }
    fn app(&self, entry: &AppEntry) -> PathBuf {
        let target = self.apps.join(safe_folder(&entry.name));
        if target.join(".git").exists() { return target; }
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        if entry.name == "NexoraStudio" {
            for legacy in [home.join("NexoraStudio"), home.join("KadrixStudio")] {
                if legacy.join(".git").exists() { return legacy; }
            }
        } else {
            let legacy = home.join("NexoraApps").join(safe_folder(&entry.name));
            if legacy.join(".git").exists() { return legacy; }
        }
        target
    }
    fn project(&self, entry: &AppEntry) -> PathBuf { self.projects.join(safe_folder(&entry.name)) }
    fn binary(&self, entry: &AppEntry) -> PathBuf { self.bin.join(&entry.binary) }
    fn install_marker(&self, entry: &AppEntry) -> PathBuf { self.config.join(format!("{}.installed", safe_folder(&entry.name))) }
    fn launch_binary(&self, entry: &AppEntry) -> PathBuf {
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
fn load_settings(paths: &AppPaths) -> Settings {
    let mut settings = Settings::default();
    if let Ok(data) = fs::read_to_string(preferences_config(paths)) {
        if let Ok(saved) = serde_json::from_str::<Settings>(&data) {
            settings.auto_check_seconds = saved.auto_check_seconds.clamp(300, 3600);
            settings.auto_check_updates = saved.auto_check_updates;
            settings.last_update_check = saved.last_update_check;
            settings.native_cpu = saved.native_cpu;
        }
    }
    let app_data = fs::read_to_string(apps_config(paths)).ok().or_else(|| {
        dirs::config_dir().and_then(|p| fs::read_to_string(p.join("nexora/apps.json")).ok())
    });
    if let Some(data) = app_data {
        if let Ok(apps) = serde_json::from_str::<Vec<AppEntry>>(&data) { settings.apps = apps; }
        else if let Ok(old) = serde_json::from_str::<LegacySettings>(&data) { if let Some(apps) = old.apps { settings.apps = apps; } }
    }
    for app in &mut settings.apps {
        if app.name == "OBS Studio" && app.repo == "pacman://obs-studio" {
            app.repo = "flatpakref://com.obsproject.Studio".into();
        }
        if app.name == "VLC" && app.repo == "pacman://vlc" { app.repo = "system://vlc".into(); }
        if app.repo.trim_end_matches('/').trim_end_matches(".git") == RUSTSTUDIO_REPO.trim_end_matches(".git") {
            app.name = "RUSTSTUDIO-IDE".into();
            app.repo = RUSTSTUDIO_REPO.into();
            app.binary = RUSTSTUDIO_BINARY.into();
        }
        if (app.name == "KadrixStudio-Pro" || app.name == "KadrixStudio" || app.name == "NexoraStudio") && app.repo.contains("KadrixStudio") {
            app.name = "NexoraStudio".into();
            app.repo = STUDIO_REPO.into();
            app.binary = "nexora-studio".into();
        }
    }
    let built_ins = Settings::default().apps;
    for app in &mut settings.apps {
        if let Some(built_in) = built_ins.iter().find(|built_in| built_in.name == app.name) {
            // Refresh trust/status metadata while retaining non-empty user-specific source and binary settings.
            app.availability = built_in.availability;
            if app.repo.trim().is_empty() && !built_in.repo.is_empty() { app.repo = built_in.repo.clone(); }
            if app.binary.trim().is_empty() && !built_in.binary.is_empty() { app.binary = built_in.binary.clone(); }
        }
    }
    for built_in in built_ins {
        if !settings.apps.iter().any(|app| app.name == built_in.name || (!built_in.repo.is_empty() && app.repo == built_in.repo)) {
            settings.apps.push(built_in);
        }
    }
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
        let group = format!("-{}", child.id());
        let terminated = Command::new("kill").args(["-TERM", "--", group.as_str()]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success());
        if !terminated { let _ = child.kill(); }
        thread::sleep(Duration::from_millis(100));
        let killed = Command::new("kill").args(["-KILL", "--", group.as_str()]).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success());
        if !killed { let _ = child.kill(); }
    }
    #[cfg(not(unix))]
    { let _ = child.kill(); }
}
fn stream_command(mut command: Command, app: &str, paths: &AppPaths, events: &Sender<Event>, label: &str, cancel: &CancelSignal<'_>) -> Result<(), String> {
    if cancel.is_cancelled() { return Err(cancel.reason().into()); }
    #[cfg(unix)] {
        use std::os::unix::process::CommandExt;
        command.process_group(0);
    }
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| format!("Не удалось запустить процесс: {e}"))?;
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (tx, rx) = std::sync::mpsc::sync_channel::<String>(64);
    let streams: Vec<Box<dyn Read + Send>> = [stdout.map(|s| Box::new(s) as Box<dyn Read + Send>), stderr.map(|s| Box::new(s) as Box<dyn Read + Send>)].into_iter().flatten().collect();
    let mut readers = Vec::new();
    for stream in streams {
        let sender = tx.clone();
        readers.push(thread::spawn(move || {
            let mut reader = stream;
            let mut buffer = [0u8; 2048];
            loop { match reader.read(&mut buffer) { Ok(0) | Err(_) => break, Ok(count) => if sender.send(String::from_utf8_lossy(&buffer[..count]).into_owned()).is_err() { break; } } }
        }));
    }
    drop(tx);
    let mut chunks = 0usize;
    let mut cancelled = false;
    loop {
        if cancel.is_cancelled() {
            cancelled = true;
            terminate_child_tree(&mut child);
            break;
        }
        match rx.recv_timeout(Duration::from_millis(100)) {
            Ok(chunk) => {
                chunks += 1;
                send_log_batch(events, paths, app, chunk.lines().map(str::to_string).collect());
                let fraction: f32 = (0.18_f32 + chunks as f32 / (chunks as f32 + 16.0_f32) * 0.72_f32).min(0.9_f32);
                let _ = events.try_send(Event::Progress(app.to_string(), fraction, label.to_string()));
            }
            Err(std::sync::mpsc::RecvTimeoutError::Timeout) => {}
            Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => break,
        }
    }
    drop(rx);
    for reader in readers { let _ = reader.join(); }
    let status = child.wait().map_err(|e| format!("Не удалось дождаться завершения процесса: {e}"))?;
    if cancelled { return Err(cancel.reason().into()); }
    if status.success() { Ok(()) } else { Err(format!("Процесс завершился с кодом {}", status.code().unwrap_or(-1))) }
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
    let mut command = Command::new("flatpak");
    if user_only { command.arg("--user"); }
    let output = command.args(["list", "--app", "--columns=application,name"]).output().ok()?;
    if !output.status.success() { return None; }
    let expected = flatpak_ref(app);
    String::from_utf8_lossy(&output.stdout).lines().find_map(|line| {
        let (id, name) = line.split_once('\t').unwrap_or((line.trim(), ""));
        (expected.is_some_and(|expected_id| id.trim() == expected_id)
            || name.trim().eq_ignore_ascii_case(&app.name))
            .then(|| id.trim().to_string())
    })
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
    is_executable_file(&paths.launch_binary(app))
        && (pinned_branch(app).is_none() || paths.install_marker(app).is_file())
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
    let app_id = flatpak_ref(app).ok_or_else(|| "Не настроен официальный Flatpak app ID".to_string())?;
    let verified = matches!((app.name.as_str(), app_id),
        ("OBS Studio", "com.obsproject.Studio")
        | ("EasyEffects", "com.github.wwmm.easyeffects"));
    if !verified { return Err("Для этой записи не подтверждён официальный Flatpak из Flathub".into()); }
    let _ = events.send(Event::Progress(app.name.clone(), 0.14, "Проверка официального Flathub для пользователя…".into()));
    ensure_user_flatpak_remote("flathub", "https://flathub.org/repo/flathub.flatpakrepo", &app.name, paths, events, cancel)?;
    let _ = events.send(Event::Progress(app.name.clone(), 0.38, format!("Установка официального {} из Flathub…", app.name)));
    let mut install = Command::new("flatpak");
    install.args(["install", "--user", "--assumeyes", "--noninteractive", "flathub", app_id]);
    stream_command(install, &app.name, paths, events, "Установка приложения через Flatpak…", cancel)
        .map_err(|error| format!("Flatpak не установил {}: {error}", app.name))?;
    user_external_app_id(app).map(|id| format!("{} установлен для пользователя из официального Flathub ({id}); ярлык добавляет Flatpak и он работает без Nexora", app.name))
        .ok_or_else(|| format!("Flatpak завершил установку, но {} не найден в пользовательском списке приложений", app.name))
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
    let (url, checksum) = flatpak_download(app).ok_or_else(|| "Для архитектуры этой системы не найден проверенный официальный Flatpak-релиз".to_string())?;
    if !url.starts_with("https://github.com/storytold/") || checksum.len() != 64 || !checksum.chars().all(|c| c.is_ascii_hexdigit()) {
        return Err("Ссылка или SHA-256 официального релиза не прошли встроенную проверку".into());
    }
    if !command_available("flatpak") { return Err("Flatpak не установлен. Nexora не сможет устанавливать приложения, пока Flatpak не появится в системе.".into()); }
    let cache = dirs::cache_dir().unwrap_or_else(|| dirs::home_dir().unwrap_or_else(|| PathBuf::from("." )).join(".cache")).join("nexora/official-flatpak");
    fs::create_dir_all(&cache).map_err(|error| format!("Не удалось создать кэш загрузок {}: {error}", cache.display()))?;
    let file = unique_flatpak_cache_path(&cache, app)?;
    let _ = events.send(Event::Progress(app.name.clone(), 0.12, "Загрузка официального Flatpak из GitHub…".into()));
    if let Err(error) = download_release_asset(url, &file, &app.name, paths, events, cancel) { let _ = fs::remove_file(&file); return Err(error); }
    let actual = match sha256_file(&file) {
        Ok(digest) => digest,
        Err(error) => { let _ = fs::remove_file(&file); return Err(error); }
    };
    if !actual.eq_ignore_ascii_case(checksum) { let _ = fs::remove_file(&file); return Err("SHA-256 официального файла не совпал; файл удалён и установка отменена".into()); }
    let _ = events.send(Event::Progress(app.name.clone(), 0.55, "Установка проверенного Flatpak-файла для текущего пользователя…".into()));
    let mut install = Command::new("flatpak");
    install.args(["install", "--user", "--assumeyes", "--noninteractive"]).arg(&file);
    stream_command(install, &app.name, paths, events, "Установка официального Flatpak…", cancel)
        .map_err(|error| format!("Flatpak не установил приложение: {error}"))?;
    user_external_app_id(app).map(|id| format!("Установлено независимо от Nexora через Flatpak ({id}); ярлык создаёт Flatpak для KDE. Файл установки оставлен в кэше: {}", file.display()))
        .ok_or_else(|| "Flatpak завершился, но Nexora не обнаружила приложение в пользовательском списке. Проверьте меню KDE и `flatpak list --user --app`; исходный файл оставлен в кэше.".into())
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
    let stem = desktop_stem(app);
    let desktop_name = format!("{stem}.desktop");
    let files = [
        paths.binary(app),
        paths.launch_binary(app),
        home.join(".local/bin").join(&app.binary),
        home.join(".local/share/applications").join(&desktop_name),
        desktop_user_dir(&home).join(&desktop_name),
        home.join(".local/share/icons").join(format!("{stem}.png")),
    ];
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
        None => settings.apps.iter().filter(|app| catalog_install_enabled(app) && !is_external_catalog_app(app) && !is_archived_catalog_app(app) && app_is_installed(app, paths)).cloned().collect(),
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
        let binary = paths.launch_binary(app);
        let installed = app_is_installed(app, paths);
        let mut state = AppState { installed, disk_size: fs::metadata(&binary).map(|metadata| metadata.len()).unwrap_or(0), ..Default::default() };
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
    let binary = safe_folder(&app.binary);
    if !binary.is_empty() { return binary; }
    let name = safe_folder(&app.name);
    if name.is_empty() { "nexora-app".into() } else { name }
}
fn desktop_exec(path: &Path) -> String {
    path.to_string_lossy().replace('\\', "\\\\").replace('"', "\\\"").replace('%', "%%")
}
fn desktop_value(value: &str) -> String {
    value.replace('\\', "\\\\").replace('\n', "\\n").replace('\r', "\\r").replace('\t', "\\t")
}
fn desktop_user_dir(home: &Path) -> PathBuf {
    Command::new("xdg-user-dir").arg("DESKTOP").output().ok()
        .and_then(|output| String::from_utf8(output.stdout).ok())
        .map(|value| PathBuf::from(value.trim()))
        .filter(|path| path.is_absolute())
        .unwrap_or_else(|| home.join("Desktop"))
}
fn create_shortcut(app: &AppEntry, paths: &AppPaths) -> Result<(), String> {
    let home = dirs::home_dir().ok_or_else(|| "Не удалось определить домашнюю папку".to_string())?;
    let applications = home.join(".local/share/applications");
    let icon_dir = home.join(".local/share/icons");
    fs::create_dir_all(&applications).map_err(|error| format!("Не удалось создать папку меню приложений: {error}"))?;
    fs::create_dir_all(&icon_dir).map_err(|error| format!("Не удалось создать папку значков: {error}"))?;
    let stem = desktop_stem(app);
    let icon = icon_dir.join(format!("{stem}.png"));
    check_replaceable_regular_file(&icon)?;
    let app_icon = paths.app(app).join("assets/icon.png");
    let fallback_icon = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/icon.png");
    if let Some(icon_bytes) = bundled_icon_bytes(app) {
        image::load_from_memory(icon_bytes).map_err(|error| format!("Встроенный значок {} повреждён: {error}", app.name))?;
        let staged_icon = unique_sibling_path(&icon, "icon")?;
        if let Err(error) = fs::write(&staged_icon, icon_bytes) {
            let _ = fs::remove_file(&staged_icon);
            return Err(install_io_error("подготовить значок", &icon, &error));
        }
        if let Err(error) = fs::rename(&staged_icon, &icon) {
            let _ = fs::remove_file(&staged_icon);
            return Err(install_io_error("установить значок", &icon, &error));
        }
    } else {
        let source_icon = if image::open(&app_icon).is_ok() { app_icon } else { fallback_icon };
        if image::open(&source_icon).is_err() { return Err("Не найден корректный PNG-значок приложения или Nexora".into()); }
        let staged_icon = unique_sibling_path(&icon, "icon")?;
        if let Err(error) = fs::copy(&source_icon, &staged_icon) {
            let _ = fs::remove_file(&staged_icon);
            return Err(install_io_error("подготовить значок", &icon, &error));
        }
        if let Err(error) = fs::rename(&staged_icon, &icon) {
            let _ = fs::remove_file(&staged_icon);
            return Err(install_io_error("установить значок", &icon, &error));
        }
    }

    let executable = paths.launch_binary(app);
    if !is_executable_file(&executable) { return Err(format!("Исполняемый файл не найден или не запускается: {}", executable.display())); }
    let project = paths.project(app);
    fs::create_dir_all(&project).map_err(|error| format!("Не удалось создать папку проектов: {error}"))?;
    let comment = if pinned_branch(app).is_some() { "IDE для Python и других текстовых файлов" } else { "Приложение из каталога Nexora" };
    let filename = format!("{stem}.desktop");
    let desktop_path = applications.join(&filename);
    check_replaceable_regular_file(&desktop_path)?;
    let desktop = format!(
        "[Desktop Entry]\nType=Application\nName={}\nComment={}\nExec=\"{}\"\nPath={}\nIcon={}\nTerminal=false\nCategories=Utility;Development;\n",
        desktop_value(&app.name), desktop_value(comment), desktop_exec(&executable), desktop_value(&project.display().to_string()), desktop_value(&icon.display().to_string())
    );
    let temporary = unique_sibling_path(&desktop_path, "desktop")?;
    if let Err(error) = fs::write(&temporary, &desktop) {
        let _ = fs::remove_file(&temporary);
        return Err(install_io_error("записать временный ярлык", &temporary, &error));
    }
    #[cfg(unix)] {
        use std::os::unix::fs::PermissionsExt;
        if let Err(error) = fs::set_permissions(&temporary, fs::Permissions::from_mode(0o755)) {
            let _ = fs::remove_file(&temporary);
            return Err(format!("Не удалось сделать ярлык запускаемым: {error}"));
        }
    }
    if Command::new("desktop-file-validate").arg(&temporary).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| !status.success()) {
        let _ = fs::remove_file(&temporary);
        return Err("desktop-file-validate отклонил созданный ярлык".into());
    }
    fs::rename(&temporary, &desktop_path).map_err(|error| {
        let _ = fs::remove_file(&temporary);
        format!("Не удалось установить ярлык в меню приложений: {error}")
    })?;

    let desktop_dir = desktop_user_dir(&home);
    if desktop_dir.is_dir() {
        let desktop_copy = desktop_dir.join(&filename);
        check_replaceable_regular_file(&desktop_copy)
            .map_err(|error| format!("Ярлык KDE обновлён, но копия рабочего стола не заменена: {error}"))?;
        let temporary_copy = unique_sibling_path(&desktop_copy, "desktop-copy")
            .map_err(|error| format!("Ярлык KDE обновлён, но не удалось подготовить копию рабочего стола: {error}"))?;
        if let Err(error) = fs::copy(&desktop_path, &temporary_copy) {
            let _ = fs::remove_file(&temporary_copy);
            return Err(format!("Ярлык KDE обновлён, но не удалось скопировать его на рабочий стол: {}", install_io_error("скопировать ярлык", &desktop_copy, &error)));
        }
        #[cfg(unix)] {
            use std::os::unix::fs::PermissionsExt;
            if let Err(error) = fs::set_permissions(&temporary_copy, fs::Permissions::from_mode(0o755)) {
                let _ = fs::remove_file(&temporary_copy);
                return Err(format!("Ярлык KDE обновлён, но не удалось подготовить ярлык рабочего стола: {}", install_io_error("установить права ярлыка", &temporary_copy, &error)));
            }
        }
        if let Err(error) = fs::rename(&temporary_copy, &desktop_copy) {
            let _ = fs::remove_file(&temporary_copy);
            return Err(format!("Ярлык KDE обновлён, но не удалось заменить ярлык рабочего стола: {}", install_io_error("заменить ярлык", &desktop_copy, &error)));
        }
    }
    let _ = Command::new("update-desktop-database").arg(&applications).stdout(Stdio::null()).stderr(Stdio::null()).status();
    for command in ["kbuildsycoca6", "kbuildsycoca5"] {
        if Command::new(command).arg("--noincremental").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success()) { break; }
    }
    Ok(())
}
fn remove_shortcut(app: &AppEntry) -> Result<(), String> {
    let home = dirs::home_dir().ok_or_else(|| "Не удалось определить домашнюю папку".to_string())?;
    let stem = desktop_stem(app);
    let applications = home.join(".local/share/applications");
    let icon = home.join(".local/share/icons").join(format!("{stem}.png"));
    let desktop = desktop_user_dir(&home).join(format!("{stem}.desktop"));
    for path in [applications.join(format!("{stem}.desktop")), desktop, icon] {
        match fs::remove_file(&path) {
            Ok(()) => {},
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {},
            Err(error) => return Err(format!("Не удалось удалить {}: {error}", path.display())),
        }
    }
    let _ = Command::new("update-desktop-database").arg(&applications).stdout(Stdio::null()).stderr(Stdio::null()).status();
    for command in ["kbuildsycoca6", "kbuildsycoca5"] {
        if Command::new(command).arg("--noincremental").stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success()) { break; }
    }
    Ok(())
}
fn manifest_binary_names(source: &Path) -> Vec<String> {
    let Ok(contents) = fs::read_to_string(source.join("Cargo.toml")) else { return Vec::new(); };
    let mut section = String::new();
    let mut names = Vec::new();
    for line in contents.lines().map(str::trim) {
        if line.starts_with('[') { section = line.to_string(); continue; }
        if section == "[package]" || section == "[[bin]]" {
            if let Some((key, value)) = line.split_once('=') {
                if key.trim() == "name" {
                    let value = value.split('#').next().unwrap_or("").trim().trim_matches('"').trim_matches('\'');
                    if !value.is_empty() { names.push(value.to_string()); }
                }
            }
        }
    }
    names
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
fn normalized_binary_name(name: &str) -> String {
    name.chars().filter(|character| character.is_ascii_alphanumeric()).flat_map(char::to_lowercase).collect()
}
fn verify_ruststudio_source(source: &Path) -> Result<(), String> {
    let origin = run_cmd("git", &["remote", "get-url", "origin"], Some(source))?;
    let normalized_origin = origin.trim().trim_end_matches(".git").trim_end_matches('/');
    let normalized_expected = RUSTSTUDIO_REPO.trim_end_matches(".git").trim_end_matches('/');
    if normalized_origin != normalized_expected {
        return Err(format!("Проверка источника RUSTSTUDIO-IDE не пройдена: origin указывает на {}", origin.trim()));
    }
    let branch = run_cmd("git", &["branch", "--show-current"], Some(source))?;
    let branch = branch.trim();
    let local_ref = format!("refs/heads/{branch}");
    let upstream = run_cmd("git", &["for-each-ref", "--format=%(upstream:short)", local_ref.as_str()], Some(source))?;
    if upstream.trim() != format!("origin/{RUSTSTUDIO_BRANCH}") {
        return Err(format!("Проверка источника RUSTSTUDIO-IDE не пройдена: нужна ветка {RUSTSTUDIO_BRANCH}, найдено {}", upstream.trim()));
    }
    if !manifest_binary_names(source).iter().any(|name| name == RUSTSTUDIO_BINARY) {
        return Err(format!("В проверенной ветке RUSTSTUDIO-IDE Cargo.toml не объявляет бинарник {RUSTSTUDIO_BINARY}"));
    }
    Ok(())
}
fn find_built_binary(app: &AppEntry, source: &Path) -> Result<PathBuf, String> {
    let release = source.join("target/release");
    let mut expected = vec![app.binary.clone(), app.name.to_lowercase()];
    if app.name == "NexoraStudio" { expected.extend(["nexora-studio".into(), "kadrix-studio".into()]); }
    expected.sort();
    expected.dedup();
    for name in &expected {
        let candidate = release.join(name);
        if is_executable_file(&candidate) { return Ok(candidate); }
    }
    let mut declared = manifest_binary_names(source);
    declared.sort();
    declared.dedup();
    let outputs = declared.iter().map(|name| (name, release.join(name)))
        .filter(|(_, path)| is_executable_file(path)).collect::<Vec<_>>();
    let expected_names = expected.iter().map(|name| normalized_binary_name(name)).collect::<HashSet<_>>();
    let matches = outputs.iter().filter(|(name, _)| expected_names.contains(&normalized_binary_name(name))).collect::<Vec<_>>();
    if matches.len() == 1 { return Ok(matches[0].1.clone()); }
    if matches.len() > 1 {
        return Err(format!("В target/release найдено несколько бинарников, совпадающих с именем {}: {}. Уточните binary в каталоге приложения.", app.binary, matches.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ")));
    }
    if outputs.len() == 1 { return Ok(outputs[0].1.clone()); }
    if outputs.is_empty() {
        return Err(format!("Не найден исполняемый файл для «{}». Ожидалось «{}»; Cargo.toml объявляет: {}", app.name, app.binary, if declared.is_empty() { "нет бинарных целей".into() } else { declared.join(", ") }));
    }
    Err(format!("Cargo собрал несколько бинарников без однозначного соответствия «{}»: {}. Сборка остановлена, случайный файл не выбран.", app.binary, outputs.iter().map(|(name, _)| name.as_str()).collect::<Vec<_>>().join(", ")))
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
fn build_app(app: &AppEntry, paths: &AppPaths, native: bool, events: &Sender<Event>, cancel: &CancelSignal<'_>) -> bool {
    if cancel.is_cancelled() {
        let _ = events.send(Event::Finished(app.name.clone(), false, cancel.reason().into()));
        return false;
    }
    let source = paths.app(app);
    if pinned_branch(app).is_some() {
        if let Err(error) = verify_ruststudio_source(&source) {
            send_log(events, paths, &app.name, error.clone());
            let _ = events.send(Event::Finished(app.name.clone(), false, "Проверка версии RUSTSTUDIO-IDE не пройдена. Подробности в журнале".into()));
            return false;
        }
    }
    let _ = events.send(Event::Progress(app.name.clone(), 0.18, "Сборка программы (cargo build --release)…".into()));
    let mut command = Command::new("cargo");
    command.args(["build", "--release"]).current_dir(&source);
    if native { command.env("RUSTFLAGS", "-C target-cpu=native"); }
    let mut successful_install = false;
    match stream_command(command, &app.name, paths, events, "Сборка программы (cargo build --release)…", cancel) {
        Ok(()) => {
            let built = match find_built_binary(app, &source) {
                Ok(path) => path,
                Err(error) => {
                    send_log(events, paths, &app.name, error.clone());
                    let _ = events.send(Event::Finished(app.name.clone(), false, error));
                    return false;
                }
            };
            if built.file_name().and_then(|name| name.to_str()) != Some(app.binary.as_str()) {
                send_log(events, paths, &app.name, format!("Cargo создал бинарник «{}» вместо настроенного «{}»; выбран однозначный выход Cargo.toml", built.file_name().and_then(|name| name.to_str()).unwrap_or("неизвестно"), app.binary));
            }
            let dependencies = inspect_binary_dependencies(&built);
            if dependencies.components.iter().any(|dependency| dependency.status == DependencyStatus::Missing) {
                let missing = dependencies.components.iter().filter(|dependency| dependency.status == DependencyStatus::Missing)
                    .map(|dependency| dependency.library.clone()).collect::<Vec<_>>();
                let mut info = collect_app_info(app, paths, Some(&built));
                info.dependencies = dependencies;
                let _ = events.send(Event::AppInfoReady(info));
                let _ = events.send(Event::Finished(app.name.clone(), false, format!("Установка остановлена: отсутствуют необходимые библиотеки: {}. Откройте сведения о программе", missing.join(", "))));
                return false;
            }
            if cancel.is_cancelled() {
                let _ = events.send(Event::Finished(app.name.clone(), false, cancel.reason().into()));
                return false;
            }
            let _ = events.send(Event::Progress(app.name.clone(), 0.82, "Установка новой версии…".into()));
            let local_bin = dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".local/bin").join(&app.binary);
            let targets = [paths.binary(app), local_bin];
            match install_executables_atomically_with(&built, &targets, |_, _| {
                if cancel.is_cancelled() { Err(cancel.reason().to_string()) } else { Ok(()) }
            }) {
                Ok(cleanup_warnings) => {
                    send_log(events, paths, &app.name, format!("Бинарник {} установлен атомарно; прежние версии сохранены до завершения замены всех копий", built.display()));
                    let shortcut_warning = match create_shortcut(app, paths) {
                        Ok(()) => { send_log(events, paths, &app.name, "Ярлык KDE проверен и указывает на актуальный Nexora/Bin".into()); None }
                        Err(error) => { send_log(events, paths, &app.name, format!("Бинарники установлены, но обработка ярлыка завершилась не полностью: {error}")); Some(error) }
                    };
                    let marker_result = if shortcut_warning.is_some() { Ok(()) }
                        else if pinned_branch(app).is_some() { fs::write(paths.install_marker(app), b"release-built\n") }
                        else { Ok(()) };
                    match marker_result {
                        Ok(()) => {
                            let mut status = if let Some(warning) = shortcut_warning.as_ref() {
                                format!("Бинарники установлены, но обработка ярлыка завершилась с ошибкой: {warning}")
                            } else {
                                successful_install = true;
                                "Установка завершена. Новая версия будет использована при следующем запуске; уже работающие экземпляры продолжат работу со старой версией.".to_string()
                            };
                            if !cleanup_warnings.is_empty() { status.push_str(&format!(" Предупреждение очистки: {}", cleanup_warnings.join("; "))); }
                            let _ = events.send(Event::Finished(app.name.clone(), successful_install, status));
                        }
                        Err(error) => {
                            send_log(events, paths, &app.name, format!("Бинарники установлены, но не удалось сохранить маркер RUSTSTUDIO-IDE: {error}"));
                            let _ = events.send(Event::Finished(app.name.clone(), false, format!("Бинарники заменены, но установка RUSTSTUDIO-IDE не завершена: {error}")));
                        }
                    }
                }
                Err(error) => {
                    send_log(events, paths, &app.name, format!("Атомарная установка завершилась с ошибкой: {error}"));
                    let _ = events.send(Event::Finished(app.name.clone(), false, format!("Установка завершилась с ошибкой: {error}")));
                }
            }
        }
        Err(error) => { send_log(events, paths, &app.name, error.clone()); let _ = events.send(Event::Finished(app.name.clone(), false, format!("Сборка не выполнена: {error}"))); }
    }
    successful_install
}
fn process_job(job: Job, settings: &mut Settings, update_cache: &mut HashMap<String, bool>, paths: &AppPaths, events: &Sender<Event>, shutdown: &AtomicBool, operations: &OperationRegistry) {
    let operation = job.operation_app_name().and_then(|name| operations.token(name));
    let cancel = CancelSignal { shutdown, operation };
    if cancel.is_cancelled() {
        if let Some(app) = job.operation_app_name() { let _ = events.send(Event::Finished(app.to_string(), false, cancel.reason().into())); }
        return;
    }
    let guarded_app = match &job {
        Job::Install(app) | Job::Update(app) | Job::Build(app) | Job::CleanBuild(app) | Job::Launch(app) | Job::Remove(app) | Job::Shortcut(app) => Some(app),
        Job::LaunchFile(app, _) => Some(app),
        _ => None,
    };
    if let Some(app) = guarded_app.filter(|app| !catalog_install_enabled(app)) {
        let reason = match catalog_availability(app) {
            CatalogAvailability::InDevelopment => "Приложение в разработке; установка и запуск отключены".to_string(),
            CatalogAvailability::SourceUnverified => "Источник не проверен; установка, сборка, обновление и запуск заблокированы".to_string(),
            CatalogAvailability::UnsupportedArchitecture => "Для этой архитектуры нет проверенного пакета; действие заблокировано".to_string(),
            CatalogAvailability::Available => "Для этой карточки не подтверждён способ установки; действие заблокировано".to_string(),
        };
        let _ = events.send(Event::Finished(app.name.clone(), false, reason));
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
                let _ = events.send(Event::Finished(app.name.clone(), false, "Для системного пакета Nexora сначала должна показать состав изменений и получить подтверждение".into()));
            } else if flatpak_ref(&app).is_some() || app.repo.starts_with("flatpak://") {
                let _ = events.send(Event::Progress(app.name.clone(), 0.06, "Проверка официального источника и подготовка Flatpak…".into()));
                let result = if flatpak_ref(&app).is_some() { install_flatpak_ref(&app, paths, events, &cancel) } else { install_flatpak_release(&app, paths, events, &cancel) };
                match result {
                    Ok(message) => { let _ = events.send(Event::Finished(app.name.clone(), true, message)); }
                    Err(error) => { let _ = events.send(Event::Finished(app.name.clone(), false, format!("Установка не завершена: {error}"))); }
                }
            } else {
            if !settings.apps.iter().any(|item| item.repo == app.repo) { settings.apps.push(app.clone()); save_settings(settings, paths); }
            let target = paths.app(&app);
            let target_existed = target.exists();
            if let Some(parent) = target.parent() { let _ = fs::create_dir_all(parent); }
            let _ = events.send(Event::Progress(app.name.clone(), 0.04, "Получение исходного кода…".into()));
            let clone_from = |repository: &str| {
                let mut command = Command::new("git");
                command.arg("clone").arg("--progress").arg(repository).arg(&target);
                stream_command(command, &app.name, paths, events, "Получение исходного кода…", &cancel)
            };
            let clone_result = match clone_from(&app.repo) {
                Ok(()) => Ok(()),
                Err(primary_error) if app.name == "NexoraStudio" && app.repo == STUDIO_REPO && !cancel.is_cancelled() => {
                    send_log(events, paths, &app.name, format!("Основной репозиторий недоступен, проверяется прежний адрес: {primary_error}"));
                    if !target_existed { let _ = fs::remove_dir_all(&target); }
                    let fallback = clone_from(STUDIO_FALLBACK_REPO);
                    if fallback.is_err() && !target_existed { let _ = fs::remove_dir_all(&target); }
                    fallback
                }
                Err(error) => {
                    if !target_existed && target.exists() { let _ = fs::remove_dir_all(&target); }
                    Err(error)
                }
            };
            if clone_result.is_ok() && pinned_branch(&app).is_some() {
                let _ = events.send(Event::Progress(app.name.clone(), 0.16, "Получение и проверка ветки RUSTSTUDIO-IDE…".into()));
            }
            let checkout_result = match clone_result {
                Ok(()) => match checkout_latest_cargo_branch(&target, &cancel, !target_existed || pinned_branch(&app).is_some(), pinned_branch(&app)) {
                    Ok(selected) => Ok(selected),
                    Err(primary_error) if app.name == "NexoraStudio" && app.repo == STUDIO_REPO && !cancel.is_cancelled() => {
                        send_log(events, paths, &app.name, format!("В основном репозитории нет подходящей Cargo-ветки, проверяется прежний адрес: {primary_error}"));
                        if !target_existed { let _ = fs::remove_dir_all(&target); }
                        let fallback = clone_from(STUDIO_FALLBACK_REPO).and_then(|_| checkout_latest_cargo_branch(&target, &cancel, !target_existed, None));
                        if fallback.is_err() && !target_existed { let _ = fs::remove_dir_all(&target); }
                        fallback
                    }
                    Err(error) => Err(error),
                },
                Err(error) => Err(error),
            };
            match checkout_result {
                Ok((branch, revision)) => { send_log(events, paths, &app.name, format!("Выбрана ветка с Cargo.toml: {branch} ({revision})")); let _ = events.send(Event::Progress(app.name.clone(), 0.18, "Сборка программы…".into())); build_app(&app, paths, settings.native_cpu, events, &cancel); }
                Err(error) => { send_log(events, paths, &app.name, error.clone()); let _ = events.send(Event::Finished(app.name.clone(), false, format!("Установка не выполнена: {error}"))); }
            }
            }
        }
        Job::Update(app) => {
            let source = paths.app(&app);
            let _ = events.send(Event::Progress(app.name.clone(), 0.03, "Проверка обновления…".into()));
            let _ = events.send(Event::Progress(app.name.clone(), 0.08, "Получение кода и проверка текущей ветки…".into()));
            match checkout_latest_cargo_branch(&source, &cancel, pinned_branch(&app).is_some(), pinned_branch(&app)) {
                Ok((branch, revision)) => {
                    send_log(events, paths, &app.name, format!("Обновлена текущая ветка {branch} до {revision}"));
                    if build_app(&app, paths, settings.native_cpu, events, &cancel) { update_cache.insert(app.name.clone(), false); }
                }
                Err(error) => { send_log(events, paths, &app.name, error.clone()); let _ = events.send(Event::Finished(app.name.clone(), false, format!("Не удалось получить обновление: {error}"))); }
            }
        }
        Job::Build(app) => {
            let source = paths.app(&app);
            if pinned_branch(&app).is_some() || !source.join("Cargo.toml").exists() {
                let _ = events.send(Event::Progress(app.name.clone(), 0.08, "Проверка выбранной ветки…".into()));
                match checkout_latest_cargo_branch(&source, &cancel, true, pinned_branch(&app)) {
                    Ok((branch, revision)) => send_log(events, paths, &app.name, format!("Выбрана проверенная Cargo-ветка {branch} ({revision})")),
                    Err(error) => { send_log(events, paths, &app.name, error.clone()); let _ = events.send(Event::Finished(app.name.clone(), false, format!("Сборка остановлена: {error}"))); return; }
                }
            }
build_app(&app, paths, settings.native_cpu, events, &cancel);
        }
        Job::CleanBuild(app) => {
            let source = paths.app(&app);
            let _ = events.send(Event::Progress(app.name.clone(), 0.08, "Очистка предыдущих результатов сборки…".into()));
            let mut command = Command::new("cargo");
            command.args(["clean"]).current_dir(&source);
            match stream_command(command, &app.name, paths, events, "Очистка предыдущих результатов сборки…", &cancel) {
                Ok(()) => { let _ = events.send(Event::Progress(app.name.clone(), 0.18, "Сборка программы…".into())); build_app(&app, paths, settings.native_cpu, events, &cancel); }
                Err(error) => { send_log(events, paths, &app.name, error.clone()); let _ = events.send(Event::Finished(app.name.clone(), false, format!("Не удалось очистить результаты сборки: {error}"))); }
            }
        }
        Job::Remove(app) => {
            if is_external_catalog_app(&app) {
                let _ = events.send(Event::Finished(app.name.clone(), false, "Это приложение обслуживается системным пакетным менеджером или Flatpak; Nexora не удаляет внешние пакеты при удалении записи".into()));
                return;
            }
            let source = paths.app(&app);
            let protected_roots = [&paths.root, &paths.apps, &paths.bin, &paths.projects, &paths.media, &paths.config, &paths.logs];
            let collides_with_other_app = settings.apps.iter().any(|other| {
                (other.name != app.name || other.repo != app.repo) && safe_folder(&other.name) == safe_folder(&app.name)
            });
            if protected_roots.iter().any(|root| source.as_path() == root.as_path()) || collides_with_other_app {
                let _ = events.send(Event::Finished(app.name.clone(), false, "Удаление отменено: папка программы совпадает с защищёнными данными или другой программой".into()));
                return;
            }
            if cancel.is_cancelled() {
                let _ = events.send(Event::Finished(app.name.clone(), false, cancel.reason().into()));
                return;
            }
            // Проектные данные в paths.project(&app) намеренно не затрагиваются.
            let source_result = if source.exists() { fs::remove_dir_all(&source) } else { Ok(()) };
            let shortcut_result = remove_shortcut(&app);
            let _ = fs::remove_file(paths.binary(&app));
            let _ = fs::remove_file(paths.install_marker(&app));
            if let Some(home) = dirs::home_dir() { let _ = fs::remove_file(home.join(".local/bin").join(&app.binary)); }
            match (source_result, shortcut_result) {
                (Ok(()), Ok(())) => { let _ = events.send(Event::Finished(app.name.clone(), true, "Программа удалена из Nexora; проекты сохранены".into())); }
                (Err(error), _) => { let _ = events.send(Event::Finished(app.name.clone(), false, format!("Не удалось удалить программу: {error}"))); }
                (_, Err(error)) => { let _ = events.send(Event::Finished(app.name.clone(), false, format!("Программа удалена, но ярлык не удалён: {error}"))); }
            }
        }
        Job::Launch(app) => {
            if flatpak_ref(&app).is_some() || app.repo.starts_with("flatpak://") {
                if let Some(app_id) = external_app_id(&app) {
                    let mut command = Command::new("flatpak");
                    command.args(["run", app_id.as_str()]).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
                    match spawn_reaped(command) {
                        Ok(()) => { let _ = events.send(Event::Finished(app.name.clone(), true, "Приложение запущено; оно работает независимо от Nexora".into())); }
                        Err(error) => { let _ = events.send(Event::Finished(app.name.clone(), false, format!("Не удалось запустить приложение через Flatpak: {error}"))); }
                    }
                    return;
                }
                if app.repo.starts_with("flatpak://") {
                    let _ = events.send(Event::Finished(app.name.clone(), false, "Установка Flatpak не обнаружена в профиле пользователя".into()));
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
                let _ = events.send(Event::Finished(app.name.clone(), false, "Запуск остановлен: не найдены известные необходимые библиотеки. Откройте сведения о программе".into()));
                return;
            }
            let project = paths.project(&app);
            let _ = fs::create_dir_all(&project);
            let mut command = Command::new(&binary);
            command.current_dir(project).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null());
            match spawn_reaped(command) {
                Ok(()) => { let _ = events.send(Event::Finished(app.name.clone(), true, "Приложение открыто".into())); }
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
            match stream_command(command, package, paths, events, "Установка системного пакета (вывод отображается в журнале)…", &cancel) {
                Ok(()) => { let _ = events.send(Event::PackageFinished(package.to_string(), true, format!("Пакет {package} установлен"))); }
                Err(error) => { let _ = events.send(Event::PackageFinished(package.to_string(), false, format!("Установка {package} не выполнена: {error}. Подробности — в открытом журнале"))); }
            }
        }
        Job::OpenApp(app) => {
            let path = paths.app(&app); let _ = fs::create_dir_all(&path);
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
                Ok(()) => format!("Ярлык {} создан в меню приложений и запускает программу напрямую", app.name),
                Err(error) => format!("Не удалось полностью обновить ярлык {}: {error}", app.name),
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
        "NexoraStudio" => "Монтаж видео, цвет и звук",
        "NexoraRec" => "Запись экрана, игр и стримов в 60 кадров/с",
        "NexoraFX" => "Улучшение микрофона, баса и звукозапись",
        "NexoraPlay" => "Сверхбыстрый видеоплеер и медиатека 4K",
        "NexoraMusic" => "Музыкальный плеер с эквалайзером и усилением баса",
        "NexoraShot" => "Редактор фото, превью и обложек",
        "NexoraGrab" => "Загрузка видео и музыки по ссылке в 4K и MP3",
        "NexoraConvert" => "Конвертер и сжатие видео, аудио и фото",
        "RUSTSTUDIO-IDE" => "IDE для Python и редактирования текстовых файлов",
        "OBS Studio" => "Запись видео и прямые трансляции · официальный Flatpak из Flathub",
        "VLC" => "Универсальный медиаплеер · пакетный менеджер Linux",
        "WordCraft" => "Текстовый редактор DOCX · разработка; самостоятельный Flatpak",
        "PdfCraft" => "Работа с PDF · ранняя alpha; самостоятельный Flatpak",
        "GridCraft" => "Электронные таблицы XLSX · разработка; самостоятельный Flatpak",
        "DeckCraft" => "Презентации PPTX · разработка/alpha; самостоятельный Flatpak",
        "EasyEffects" => "Эквалайзер и звуковые эффекты для PipeWire · официальный Flatpak",
        "NexoraBrowser" => "Планируемый браузер на движке Gecko",
        "NexoraAudio" => "Планируемая обработка и запись звука",
        "NexoraFonts" => "Планируемый просмотр и управление шрифтами",
        "NexoraVoice" => "Планируемая запись и обработка голоса",
        "NexoraColor" => "Планируемый выбор и сохранение цветовых палитр",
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
        let tools = [("Flatpak", "flatpak"), ("ffmpeg", "ffmpeg"), ("ffprobe", "ffmpeg"), ("wf-recorder", "wf-recorder"), ("pactl", "libpulse"), ("yt-dlp", "yt-dlp"), ("cargo", "rust"), ("gh", "github-cli")].into_iter().map(|(name, package)| ToolStatus { name: name.into(), package: package.into(), available: command_exists(if name == "Flatpak" { "flatpak" } else { name }) }).collect();
        Self { cpu, gpu, memory, disk, vaapi, wayland, pipewire, tools }
    }
}
fn command_exists(name: &str) -> bool {
    Command::new("sh").arg("-c").arg(format!("command -v {name} >/dev/null 2>&1")).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success())
}
fn brand_mark(ui: &mut egui::Ui) {
    let (rect, _) = ui.allocate_exact_size(egui::vec2(30.0, 30.0), egui::Sense::hover());
    let painter = ui.painter();
    painter.rect_filled(rect, 8.0, egui::Color32::from_rgb(27, 35, 55));
    painter.rect_stroke(rect, 8.0, egui::Stroke::new(1.0_f32, egui::Color32::from_rgb(78, 112, 226)), egui::StrokeKind::Inside);
    painter.line_segment([egui::pos2(rect.left() + 8.0, rect.bottom() - 7.0), egui::pos2(rect.left() + 13.0, rect.top() + 7.0)], egui::Stroke::new(2.7_f32, egui::Color32::from_rgb(110, 203, 255)));
    painter.line_segment([egui::pos2(rect.left() + 13.0, rect.top() + 7.0), egui::pos2(rect.left() + 18.0, rect.bottom() - 7.0)], egui::Stroke::new(2.7_f32, egui::Color32::from_rgb(150, 120, 255)));
    painter.circle_filled(egui::pos2(rect.right() - 6.0, rect.top() + 6.0), 2.0, egui::Color32::from_rgb(111, 242, 208));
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
.filter(|item| catalog_install_enabled(item) && !is_external_catalog_app(item) && !is_archived_catalog_app(item) && self.states.get(&item.name).is_some_and(|state| state.installed))
                .cloned().into_iter().collect(),
            None => self.settings.apps.iter().filter(|item| catalog_install_enabled(item) && !is_external_catalog_app(item) && !is_archived_catalog_app(item) && self.states.get(&item.name).is_some_and(|state| state.installed)).cloned().collect(),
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
        if is_archived_catalog_app(app) { return false; }
        let query = self.search.to_lowercase();
        query.is_empty() || app.name.to_lowercase().contains(query.as_str()) || description(&app.name).to_lowercase().contains(query.as_str())
    }
    fn app_card(&mut self, ui: &mut egui::Ui, app: AppEntry) {
        let state = self.states.get(&app.name).cloned().unwrap_or_default();
        let palette = launcher_ui::Palette::dark();
        let availability = catalog_availability(&app);
        let install_enabled = catalog_install_enabled(&app);
        let package_pending = system_package(&app).is_some_and(|package| self.pending_packages.contains(package));
        let source_exists = self.paths.app(&app).join(".git").exists();
        let display_name = app.name.strip_prefix("Nexora").filter(|suffix| !suffix.is_empty())
            .map(|suffix| format!("Nexora {suffix}")).unwrap_or_else(|| app.name.clone());
        let texture = self.load_icon(ui.ctx(), &app);
        let card = egui::Frame::new()
            .fill(palette.raised)
            .stroke(egui::Stroke::new(1.0, palette.line))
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
                                    if ui.add_enabled(state.installed && !state.busy && install_enabled && !self.update_check.running && !is_external_catalog_app(&app), egui::Button::new("Проверить обновление")).clicked() { self.request_update_check(Some(app.clone())); ui.close_menu(); }
                                    if ui.add_enabled(source_exists && !state.busy && install_enabled, egui::Button::new("Пересобрать с нуля")).clicked() { if self.enqueue_job(Job::CleanBuild(app.clone())) { let state = self.states.entry(app.name.clone()).or_default(); state.busy = true; state.error = false; state.status = "Очистка и компиляция Rust (Release)…".into(); } ui.close_menu(); }
                                    if ui.button("Открыть папку исходников").clicked() { let _ = self.enqueue_job(Job::OpenApp(app.clone())); ui.close_menu(); }
                                    if ui.button("Открыть папку проектов").clicked() { let _ = self.enqueue_job(Job::OpenProject(app.clone())); ui.close_menu(); }
                                    if ui.add_enabled(state.installed && catalog_launch_enabled(&app) && !is_external_catalog_app(&app), egui::Button::new("Создать ярлык в меню приложений")).clicked() { if self.enqueue_job(Job::Shortcut(app.clone())) { self.notice = "Создаётся ярлык приложения…".into(); } ui.close_menu(); }
                                    if ui.button("Показать журнал").clicked() { self.show_logs = Some(app.name.clone()); ui.close_menu(); }
                                    if ui.add_enabled(!state.busy && install_enabled && !is_external_catalog_app(&app), egui::Button::new("Удалить программу")).clicked() { if self.enqueue_job(Job::Remove(app.clone())) { let state = self.states.entry(app.name.clone()).or_default(); state.busy = true; state.error = false; state.status = "Удаление программы…".into(); } ui.close_menu(); }
                                    if let Some(url) = official_source_url(&app) {
                                        ui.separator();
                                        if ui.button("Официальный источник ↗").clicked() { let _ = self.enqueue_job(Job::OpenPath(PathBuf::from(url))); ui.close_menu(); }
                                    }
                                    if let Some(url) = official_install_guide(&app) {
                                        if ui.button("Источник установщика ↗").clicked() { let _ = self.enqueue_job(Job::OpenPath(PathBuf::from(url))); ui.close_menu(); }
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
                    let source_label = if system_package(&app).is_some() { "Системный пакет" }
                        else if flatpak_ref(&app).is_some() { "Flathub" }
                        else if app.repo.starts_with("flatpak://") { "Flatpak · SHA-256" }
                        else if availability == CatalogAvailability::InDevelopment { "Планируемое приложение" }
                        else if availability == CatalogAvailability::SourceUnverified { "Источник не подтверждён" }
                        else { "Сборка Nexora" };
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
                if state.error {
                    ui.label(egui::RichText::new(&state.status).size(11.0).color(palette.danger));
                }
                ui.add_space(10.0);
                let (label, enabled, job) = if state.busy || package_pending {
                    ("Подготовка…", false, None)
                } else if availability == CatalogAvailability::InDevelopment {
                    ("В разработке", false, None)
                } else if availability == CatalogAvailability::SourceUnverified {
                    ("Источник не проверен", false, None)
                } else if availability == CatalogAvailability::UnsupportedArchitecture {
                    ("Недоступно для этой архитектуры", false, None)
                } else if state.update {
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
            ui.painter().rect_stroke(card.response.rect, 10.0, egui::Stroke::new(1.0, palette.accent), egui::StrokeKind::Inside);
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
        ui.label(egui::RichText::new("При запуске Nexora автоматически переносит старые папки приложений в новую структуру, если целевые каталоги ещё не существуют.").small().color(egui::Color32::GRAY));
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
                if !self.notice.is_empty() { ui.label(egui::RichText::new(&self.notice).small().color(egui::Color32::from_rgb(114, 187, 224))); ui.add_space(5.0); }
                let installed: Vec<AppEntry> = self.settings.apps.iter().filter(|app| self.filtered(app) && self.states.get(&app.name).is_some_and(|state| state.installed)).cloned().collect();
                let available: Vec<AppEntry> = self.settings.apps.iter().filter(|app| self.filtered(app) && !self.states.get(&app.name).is_some_and(|state| state.installed) && catalog_availability(app) == CatalogAvailability::Available).cloned().collect();
                let unverified: Vec<AppEntry> = self.settings.apps.iter().filter(|app| self.filtered(app) && !self.states.get(&app.name).is_some_and(|state| state.installed) && catalog_availability(app) == CatalogAvailability::SourceUnverified).cloned().collect();
                let development: Vec<AppEntry> = self.settings.apps.iter().filter(|app| self.filtered(app) && !self.states.get(&app.name).is_some_and(|state| state.installed) && catalog_availability(app) == CatalogAvailability::InDevelopment).cloned().collect();
                let unsupported: Vec<AppEntry> = self.settings.apps.iter().filter(|app| self.filtered(app) && !self.states.get(&app.name).is_some_and(|state| state.installed) && catalog_availability(app) == CatalogAvailability::UnsupportedArchitecture).cloned().collect();
                match self.page {
                    0 => {
                        ui.label(egui::RichText::new("Устанавливайте и запускайте только приложения с подтверждёнными источниками. Непроверенные карточки остаются видимыми, но заблокированы.").size(13.0).color(egui::Color32::from_rgb(173, 172, 170)));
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
                            ("Источник не проверен", unverified),
                            ("В разработке", development),
                            ("Недоступно для этой архитектуры", unsupported),
                        ] {
                            if apps.is_empty() { continue; }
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
    let icon_image = image::load_from_memory(include_bytes!("../assets/icon.png"))
        .expect("Не удалось загрузить значок Nexora").to_rgba8();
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
    use super::{bundled_icon_bytes, catalog_availability, catalog_install_enabled, catalog_launch_enabled, catalog_status_label, description, explain_git_fetch_error, flatpak_download, flatpak_ref, is_archived_catalog_app, official_license, official_source_url, install_executables_atomically, install_executables_atomically_with, is_executable_file, operation_install_succeeded, system_package, redact_git_credentials, pinned_branch, replace_executable, safe_folder, update_install_target, AppEntry, CatalogAvailability, OperationRegistry, Settings, RUSTSTUDIO_BINARY, RUSTSTUDIO_BRANCH, RUSTSTUDIO_ICON, RUSTSTUDIO_REPO};
    use std::{fs, path::Path, time::{SystemTime, UNIX_EPOCH}};

    #[test]
    fn self_update_targets_user_install_and_refuses_unmanaged_appimage_path() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let root = std::env::temp_dir().join(format!("nexora-update-target-{}-{nonce}", std::process::id()));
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
    fn requested_catalog_apps_have_official_sources_and_license_metadata() {
        let apps = Settings::default().apps;
        for name in ["OBS Studio", "VLC", "WordCraft", "PdfCraft", "GridCraft", "DeckCraft", "EasyEffects"] {
            let app = apps.iter().find(|app| app.name == name).expect("requested app is in the catalog");
            assert!(official_source_url(app).is_some(), "{name} source URL");
            assert!(official_license(app).is_some(), "{name} license");
        }
        assert_eq!(flatpak_ref(apps.iter().find(|app| app.name == "OBS Studio").unwrap()), Some("com.obsproject.Studio"));
        assert_eq!(flatpak_ref(apps.iter().find(|app| app.name == "EasyEffects").unwrap()), Some("com.github.wwmm.easyeffects"));
        assert_eq!(system_package(apps.iter().find(|app| app.name == "VLC").unwrap()), Some("vlc"));
        for name in ["WordCraft", "PdfCraft", "GridCraft", "DeckCraft"] {
            let app = apps.iter().find(|app| app.name == name).unwrap();
            if cfg!(target_arch = "x86_64") || cfg!(target_arch = "aarch64") {
                let (url, sha256) = flatpak_download(app).expect("standalone Flatpak is configured");
                assert!(url.starts_with("https://github.com/storytold/"));
                assert_eq!(sha256.len(), 64);
                assert!(sha256.chars().all(|c| c.is_ascii_hexdigit()));
            } else { assert!(flatpak_download(app).is_none()); }
        }
    }

    #[test]
    fn requested_nexora_cards_have_unique_icons_and_descriptions() {
        let apps = Settings::default().apps;
        for name in ["NexoraBrowser", "NexoraAudio", "NexoraFonts", "NexoraVoice", "NexoraColor"] {
            let app = apps.iter().find(|app| app.name == name).expect("requested card exists");
            let icon = bundled_icon_bytes(app).expect("card has an individual icon");
            assert!(image::load_from_memory(icon).is_ok(), "{name} icon is a valid image");
            assert_ne!(description(name), "Приложение из каталога Nexora", "{name} has an individual description");
        }
        let mut icons = ["NexoraBrowser", "NexoraAudio", "NexoraFonts", "NexoraVoice", "NexoraColor"]
            .into_iter().map(|name| bundled_icon_bytes(apps.iter().find(|app| app.name == name).unwrap()).unwrap().to_vec()).collect::<Vec<_>>();
        icons.sort();
        icons.dedup();
        assert_eq!(icons.len(), 5, "each requested product uses a distinct icon");
    }

    #[test]
    fn unknown_sources_are_labeled_and_block_every_install_or_launch_path() {
        let apps = Settings::default().apps;
        let browser = apps.iter().find(|app| app.name == "NexoraBrowser").unwrap();
        assert_eq!(catalog_availability(browser), CatalogAvailability::InDevelopment);
        assert_eq!(catalog_status_label(browser, false), "В разработке");
        assert!(!catalog_install_enabled(browser));
        assert!(!catalog_launch_enabled(browser));
        for name in ["NexoraAudio", "NexoraFonts", "NexoraVoice", "NexoraColor", "NexoraStudio", "NexoraMusic", "NexoraGrab"] {
            let app = apps.iter().find(|app| app.name == name).unwrap();
            assert_eq!(catalog_availability(app), CatalogAvailability::SourceUnverified, "{name}");
            assert_eq!(catalog_status_label(app, false), "Источник не проверен", "{name}");
            assert!(!catalog_install_enabled(app), "{name} install blocked");
            assert!(!catalog_launch_enabled(app), "{name} launch blocked");
        }
        let color = apps.iter().find(|app| app.name == "NexoraColor").unwrap();
        assert_eq!(pinned_branch(color), None, "NexoraColor never inherits a test-branch choice");
    }

    #[test]
    fn user_approved_ruststudio_branch_is_exact_and_unverified_custom_sources_stay_blocked() {
        let apps = Settings::default().apps;
        let ruststudio = apps.iter().find(|app| app.name == "RUSTSTUDIO-IDE").unwrap();
        assert_eq!(catalog_availability(ruststudio), CatalogAvailability::Available);
        assert_eq!(pinned_branch(ruststudio), Some(RUSTSTUDIO_BRANCH));
        assert!(catalog_install_enabled(ruststudio));
        let mut changed = ruststudio.clone();
        changed.repo = "https://github.com/example/not-the-verified-source.git".into();
        assert_eq!(catalog_availability(&changed), CatalogAvailability::SourceUnverified);
        assert!(!catalog_install_enabled(&changed));
        assert!(!catalog_launch_enabled(&changed));
    }

    #[test]
    fn legacy_catalog_entries_default_to_an_unverified_source() {
        let app: AppEntry = serde_json::from_str(r#"{"name":"Custom","repo":"https://example.invalid/x.git","binary":"x"}"#).unwrap();
        assert_eq!(app.availability, CatalogAvailability::SourceUnverified);
        assert_eq!(catalog_availability(&app), CatalogAvailability::SourceUnverified);
    }

    #[test]
    fn legacy_nexora_apps_are_not_added_to_the_default_catalog() {
        let apps = Settings::default().apps;
        for app in apps.iter().filter(|app| is_archived_catalog_app(app)) { panic!("archived app {} remains in the default catalog", app.name); }
        let legacy = AppEntry { name: "NexoraPlay".into(), repo: "kept".into(), binary: "kept".into(), availability: CatalogAvailability::SourceUnverified };
        assert!(is_archived_catalog_app(&legacy));
    }

    #[test]
    fn folder_names_support_russian_text() {
        assert_eq!(safe_folder("Мой проект Nexora"), "Мой-проект-Nexora");
    }

    #[test]
    fn punctuation_only_names_never_map_to_a_parent_directory() {
        let first = safe_folder("🔥");
        let second = safe_folder("🎬");
        assert!(!first.is_empty());
        assert!(!second.is_empty());
        assert_ne!(first, second);
    }

    #[test]
    fn ascii_folder_names_remain_unchanged() {
        assert_eq!(safe_folder("NexoraStudio"), "NexoraStudio");
        assert_eq!(safe_folder("Nexora-Studio_2"), "Nexora-Studio_2");
    }

    #[test]
    fn automatic_update_checks_default_on_and_last_check_starts_empty() {
        let settings = Settings::default();
        assert!(settings.auto_check_updates);
        assert_eq!(settings.last_update_check, None);
    }

    #[test]
    fn git_fetch_errors_explain_network_and_private_repository_failures() {
        assert!(explain_git_fetch_error("Could not resolve host: github.com", 128).contains("Нет соединения"));
        assert!(explain_git_fetch_error("fatal: Authentication failed", 128).contains("приватный репозиторий"));
    }

    #[test]
    fn git_fetch_logs_redact_credentials_embedded_in_repository_urls() {
        assert_eq!(redact_git_credentials("fatal: https://user:secret@github.com/org/repo.git"), "fatal: https://[данные скрыты]@github.com/org/repo.git");
    }

    #[test]
    fn ruststudio_catalog_entry_uses_the_verified_repository_branch_and_binary() {
        let app = Settings::default().apps.into_iter().find(|app| app.name == "RUSTSTUDIO-IDE").unwrap();
        assert_eq!(app.repo, RUSTSTUDIO_REPO);
        assert_eq!(app.binary, RUSTSTUDIO_BINARY);
        assert_eq!(pinned_branch(&app), Some(RUSTSTUDIO_BRANCH));
        assert!(description(&app.name).contains("Python"));
        assert!(description(&app.name).contains("текстовых файлов"));
    }

    #[test]
    fn ruststudio_icon_is_embedded_as_a_valid_image() {
        assert!(image::load_from_memory(RUSTSTUDIO_ICON).is_ok());
    }

    #[test]
    fn every_catalog_program_has_a_distinct_square_icon() {
        let apps = Settings::default().apps;
        let icons = apps.iter().map(|app| {
            let bytes = bundled_icon_bytes(app).expect("catalog program should have a built-in icon");
            let image = image::load_from_memory(bytes).expect("built-in icon should be a valid image");
            assert_eq!(image.width(), image.height());
            assert!(image.width() >= 256);
            bytes
        }).collect::<Vec<_>>();
        assert!(icons.windows(2).all(|pair| pair[0] != pair[1]));
    }

    #[test]
    fn multi_copy_install_replaces_each_target_and_preserves_source() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let directory = std::env::temp_dir().join(format!("nexora-multi-install-test-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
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
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let directory = std::env::temp_dir().join(format!("nexora-rollback-test-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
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
        assert_eq!(fs::read(&source).unwrap(), b"new executable");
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
        assert!(registry.begin("NexoraRec").is_some());
        assert!(registry.cancel("NexoraStudio"));
        assert!(token.load(std::sync::atomic::Ordering::Acquire));
        registry.finish("NexoraStudio");
        assert!(registry.begin("NexoraStudio").is_some());
    }

    #[cfg(target_os = "linux")]
    #[test]
    fn atomic_update_replaces_an_executable_while_its_old_process_keeps_running() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let directory = std::env::temp_dir().join(format!("nexora-running-update-test-{}-{nonce}", std::process::id()));
        fs::create_dir_all(&directory).unwrap();
        let source = directory.join("new-binary");
        let target = directory.join("running-binary");
        if !Path::new("/usr/bin/sleep").is_file() || !Path::new("/usr/bin/true").is_file() {
            fs::remove_dir_all(directory).unwrap();
            return;
        }
        fs::copy("/usr/bin/true", &source).unwrap();
        fs::copy("/usr/bin/sleep", &target).unwrap();
        use std::os::unix::fs::PermissionsExt;
        fs::set_permissions(&source, fs::Permissions::from_mode(0o755)).unwrap();
        fs::set_permissions(&target, fs::Permissions::from_mode(0o755)).unwrap();

        let mut running = match std::process::Command::new(&target).arg("2").spawn() {
            Ok(child) => child,
            Err(_) => { fs::remove_dir_all(directory).unwrap(); return; }
        };
        std::thread::sleep(std::time::Duration::from_millis(100));
        assert!(running.try_wait().unwrap().is_none(), "old executable should still be running");
        replace_executable(&source, &target).unwrap();
        assert!(running.wait().unwrap().success(), "the old process should finish normally");
        assert!(std::process::Command::new(&target).status().unwrap().success(), "the new executable should run from the replaced path");
        fs::remove_dir_all(directory).unwrap();
    }

    #[cfg(unix)]
    #[test]
    fn self_update_replaces_binary_without_truncating_the_source() {
        let nonce = SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_nanos();
        let directory = std::env::temp_dir().join(format!("nexora-self-update-test-{}-{nonce}", std::process::id()));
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
}
