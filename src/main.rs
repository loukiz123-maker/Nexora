use crossbeam_channel::{unbounded, Receiver, Sender};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs::{self, OpenOptions},
    io::{Read, Write},
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

const STUDIO_REPO: &str = "https://github.com/loukiz123-maker/NexoraStudio.git";
const STUDIO_FALLBACK_REPO: &str = "https://github.com/loukiz123-maker/KadrixStudio.git";

#[derive(Clone, Serialize, Deserialize)]
struct AppEntry {
    name: String,
    repo: String,
    binary: String,
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
struct Settings {
    auto_check_seconds: u64,
    native_cpu: bool,
    apps: Vec<AppEntry>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            auto_check_seconds: 15,
            native_cpu: true,
            apps: vec![
                AppEntry { name: "NexoraStudio".into(), repo: STUDIO_REPO.into(), binary: "nexora-studio".into() },
                AppEntry { name: "NexoraRec".into(), repo: "https://github.com/loukiz123-maker/NexoraRec.git".into(), binary: "nexora-rec".into() },
                AppEntry { name: "NexoraFX".into(), repo: "https://github.com/loukiz123-maker/NexoraFX.git".into(), binary: "nexora-fx".into() },
                AppEntry { name: "NexoraPlay".into(), repo: "https://github.com/loukiz123-maker/NexoraPlay.git".into(), binary: "nexora-play".into() },
                AppEntry { name: "NexoraMusic".into(), repo: "https://github.com/loukiz123-maker/NexoraMusic.git".into(), binary: "nexora-music".into() },
                AppEntry { name: "NexoraShot".into(), repo: "https://github.com/loukiz123-maker/NexoraShot.git".into(), binary: "nexora-shot".into() },
                AppEntry { name: "NexoraGrab".into(), repo: "https://github.com/loukiz123-maker/NexoraGrab.git".into(), binary: "nexora-grab".into() },
                AppEntry { name: "NexoraConvert".into(), repo: "https://github.com/loukiz123-maker/NexoraConvert.git".into(), binary: "nexora-convert".into() },
            ],
        }
    }
}

#[derive(Clone, Default)]
struct AppState {
    installed: bool,
    update: bool,
    busy: bool,
    progress: f32,
    status: String,
    error: bool,
}

#[derive(Clone)]
struct AppPaths {
    root: PathBuf,
    apps: PathBuf,
    bin: PathBuf,
    projects: PathBuf,
    config: PathBuf,
    logs: PathBuf,
}
impl AppPaths {
    fn new() -> Self {
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
        let root = home.join("Nexora");
        Self {
            apps: root.join("Apps"), bin: root.join("Bin"), projects: root.join("Projects"),
            config: root.join("Config"), logs: root.join("Logs"), root,
        }
    }
    fn ensure(&self) {
        for dir in [&self.apps, &self.bin, &self.projects, &self.config, &self.logs] { let _ = fs::create_dir_all(dir); }
        let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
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
    fn launch_binary(&self, entry: &AppEntry) -> PathBuf {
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

enum Job {
    Scan,
    SaveSettings(Settings),
    Install(AppEntry),
    Update(AppEntry),
    Build(AppEntry),
    Remove(AppEntry),
    Launch(AppEntry),
    OpenApp(AppEntry),
    OpenProject(AppEntry),
    Shortcut(AppEntry),
    SelfUpdate,
}
enum Event {
    Scanned(HashMap<String, AppState>),
    Log(String, String),
    Progress(String, f32, String),
    Finished(String, bool, String),
    SelfUpdate(bool),
}

fn safe_folder(name: &str) -> String {
    name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect::<String>().trim_matches('-').to_string()
}
fn apps_config(paths: &AppPaths) -> PathBuf { paths.config.join("apps.json") }
fn preferences_config(paths: &AppPaths) -> PathBuf { paths.config.join("settings.json") }
#[derive(Deserialize)]
struct LegacySettings { apps: Option<Vec<AppEntry>> }
fn load_settings(paths: &AppPaths) -> Settings {
    let mut settings = Settings::default();
    if let Ok(data) = fs::read_to_string(preferences_config(paths)) {
        if let Ok(saved) = serde_json::from_str::<Settings>(&data) {
            settings.auto_check_seconds = saved.auto_check_seconds.max(5);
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
        if (app.name == "KadrixStudio-Pro" || app.name == "KadrixStudio" || app.name == "NexoraStudio") && app.repo.contains("KadrixStudio") {
            app.name = "NexoraStudio".into();
            app.repo = STUDIO_REPO.into();
            app.binary = "nexora-studio".into();
        }
    }
    for built_in in Settings::default().apps {
        if !settings.apps.iter().any(|app| app.repo == built_in.repo || app.name == built_in.name) {
            settings.apps.push(built_in);
        }
    }
    settings
}
fn save_settings(settings: &Settings, paths: &AppPaths) {
    let _ = fs::create_dir_all(&paths.config);
    if let Ok(data) = serde_json::to_string_pretty(&settings.apps) { let _ = fs::write(apps_config(paths), data); }
    #[derive(Serialize)]
    struct Preferences { auto_check_seconds: u64, native_cpu: bool }
    let prefs = Preferences { auto_check_seconds: settings.auto_check_seconds, native_cpu: settings.native_cpu };
    if let Ok(data) = serde_json::to_string_pretty(&prefs) { let _ = fs::write(preferences_config(paths), data); }
}
fn run_cmd(program: &str, args: &[&str], cwd: Option<&Path>) -> Result<String, String> {
    let mut cmd = Command::new(program);
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(dir) = cwd { cmd.current_dir(dir); }
    let output = cmd.output().map_err(|e| format!("Не удалось запустить процесс: {e}"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    if output.status.success() { Ok(text) } else { Err(text) }
}
fn fetch_all_branches(path: &Path) -> Result<(), String> {
    run_cmd("git", &["fetch", "--all", "--prune"], Some(path))?;
    run_cmd("git", &["fetch", "origin", "+refs/heads/*:refs/remotes/origin/*", "--prune"], Some(path))?;
    Ok(())
}
fn latest_remote_cargo_branch(path: &Path) -> Result<(String, String), String> {
    let refs = run_cmd("git", &["branch", "-r", "--sort=-committerdate"], Some(path))?;
    for remote_ref in refs.lines().map(str::trim).filter(|name| !name.is_empty() && *name != "origin/HEAD" && !name.contains(" -> ")) {
        let tree_path = format!("{remote_ref}:Cargo.toml");
        let has_manifest = Command::new("git").arg("cat-file").arg("-e").arg(&tree_path).current_dir(path).stdout(Stdio::null()).stderr(Stdio::null()).status().is_ok_and(|status| status.success());
        if has_manifest {
            let revision = run_cmd("git", &["rev-parse", remote_ref], Some(path))?;
            return Ok((remote_ref.to_string(), revision.trim().to_string()));
        }
    }
    Err("В удалённых ветках origin не найден Cargo.toml".into())
}
fn checkout_latest_cargo_branch(path: &Path) -> Result<(String, String), String> {
    fetch_all_branches(path)?;
    let (remote_ref, revision) = latest_remote_cargo_branch(path)?;
    let dirty = run_cmd("git", &["status", "--porcelain", "--untracked-files=no"], Some(path))?;
    if !dirty.trim().is_empty() { return Err("Есть локальные изменения; переключение ветки отменено".into()); }
    run_cmd("git", &["checkout", "-B", "main", remote_ref.as_str()], Some(path))?;
    Ok((remote_ref, revision))
}
fn send_log(events: &Sender<Event>, paths: &AppPaths, app: &str, line: String) {
    let log = paths.logs.join(safe_folder(app)).join("build.log");
    if let Some(parent) = log.parent() { let _ = fs::create_dir_all(parent); }
    if let Ok(mut file) = OpenOptions::new().create(true).append(true).open(log) { let _ = writeln!(file, "{line}"); }
    let _ = events.send(Event::Log(app.to_string(), line));
}
fn stream_command(mut command: Command, app: &str, paths: &AppPaths, events: &Sender<Event>, label: &str) -> Result<(), String> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| format!("Не удалось запустить процесс: {e}"))?;
    let (stdout, stderr) = (child.stdout.take(), child.stderr.take());
    let (tx, rx) = std::sync::mpsc::channel::<String>();
    let streams: Vec<Box<dyn Read + Send>> = [stdout.map(|s| Box::new(s) as Box<dyn Read + Send>), stderr.map(|s| Box::new(s) as Box<dyn Read + Send>)].into_iter().flatten().collect();
    for stream in streams {
        let sender = tx.clone();
        thread::spawn(move || {
            let mut reader = stream;
            let mut buffer = [0u8; 2048];
            loop { match reader.read(&mut buffer) { Ok(0) | Err(_) => break, Ok(count) => if sender.send(String::from_utf8_lossy(&buffer[..count]).into_owned()).is_err() { break; } } }
        });
    }
    drop(tx);
    let mut chunks = 0usize;
    for chunk in rx {
        chunks += 1;
        for line in chunk.lines() { send_log(events, paths, app, line.to_string()); }
        let fraction = (0.18 + chunks as f32 / (chunks as f32 + 16.0) * 0.72).min(0.9);
        let _ = events.send(Event::Progress(app.to_string(), fraction, label.to_string()));
    }
    let status = child.wait().map_err(|e| format!("Не удалось дождаться завершения процесса: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("Процесс завершился с кодом {}", status.code().unwrap_or(-1))) }
}
fn repo_root() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    let mut candidates: Vec<PathBuf> = exe.ancestors().map(Path::to_path_buf).collect();
    if let Ok(cwd) = std::env::current_dir() { candidates.extend(cwd.ancestors().map(Path::to_path_buf)); }
    candidates.into_iter().find(|p| p.join(".git").exists())
}
fn check_apps(settings: &Settings, paths: &AppPaths, events: &Sender<Event>) {
    let mut states = HashMap::new();
    for app in &settings.apps {
        let path = paths.app(app);
        let installed = is_executable_file(&paths.launch_binary(app));
        let mut state = AppState { installed, ..Default::default() };
        if path.join(".git").exists() {
            let head = run_cmd("git", &["rev-parse", "HEAD"], Some(&path)).ok();
            let latest = fetch_all_branches(&path).and_then(|_| latest_remote_cargo_branch(&path).map(|(_, revision)| revision)).ok();
            state.update = matches!((head, latest), (Some(local), Some(remote)) if local.trim() != remote.trim());
        }
        states.insert(app.name.clone(), state);
    }
    let _ = events.send(Event::Scanned(states));
    if let Some(root) = repo_root() {
        let head = run_cmd("git", &["rev-parse", "HEAD"], Some(&root)).ok();
        let latest = fetch_all_branches(&root).and_then(|_| latest_remote_cargo_branch(&root).map(|(_, revision)| revision)).ok();
        let _ = events.send(Event::SelfUpdate(matches!((head, latest), (Some(local), Some(remote)) if local.trim() != remote.trim())));
    }
}
fn worker(jobs: Receiver<Job>, events: Sender<Event>, paths: AppPaths) {
    let mut settings = load_settings(&paths);
    loop {
        match jobs.recv_timeout(Duration::from_secs(settings.auto_check_seconds.max(5))) {
            Ok(Job::Scan) | Err(crossbeam_channel::RecvTimeoutError::Timeout) => check_apps(&settings, &paths, &events),
            Ok(job) => process_job(job, &mut settings, &paths, &events),
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
    }
}
fn create_shortcut(app: &AppEntry, paths: &AppPaths) {
    let Some(home) = dirs::home_dir() else { return; };
    let applications = home.join(".local/share/applications");
    let icon_dir = home.join(".local/share/icons");
    let _ = fs::create_dir_all(&applications);
    let _ = fs::create_dir_all(&icon_dir);
    let icon = icon_dir.join(format!("{}.png", app.binary));
    let app_icon = paths.app(app).join("assets/icon.png");
    let fallback_icon = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/icon.png");
    let source_icon = if app_icon.is_file() { app_icon } else { fallback_icon };
    if let Err(error) = fs::copy(&source_icon, &icon) { eprintln!("Не удалось установить значок приложения: {error}"); }
    let desktop = format!("[Desktop Entry]\nType=Application\nName={}\nComment=Приложение из каталога Nexora\nExec=\"{}\"\nIcon={}\nTerminal=false\nCategories=Utility;Development;\n", app.name, paths.binary(app).display(), icon.display());
    let _ = fs::write(applications.join(format!("{}.desktop", app.binary)), desktop);
    let _ = Command::new("update-desktop-database").arg(&applications).stdout(Stdio::null()).stderr(Stdio::null()).status();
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
fn newest_release_executable(release: &Path) -> Option<PathBuf> {
    let mut candidates: Vec<(std::time::SystemTime, PathBuf)> = fs::read_dir(release).ok()?.flatten().filter_map(|entry| {
        let path = entry.path();
        let name = path.file_name()?.to_string_lossy().into_owned();
        if !is_executable_file(&path) || name.ends_with(".d") || name == "build" || name == "deps" { return None; }
        let modified = fs::metadata(&path).ok()?.modified().ok()?;
        Some((modified, path))
    }).collect();
    candidates.sort_by(|a, b| b.0.cmp(&a.0));
    candidates.into_iter().next().map(|(_, path)| path)
}
fn find_built_binary(app: &AppEntry, source: &Path) -> Option<PathBuf> {
    let release = source.join("target/release");
    let mut names = vec![app.binary.clone(), app.name.to_lowercase(), app.name.to_lowercase().replace('-', "")];
    names.extend(manifest_binary_names(source));
    if app.name == "NexoraStudio" { names.extend(["nexora-studio".into(), "kadrix-studio".into()]); }
    for name in names {
        let candidate = release.join(&name);
        if is_executable_file(&candidate) { return Some(candidate); }
        let normalized = name.replace('-', "");
        let candidate = release.join(normalized);
        if is_executable_file(&candidate) { return Some(candidate); }
    }
    newest_release_executable(&release)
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
fn build_app(app: &AppEntry, paths: &AppPaths, native: bool, events: &Sender<Event>) {
    let source = paths.app(app);
    let _ = events.send(Event::Progress(app.name.clone(), 0.08, "Сборка программы (cargo build --release)…".into()));
    let mut command = Command::new("cargo");
    command.args(["build", "--release"]).current_dir(&source);
    if native { command.env("RUSTFLAGS", "-C target-cpu=native"); }
    match stream_command(command, &app.name, paths, events, "Сборка программы (cargo build --release)…") {
        Ok(()) => {
            let Some(built) = find_built_binary(app, &source) else {
                send_log(events, paths, &app.name, "Не удалось определить исполняемый файл в target/release".into());
                let _ = events.send(Event::Finished(app.name.clone(), false, "Сборка завершена, но исполняемый файл не найден".into()));
                return;
            };
            let local_bin = dirs::home_dir().unwrap_or_else(|| PathBuf::from(".")).join(".local/bin").join(&app.binary);
            match copy_executable(&built, &paths.binary(app)) {
                Ok(()) => {
                    if let Err(error) = copy_executable(&built, &local_bin) { send_log(events, paths, &app.name, format!("Не удалось скопировать файл в ~/.local/bin: {error}")); }
                    send_log(events, paths, &app.name, format!("Исполняемый файл {} установлен в Nexora/Bin и ~/.local/bin", built.display()));
                    create_shortcut(app, paths);
                    let _ = events.send(Event::Finished(app.name.clone(), true, "Сборка завершена".into()));
                }
                Err(error) => {
                    send_log(events, paths, &app.name, format!("Не удалось установить бинарный файл: {error}"));
                    let _ = events.send(Event::Finished(app.name.clone(), false, "Не удалось установить исполняемый файл".into()));
                }
            }
        }
        Err(error) => { send_log(events, paths, &app.name, error); let _ = events.send(Event::Finished(app.name.clone(), false, "Ошибка сборки. Подробности находятся в журнале".into())); }
    }
}
fn process_job(job: Job, settings: &mut Settings, paths: &AppPaths, events: &Sender<Event>) {
    match job {
        Job::Scan => {},
        Job::SaveSettings(new) => { *settings = new; save_settings(settings, paths); }
        Job::Install(app) => {
            if !settings.apps.iter().any(|item| item.repo == app.repo) { settings.apps.push(app.clone()); save_settings(settings, paths); }
            let target = paths.app(&app);
            let target_existed = target.exists();
            if let Some(parent) = target.parent() { let _ = fs::create_dir_all(parent); }
            let _ = events.send(Event::Progress(app.name.clone(), 0.04, "Клонирование…".into()));
            let clone_from = |repository: &str| {
                let mut command = Command::new("git");
                command.arg("clone").arg("--progress").arg(repository).arg(&target);
                stream_command(command, &app.name, paths, events, "Клонирование…")
            };
            let clone_result = match clone_from(&app.repo) {
                Ok(()) => Ok(()),
                Err(primary_error) if app.name == "NexoraStudio" && app.repo == STUDIO_REPO => {
                    send_log(events, paths, &app.name, format!("Основной репозиторий недоступен, проверяется прежний адрес: {primary_error}"));
                    if !target_existed { let _ = fs::remove_dir_all(&target); }
                    let fallback = clone_from(STUDIO_FALLBACK_REPO);
                    if fallback.is_err() && !target_existed { let _ = fs::remove_dir_all(&target); }
                    fallback
                }
                Err(error) => Err(error),
            };
            let checkout_result = match clone_result {
                Ok(()) => match checkout_latest_cargo_branch(&target) {
                    Ok(selected) => Ok(selected),
                    Err(primary_error) if app.name == "NexoraStudio" && app.repo == STUDIO_REPO => {
                        send_log(events, paths, &app.name, format!("В основном репозитории нет подходящей Cargo-ветки, проверяется прежний адрес: {primary_error}"));
                        if !target_existed { let _ = fs::remove_dir_all(&target); }
                        let fallback = clone_from(STUDIO_FALLBACK_REPO).and_then(|_| checkout_latest_cargo_branch(&target));
                        if fallback.is_err() && !target_existed { let _ = fs::remove_dir_all(&target); }
                        fallback
                    }
                    Err(error) => Err(error),
                },
                Err(error) => Err(error),
            };
            match checkout_result {
                Ok((branch, revision)) => { send_log(events, paths, &app.name, format!("Выбрана последняя ветка с Cargo.toml: {branch} ({revision})")); build_app(&app, paths, settings.native_cpu, events); }
                Err(error) => { send_log(events, paths, &app.name, error); let _ = events.send(Event::Finished(app.name.clone(), false, "Не удалось загрузить проект или найти ветку с Cargo.toml".into())); }
            }
        }
        Job::Update(app) => {
            let source = paths.app(&app);
            match checkout_latest_cargo_branch(&source) {
                Ok((branch, revision)) => { send_log(events, paths, &app.name, format!("Обновлена ветка {branch} до {revision}")); build_app(&app, paths, settings.native_cpu, events); }
                Err(error) => { send_log(events, paths, &app.name, error); let _ = events.send(Event::Finished(app.name.clone(), false, "Не удалось переключиться на последнюю ветку".into())); }
            }
        }
        Job::Build(app) => {
            let source = paths.app(&app);
            if !source.join("Cargo.toml").exists() {
                match checkout_latest_cargo_branch(&source) {
                    Ok((branch, revision)) => send_log(events, paths, &app.name, format!("Найдена ветка с Cargo.toml: {branch} ({revision})")),
                    Err(error) => { send_log(events, paths, &app.name, error); let _ = events.send(Event::Finished(app.name.clone(), false, "Не удалось найти ветку с Cargo.toml".into())); return; }
                }
            }
            build_app(&app, paths, settings.native_cpu, events);
        }
        Job::Remove(app) => {
            let source = paths.app(&app);
            let result = if source.exists() { fs::remove_dir_all(source) } else { Ok(()) };
            let _ = fs::remove_file(paths.binary(&app));
            if let Some(home) = dirs::home_dir() {
                let _ = fs::remove_file(home.join(".local/bin").join(&app.binary));
                let _ = fs::remove_file(home.join(".local/share/applications").join(format!("{}.desktop", app.binary)));
                let _ = fs::remove_file(home.join(".local/share/icons").join(format!("{}.png", app.binary)));
                let applications = home.join(".local/share/applications");
                let _ = Command::new("update-desktop-database").arg(applications).stdout(Stdio::null()).stderr(Stdio::null()).status();
            }
            match result { Ok(()) => { let _ = events.send(Event::Finished(app.name.clone(), true, "Программа удалена из Nexora".into())); }, Err(e) => { let _ = events.send(Event::Finished(app.name.clone(), false, format!("Не удалось удалить программу: {e}"))); } }
        }
        Job::Launch(app) => {
            let binary = paths.launch_binary(&app);
            let project = paths.project(&app);
            let _ = fs::create_dir_all(&project);
            match Command::new(&binary).current_dir(project).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                Ok(_) => { let _ = events.send(Event::Finished(app.name.clone(), true, "Приложение открыто".into())); }
                Err(e) => { let message = format!("Не удалось запустить программу: {e}"); send_log(events, paths, &app.name, format!("{} ({})", message, binary.display())); let _ = events.send(Event::Finished(app.name.clone(), false, message)); }
            }
        }
        Job::OpenApp(app) => { let _ = fs::create_dir_all(paths.app(&app)); let _ = Command::new("xdg-open").arg(paths.app(&app)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn(); }
        Job::OpenProject(app) => { let _ = fs::create_dir_all(paths.project(&app)); let _ = Command::new("xdg-open").arg(paths.project(&app)).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn(); }
        Job::Shortcut(app) => create_shortcut(&app, paths),
        Job::SelfUpdate => {
            if let Some(root) = repo_root() {
                let result = (|| -> Result<(), String> {
                    let local = run_cmd("git", &["rev-parse", "HEAD"], Some(&root))?;
                    let (branch, remote) = checkout_latest_cargo_branch(&root)?;
                    if local.trim() == remote.trim() { return Err("Nexora уже актуальна".into()); }
                    let _ = events.send(Event::Log("Nexora".into(), format!("Выбрана последняя ветка: {branch}")));
                    let status = Command::new("cargo").args(["build", "--release"]).current_dir(&root).status().map_err(|e| e.to_string())?;
                    if !status.success() { return Err("Сборка Nexora завершилась с ошибкой".into()); }
                    let executable = root.join("target/release/nexora");
                    Command::new(executable).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
                    std::process::exit(0);
                })();
                let _ = events.send(Event::SelfUpdate(matches!(result, Ok(()))));
            } else { let _ = events.send(Event::SelfUpdate(false)); }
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
        "NexoraFX" => 5,
        "NexoraPlay" => 7,
        "NexoraMusic" => 1,
        "NexoraShot" => 0,
        "NexoraGrab" => 3,
        "NexoraConvert" => 4,
        _ => (name.bytes().fold(0usize, |sum, b| sum + b as usize) % 6) as u8,
    };
    match variant {
        0 => {
            ui.painter().rect_stroke(rect.shrink(13.0), 7.0, egui::Stroke::new(3.0, white), egui::StrokeKind::Inside);
            ui.painter().circle_stroke(center, 11.0, egui::Stroke::new(3.0, white));
            ui.painter().circle_filled(egui::pos2(rect.right() - 18.0, rect.top() + 18.0), 3.0, white);
        }
        1 => {
            for (i, height) in [15.0, 27.0, 19.0, 32.0, 13.0].iter().enumerate() {
                let x = rect.left() + 15.0 + i as f32 * 8.0;
                ui.painter().line_segment([egui::pos2(x, center.y - *height / 2.0), egui::pos2(x, center.y + *height / 2.0)], egui::Stroke::new(3.0, white));
            }
        }
        2 => {
            ui.painter().circle_stroke(center, 19.0, egui::Stroke::new(3.0, white));
            ui.painter().circle_filled(center, 7.0, white);
        }
        3 => {
            ui.painter().line_segment([egui::pos2(rect.left() + 17.0, center.y - 7.0), egui::pos2(rect.right() - 16.0, center.y - 7.0)], egui::Stroke::new(3.0, white));
            ui.painter().line_segment([egui::pos2(rect.right() - 16.0, center.y + 7.0), egui::pos2(rect.left() + 17.0, center.y + 7.0)], egui::Stroke::new(3.0, white));
            ui.painter().add(egui::Shape::convex_polygon(vec![egui::pos2(rect.right() - 16.0, center.y - 13.0), egui::pos2(rect.right() - 8.0, center.y - 7.0), egui::pos2(rect.right() - 16.0, center.y - 1.0)], white, egui::Stroke::NONE));
            ui.painter().add(egui::Shape::convex_polygon(vec![egui::pos2(rect.left() + 16.0, center.y + 1.0), egui::pos2(rect.left() + 8.0, center.y + 7.0), egui::pos2(rect.left() + 16.0, center.y + 13.0)], white, egui::Stroke::NONE));
        }
        4 => {
            ui.painter().rect_stroke(rect.shrink(13.0), 4.0, egui::Stroke::new(3.0, white), egui::StrokeKind::Inside);
            for y in [center.y - 9.0, center.y, center.y + 9.0] { ui.painter().line_segment([egui::pos2(rect.left() + 20.0, y), egui::pos2(rect.right() - 20.0, y)], egui::Stroke::new(2.0, white)); }
        }
        5 => {
            let points: Vec<egui::Pos2> = (0..10).map(|i| {
                let angle = i as f32 * std::f32::consts::PI / 5.0 - std::f32::consts::FRAC_PI_2;
                let radius = if i % 2 == 0 { 21.0 } else { 9.0 };
                egui::pos2(center.x + angle.cos() * radius, center.y + angle.sin() * radius)
            }).collect();
            ui.painter().add(egui::Shape::convex_polygon(points, white, egui::Stroke::NONE));
        }
        7 => {
            ui.painter().circle_stroke(center, 20.0, egui::Stroke::new(3.0, white));
            ui.painter().add(egui::Shape::convex_polygon(vec![egui::pos2(center.x - 6.0, center.y - 10.0), egui::pos2(center.x + 11.0, center.y), egui::pos2(center.x - 6.0, center.y + 10.0)], white, egui::Stroke::NONE));
        }
        _ => {
            ui.painter().rect_stroke(rect.shrink(12.0), 5.0, egui::Stroke::new(3.0, white), egui::StrokeKind::Inside);
            for y in [rect.top() + 17.0, rect.bottom() - 17.0] {
                ui.painter().circle_filled(egui::pos2(rect.left() + 17.0, y), 2.3, white);
                ui.painter().circle_filled(egui::pos2(rect.right() - 17.0, y), 2.3, white);
            }
            ui.painter().add(egui::Shape::convex_polygon(vec![egui::pos2(center.x - 5.0, center.y - 9.0), egui::pos2(center.x + 9.0, center.y), egui::pos2(center.x - 5.0, center.y + 9.0)], white, egui::Stroke::NONE));
        }
    }
}

struct Nexora {
    settings: Settings,
    paths: AppPaths,
    states: HashMap<String, AppState>,
    jobs: Sender<Job>,
    events: Receiver<Event>,
    page: usize,
    logs: HashMap<String, Vec<String>>,
    icons: HashMap<String, Option<egui::TextureHandle>>,
    show_logs: Option<String>,
    add_repo: String,
    add_name: String,
    add_binary: String,
    search: String,
    notice: String,
    self_update: bool,
}
impl Nexora {
    fn new(cc: &eframe::CreationContext<'_>, jobs: Sender<Job>, events: Receiver<Event>, paths: AppPaths) -> Self {
        let mut settings = load_settings(&paths);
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
        let _ = jobs.send(Job::Scan);
        if settings.apps.is_empty() { settings = Settings::default(); save_settings(&settings, &paths); }
        Self { settings, paths, states: HashMap::new(), jobs, events, page: 0, logs: HashMap::new(), icons: HashMap::new(), show_logs: None, add_repo: String::new(), add_name: String::new(), add_binary: String::new(), search: String::new(), notice: String::new(), self_update: false }
    }
    fn load_icon(&mut self, ctx: &egui::Context, app: &AppEntry) -> Option<egui::TextureHandle> {
        if let Some(icon) = self.icons.get(&app.name) { return icon.clone(); }
        let path = self.paths.app(app).join("assets/icon.png");
        let decoded = image::open(path).ok().map(|image| {
            let rgba = image.to_rgba8();
            let size = [rgba.width() as usize, rgba.height() as usize];
            ctx.load_texture(format!("icon:{}", app.name), egui::ColorImage::from_rgba_unmultiplied(size, rgba.as_raw()), egui::TextureOptions::LINEAR)
        });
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
        let app = AppEntry { name: if self.add_name.trim().is_empty() { short.clone() } else { self.add_name.trim().into() }, repo: url, binary: if self.add_binary.trim().is_empty() { safe_folder(&short).to_lowercase() } else { self.add_binary.trim().into() } };
        if self.settings.apps.iter().any(|item| item.repo == app.repo) { self.notice = "Это приложение уже есть в каталоге".into(); return; }
        self.settings.apps.push(app.clone()); let _ = fs::create_dir_all(self.paths.project(&app)); save_settings(&self.settings, &self.paths); let _ = self.jobs.send(Job::Install(app)); self.notice = "Установка приложения запущена".into(); self.page = 1;
    }
    fn filtered(&self, app: &AppEntry) -> bool {
        self.search.is_empty() || app.name.to_lowercase().contains(&self.search.to_lowercase()) || description(&app.name).to_lowercase().contains(&self.search.to_lowercase())
    }
    fn app_card(&mut self, ui: &mut egui::Ui, app: AppEntry) {
        let state = self.states.get(&app.name).cloned().unwrap_or_default();
        let texture = self.load_icon(ui.ctx(), &app);
        egui::Frame::group(ui.style()).fill(egui::Color32::from_rgb(20, 23, 31)).stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(43, 49, 63))).corner_radius(10.0).inner_margin(12.0).show(ui, |ui| {
            ui.set_min_height(174.0);
            ui.set_min_width(245.0);
            ui.horizontal(|ui| {
                card_icon(ui, &app.name, texture.as_ref());
                ui.add_space(8.0);
                ui.vertical(|ui| {
                    ui.horizontal(|ui| {
                        let (prefix, suffix) = app.name.split_at(app.name.char_indices().find(|(_, c)| !c.is_ascii_alphabetic()).map(|(i, _)| i).unwrap_or_else(|| app.name.len().min(6)));
                        ui.label(egui::RichText::new(prefix).strong().color(egui::Color32::from_rgb(115, 153, 255)));
                        ui.label(egui::RichText::new(suffix).strong().color(egui::Color32::from_rgb(241, 243, 249)));
                    });
                    ui.add(egui::Label::new(egui::RichText::new(description(&app.name)).small().color(egui::Color32::from_rgb(157, 164, 178))).truncate());
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                    let dots = ui.button(egui::RichText::new(egui_phosphor::regular::DOTS_THREE_OUTLINE_VERTICAL).size(19.0));
                    dots.context_menu(|ui| {
                        if ui.button(format!("{}  Пересобрать проект", egui_phosphor::regular::ARROW_CLOCKWISE)).clicked() { let state = self.states.entry(app.name.clone()).or_default(); state.busy = true; state.error = false; state.status = "Сборка программы (cargo build --release)…".into(); let _ = self.jobs.send(Job::Build(app.clone())); ui.close_menu(); }
                        if ui.button(format!("{}  Открыть папку приложения", egui_phosphor::regular::FOLDER_OPEN)).clicked() { let _ = self.jobs.send(Job::OpenApp(app.clone())); ui.close_menu(); }
                        if ui.button(format!("{}  Открыть папку проектов", egui_phosphor::regular::FOLDER_SIMPLE)).clicked() { let _ = self.jobs.send(Job::OpenProject(app.clone())); ui.close_menu(); }
                        if ui.button(format!("{}  Журнал сборки (логи)", egui_phosphor::regular::SCROLL)).clicked() { self.show_logs = Some(app.name.clone()); ui.close_menu(); }
                        if ui.button(format!("{}  Создать ярлык в меню Linux", egui_phosphor::regular::DESKTOP)).clicked() { let _ = self.jobs.send(Job::Shortcut(app.clone())); self.notice = "Ярлык добавлен в меню приложений Linux".into(); ui.close_menu(); }
                        if ui.button(format!("{}  Удалить программу", egui_phosphor::regular::TRASH)).clicked() { let _ = self.jobs.send(Job::Remove(app.clone())); self.states.entry(app.name.clone()).or_default().busy = true; ui.close_menu(); }
                    });
                });
            });
            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("От Nexora · ").small().color(egui::Color32::from_rgb(145, 152, 165)));
                if state.update { ui.label(egui::RichText::new("Обновление доступно").small().color(egui::Color32::from_rgb(248, 160, 69))); }
                else if state.installed { ui.label(egui::RichText::new("Установленная версия 0.1.0").small().color(egui::Color32::from_rgb(104, 207, 144))); }
                else { ui.label(egui::RichText::new("Доступная версия 0.1.0").small().color(egui::Color32::from_rgb(81, 195, 220))); }
            });
            if state.busy { ui.add_space(6.0); ui.add(egui::ProgressBar::new(state.progress).animate(true).text(&state.status)); }
            if state.error {
                ui.add_space(5.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(&state.status).small().color(egui::Color32::from_rgb(245, 122, 112)));
                    if ui.small_button("Журнал").clicked() { self.show_logs = Some(app.name.clone()); }
                });
            }
            ui.add_space(9.0);
            let source_exists = self.paths.app(&app).join(".git").exists();
            let (label, color, job) = if state.busy {
                ("Выполняется…", egui::Color32::from_rgb(47, 57, 76), None)
            } else if state.update {
                ("Обновить", egui::Color32::from_rgb(178, 101, 38), Some(Job::Update(app.clone())))
            } else if state.installed {
                ("Открыть", egui::Color32::from_rgb(37, 45, 59), Some(Job::Launch(app.clone())))
            } else if source_exists {
                ("Собрать", egui::Color32::from_rgb(45, 88, 154), Some(Job::Build(app.clone())))
            } else {
                ("Установить", egui::Color32::from_rgb(37, 45, 59), Some(Job::Install(app.clone())))
            };
            let response = ui.add_sized([ui.available_width(), 33.0], egui::Button::new(label).fill(color).stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(56, 63, 77))));
            if response.clicked() { if let Some(job) = job { let state = self.states.entry(app.name.clone()).or_default(); if matches!(&job, &Job::Install(_) | &Job::Update(_) | &Job::Build(_)) { state.busy = true; state.error = false; state.status = if matches!(&job, &Job::Install(_)) { "Клонирование…".into() } else { "Сборка программы (cargo build --release)…".into() }; } let _ = self.jobs.send(job); } }
        });
        ui.add_space(10.0);
    }
    fn app_grid(&mut self, ui: &mut egui::Ui, apps: Vec<AppEntry>) {
        let available = ui.available_width();
        let columns = ((available / 320.0).floor() as usize).clamp(1, 4);
        ui.columns(columns, |uis| {
            for (index, app) in apps.into_iter().enumerate() { self.app_card(&mut uis[index % columns], app); }
        });
    }
    fn section_title(ui: &mut egui::Ui, title: &str, count: usize) {
        ui.horizontal(|ui| {
            ui.label(egui::RichText::new(title).strong().size(12.0).color(egui::Color32::from_rgb(157, 166, 183)));
            ui.label(egui::RichText::new(format!("{count}")).small().color(egui::Color32::from_rgb(105, 118, 141)));
        });
        ui.add_space(10.0);
    }
    fn add_page(&mut self, ui: &mut egui::Ui) {
        ui.add_space(18.0);
        ui.label(egui::RichText::new("Добавить приложение из GitHub").size(20.0).strong());
        ui.label(egui::RichText::new("Укажите публичный репозиторий с проектом Rust и исполняемым файлом.").color(egui::Color32::from_rgb(160, 167, 180)));
        ui.add_space(15.0);
        egui::Frame::group(ui.style()).inner_margin(20.0).show(ui, |ui| {
            ui.set_max_width(700.0);
            ui.label("Репозиторий (owner/repo или HTTPS-ссылка)"); ui.text_edit_singleline(&mut self.add_repo);
            ui.add_space(9.0); ui.label("Название приложения"); ui.text_edit_singleline(&mut self.add_name);
            ui.add_space(9.0); ui.label("Имя исполняемого файла"); ui.text_edit_singleline(&mut self.add_binary);
            ui.add_space(15.0);
            if ui.add(egui::Button::new("Добавить и установить").fill(egui::Color32::from_rgb(45, 88, 154))).clicked() { self.add_app(); }
        });
    }
    fn architecture_page(&mut self, ui: &mut egui::Ui) {
        ui.add_space(16.0);
        ui.label(egui::RichText::new("АРХИТЕКТУРА NEXORA").size(13.0).strong().color(egui::Color32::from_rgb(156, 167, 186)));
        ui.add_space(12.0);
        let entries = [("Apps", &self.paths.apps, "Исходный код установленных приложений"), ("Bin", &self.paths.bin, "Быстрые исполняемые файлы релизных сборок"), ("Projects", &self.paths.projects, "Проекты пользователя для приложений Nexora"), ("Config", &self.paths.config, "Реестр приложений и настройки Nexora"), ("Logs", &self.paths.logs, "Журналы сборок и обновлений")];
        for (name, path, explanation) in entries {
            egui::Frame::group(ui.style()).fill(egui::Color32::from_rgb(20, 23, 31)).stroke(egui::Stroke::new(1.0, egui::Color32::from_rgb(43, 49, 63))).corner_radius(9.0).inner_margin(14.0).show(ui, |ui| {
                ui.horizontal(|ui| { ui.label(egui::RichText::new(egui_phosphor::regular::FOLDER_OPEN).size(21.0).color(egui::Color32::from_rgb(91, 160, 230))); ui.vertical(|ui| { ui.label(egui::RichText::new(name).strong()); ui.label(egui::RichText::new(explanation).small().color(egui::Color32::GRAY)); ui.label(egui::RichText::new(path.display().to_string()).small().monospace().color(egui::Color32::from_rgb(109, 183, 202))); }); ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { if ui.button("Открыть").clicked() { let _ = Command::new("xdg-open").arg(path).spawn(); } }); });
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
            ui.label("Интервал проверки GitHub"); ui.add(egui::Slider::new(&mut self.settings.auto_check_seconds, 5..=300).suffix(" сек"));
            ui.checkbox(&mut self.settings.native_cpu, "Оптимизировать сборки для процессора (target-cpu=native)");
            ui.add_space(14.0);
            if ui.button("Сохранить настройки").clicked() { save_settings(&self.settings, &self.paths); let _ = self.jobs.send(Job::SaveSettings(self.settings.clone())); self.notice = "Настройки сохранены".into(); }
        });
    }
}
impl eframe::App for Nexora {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        let mut visuals = egui::Visuals::dark();
        visuals.panel_fill = egui::Color32::from_rgb(13, 15, 20);
        visuals.window_fill = egui::Color32::from_rgb(20, 23, 31);
        visuals.extreme_bg_color = egui::Color32::from_rgb(12, 14, 19);
        visuals.widgets.inactive.bg_fill = egui::Color32::from_rgb(27, 31, 41);
        visuals.widgets.hovered.bg_fill = egui::Color32::from_rgb(42, 49, 65);
        visuals.selection.bg_fill = egui::Color32::from_rgb(70, 101, 201);
        ctx.set_visuals(visuals);
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Scanned(mut states) => {
                    for (name, previous) in &self.states {
                        if let Some(current) = states.get_mut(name) {
                            if previous.busy { current.busy = true; current.progress = previous.progress; current.status = previous.status.clone(); }
                            if previous.error { current.error = true; current.status = previous.status.clone(); }
                        }
                    }
                    self.states = states;
                    self.icons.clear();
                }
                Event::Log(app, line) => { let lines = self.logs.entry(app).or_default(); lines.push(line); if lines.len() > 700 { lines.remove(0); } }
                Event::Progress(app, progress, status) => { let state = self.states.entry(app).or_default(); state.busy = true; state.error = false; state.progress = progress; state.status = status; }
                Event::Finished(app, ok, status) => {
                    let state = self.states.entry(app.clone()).or_default();
                    state.busy = false; state.progress = if ok { 1.0 } else { 0.0 }; state.error = !ok; state.status = status.clone();
                    if status == "Сборка завершена" { state.installed = true; state.update = false; }
                    if status == "Программа удалена из Nexora" { state.installed = false; state.update = false; }
                    self.notice = status; let _ = self.jobs.send(Job::Scan);
                }
                Event::SelfUpdate(update) => self.self_update = update,
            }
        }
        if ctx.input(|i| i.key_pressed(egui::Key::K) && i.modifiers.ctrl) { ctx.memory_mut(|memory| memory.request_focus(egui::Id::new("search_apps"))); }
        ctx.request_repaint_after(Duration::from_millis(300));
        egui::TopBottomPanel::top("artcraft_header").frame(egui::Frame::new().fill(egui::Color32::from_rgb(14, 16, 21)).inner_margin(egui::Margin::symmetric(16, 9))).show(ctx, |ui| {
            ui.horizontal_wrapped(|ui| {
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new("NEXORA").size(21.0).strong().color(egui::Color32::from_rgb(227, 232, 246)));
                    ui.add_space(12.0);
                    let tabs = [(0, "Установленные"), (1, "Каталог (не установленные)"), (2, "Обновления"), (3, "Архитектура файлов"), (4, "+ GitHub")];
                    for (page, title) in tabs {
                        let count = if page == 2 { self.states.values().filter(|state| state.update).count() } else { 0 };
                        let label = if page == 2 { format!("{title}  {count}") } else { title.to_string() };
                        let button = ui.add(egui::Button::new(egui::RichText::new(label).size(12.5).color(if self.page == page { egui::Color32::WHITE } else { egui::Color32::from_rgb(164, 170, 184) })).fill(if self.page == page { egui::Color32::from_rgb(35, 42, 58) } else { egui::Color32::TRANSPARENT }).corner_radius(5.0));
                        if button.clicked() { self.page = page; }
                    }
                });
                ui.add_space(10.0);
                ui.horizontal(|ui| {
                    ui.label(egui::RichText::new(egui_phosphor::regular::MAGNIFYING_GLASS).size(16.0).color(egui::Color32::from_rgb(150, 158, 174)));
                    let search = egui::TextEdit::singleline(&mut self.search).id(egui::Id::new("search_apps")).hint_text("Поиск приложений…  Ctrl+K").desired_width(270.0).margin(egui::Margin::symmetric(9, 6));
                    ui.add(search);
                });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui.button(egui::RichText::new(egui_phosphor::regular::GEAR).size(18.0)).on_hover_text("Настройки").clicked() { self.page = 5; }
                    if self.self_update {
                        if ui.button(egui::RichText::new("Обновить Nexora").color(egui::Color32::from_rgb(247, 165, 70))).clicked() { let _ = self.jobs.send(Job::SelfUpdate); }
                    } else if ui.button(egui::RichText::new(egui_phosphor::regular::ARROW_CLOCKWISE).size(17.0)).on_hover_text("Проверить обновление Nexora").clicked() { let _ = self.jobs.send(Job::SelfUpdate); }
                    let updates = self.states.values().filter(|state| state.update).count();
                    ui.button(egui::RichText::new(egui_phosphor::regular::BELL).size(17.0)).on_hover_text(format!("Доступно обновлений: {updates}"));
                    ui.label(egui::RichText::new(format!("Проверка каждые {} сек", self.settings.auto_check_seconds)).small().color(egui::Color32::from_rgb(126, 190, 157)));
                });
            });
        });
        egui::TopBottomPanel::bottom("status_bar").frame(egui::Frame::new().fill(egui::Color32::from_rgb(14, 16, 21)).inner_margin(egui::Margin::symmetric(16, 7))).show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new("ПРОВЕРЕНО ТОЛЬКО ЧТО · ЧЕРЕЗ NEXORA И GITHUB · АРХИТЕКТУРА: ~/Nexora").size(10.0).color(egui::Color32::from_rgb(127, 134, 151)));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| { ui.label(egui::RichText::new(format!("{} приложений", self.settings.apps.len())).small().color(egui::Color32::GRAY)); });
            });
        });
        egui::CentralPanel::default().frame(egui::Frame::new().fill(egui::Color32::from_rgb(13, 15, 20)).inner_margin(egui::Margin::symmetric(24, 14))).show(ctx, |ui| {
            egui::ScrollArea::vertical().auto_shrink([false, false]).show(ui, |ui| {
                if !self.notice.is_empty() { ui.label(egui::RichText::new(&self.notice).small().color(egui::Color32::from_rgb(114, 187, 224))); ui.add_space(5.0); }
                let installed: Vec<AppEntry> = self.settings.apps.iter().filter(|app| self.filtered(app) && self.states.get(&app.name).is_some_and(|state| state.installed)).cloned().collect();
                let available: Vec<AppEntry> = self.settings.apps.iter().filter(|app| self.filtered(app) && !self.states.get(&app.name).is_some_and(|state| state.installed)).cloned().collect();
                let updates: Vec<AppEntry> = self.settings.apps.iter().filter(|app| self.filtered(app) && self.states.get(&app.name).is_some_and(|state| state.update)).cloned().collect();
                match self.page {
                    0 => {
                        Self::section_title(ui, "УСТАНОВЛЕННЫЕ ПРОГРАММЫ", installed.len());
                        if installed.is_empty() { ui.label(egui::RichText::new("Установленные приложения появятся здесь.").color(egui::Color32::GRAY)); }
                        self.app_grid(ui, installed);
                        ui.add_space(14.0);
                        Self::section_title(ui, "ДОСТУПНЫЕ ДЛЯ УСТАНОВКИ", available.len());
                        self.app_grid(ui, available);
                    }
                    1 => { Self::section_title(ui, "ДОСТУПНЫЕ ДЛЯ УСТАНОВКИ", available.len()); self.app_grid(ui, available); }
                    2 => { Self::section_title(ui, "ОБНОВЛЕНИЯ GITHUB", updates.len()); if updates.is_empty() { ui.label(egui::RichText::new("Новых версий пока нет.").color(egui::Color32::GRAY)); } self.app_grid(ui, updates); }
                    3 => self.architecture_page(ui),
                    4 => self.add_page(ui),
                    _ => self.settings_page(ui),
                }
            });
        });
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
fn main() -> eframe::Result<()> {
    let paths = AppPaths::new();
    paths.ensure();
    let (jobs_tx, jobs_rx) = unbounded();
    let (events_tx, events_rx) = unbounded();
    let worker_paths = paths.clone();
    thread::Builder::new().name("nexora-worker".into()).spawn(move || worker(jobs_rx, events_tx, worker_paths)).expect("Не удалось запустить обработчик приложений");
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([1460.0, 900.0]).with_min_inner_size([1060.0, 680.0]).with_title("Nexora"),
        ..Default::default()
    };
    eframe::run_native("Nexora", options, Box::new(move |cc| Ok(Box::new(Nexora::new(cc, jobs_tx, events_rx, paths)))))
}
