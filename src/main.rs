use crossbeam_channel::{unbounded, Receiver, Sender};
use eframe::egui;
use serde::{Deserialize, Serialize};
use std::{
    collections::HashMap,
    fs,
    io::Read,
    path::{Path, PathBuf},
    process::{Command, Stdio},
    thread,
    time::Duration,
};

const FLAGSHIP_REPO: &str = "https://github.com/loukiz123-maker/KadrixStudio.git";

#[derive(Clone, Serialize, Deserialize)]
struct AppEntry {
    name: String,
    repo: String,
    binary: String,
}

#[derive(Clone, Serialize, Deserialize)]
struct Settings {
    install_dir: String,
    auto_check_seconds: u64,
    native_cpu: bool,
    apps: Vec<AppEntry>,
}
impl Default for Settings {
    fn default() -> Self {
        Self {
            install_dir: dirs::home_dir().unwrap_or_else(|| PathBuf::from("."))
                .join("NexoraApps").to_string_lossy().into_owned(),
            auto_check_seconds: 15,
            native_cpu: true,
            apps: vec![AppEntry {
                name: "KadrixStudio-Pro".into(), repo: FLAGSHIP_REPO.into(), binary: "kadrix-studio".into(),
            }],
        }
    }
}

#[derive(Clone, Default)]
struct AppState {
    installed: bool,
    path: Option<PathBuf>,
    update: bool,
    busy: bool,
    progress: f32,
    status: String,
}

enum Job { Scan, UpdateSettings(Settings), Install(AppEntry), Update(AppEntry), Build(AppEntry), Remove(AppEntry), Launch(AppEntry), Open(AppEntry), SelfUpdate }
enum Event {
    Scanned(HashMap<String, AppState>),
    Log(String, String),
    Progress(String, f32, String),
    Finished(String, bool, String),
    SelfUpdate(bool),
}

fn config_path() -> PathBuf {
    dirs::config_dir().unwrap_or_else(|| PathBuf::from("." )).join("nexora").join("apps.json")
}
fn load_settings() -> Settings {
    fs::read_to_string(config_path()).ok().and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
}
fn save_settings(settings: &Settings) {
    let path = config_path();
    if let Some(parent) = path.parent() { let _ = fs::create_dir_all(parent); }
    if let Ok(json) = serde_json::to_string_pretty(settings) { let _ = fs::write(path, json); }
}
fn safe_folder(name: &str) -> String {
    let cleaned: String = name.chars().map(|c| if c.is_ascii_alphanumeric() || c == '-' || c == '_' { c } else { '-' }).collect();
    cleaned.trim_matches('-').to_string()
}
fn nexora_repo_path() -> Option<PathBuf> {
    let executable = std::env::current_exe().ok()?;
    let mut candidates: Vec<PathBuf> = executable.ancestors().map(Path::to_path_buf).collect();
    if let Ok(current) = std::env::current_dir() { candidates.extend(current.ancestors().map(Path::to_path_buf)); }
    candidates.into_iter().find(|candidate| candidate.join(".git").exists())
}
fn app_path(settings: &Settings, app: &AppEntry) -> PathBuf {
    let home = dirs::home_dir().unwrap_or_else(|| PathBuf::from("."));
    let local = home.join("KadrixStudio");
    if app.repo.contains("KadrixStudio") && local.join(".git").exists() { return local; }
    PathBuf::from(&settings.install_dir).join(safe_folder(&app.name))
}
fn run_cmd(program: &str, args: &[&str], cwd: Option<&Path>) -> Result<String, String> {
    let mut cmd = Command::new(program);
    cmd.args(args).stdout(Stdio::piped()).stderr(Stdio::piped());
    if let Some(dir) = cwd { cmd.current_dir(dir); }
    let output = cmd.output().map_err(|e| format!("Не удалось запустить команду: {e}"))?;
    let text = format!("{}{}", String::from_utf8_lossy(&output.stdout), String::from_utf8_lossy(&output.stderr));
    if output.status.success() { Ok(text) } else { Err(text) }
}
fn stream_command(mut command: Command, app: &str, events: &Sender<Event>, label: &str) -> Result<(), String> {
    command.stdout(Stdio::piped()).stderr(Stdio::piped());
    let mut child = command.spawn().map_err(|e| format!("Не удалось запустить процесс: {e}"))?;
    let stdout = child.stdout.take();
    let stderr = child.stderr.take();
    let (line_tx, line_rx) = std::sync::mpsc::channel::<String>();
    let streams: Vec<Box<dyn Read + Send>> = [
        stdout.map(|s| Box::new(s) as Box<dyn Read + Send>),
        stderr.map(|s| Box::new(s) as Box<dyn Read + Send>),
    ].into_iter().flatten().collect();
    for stream in streams {
        let tx = line_tx.clone();
        thread::spawn(move || {
            let mut reader = stream;
            let mut buffer = [0u8; 2048];
            loop {
                match reader.read(&mut buffer) {
                    Ok(0) | Err(_) => break,
                    Ok(count) => { if tx.send(String::from_utf8_lossy(&buffer[..count]).into_owned()).is_err() { break; } }
                }
            }
        });
    }
    drop(line_tx);
    let mut chunks = 0usize;
    for chunk in line_rx {
        chunks += 1;
        for line in chunk.lines() { send_log(events, app, line.to_string()); }
        let progress = (0.18 + (chunks as f32 / (chunks as f32 + 18.0)) * 0.72).min(0.9);
        let _ = events.send(Event::Progress(app.to_string(), progress, label.to_string()));
    }
    let status = child.wait().map_err(|e| format!("Не удалось дождаться завершения процесса: {e}"))?;
    if status.success() { Ok(()) } else { Err(format!("Процесс завершился с кодом {}", status.code().unwrap_or(-1))) }
}

fn worker(jobs: Receiver<Job>, events: Sender<Event>) {
    let mut settings = load_settings();
    loop {
        match jobs.recv_timeout(Duration::from_secs(settings.auto_check_seconds.max(5))) {
            Ok(Job::Scan) | Err(crossbeam_channel::RecvTimeoutError::Timeout) => {
                let mut states = HashMap::new();
                for app in &settings.apps {
                    let path = app_path(&settings, app);
                    let installed = path.join(".git").exists();
                    let mut state = AppState { installed, path: Some(path.clone()), status: if installed { "Установлено".into() } else { "Не установлено".into() }, ..Default::default() };
                    if installed {
                        let _ = Command::new("git").args(["fetch", "--quiet"]).current_dir(&path).stdout(Stdio::null()).stderr(Stdio::null()).status();
                        let upstream = run_cmd("git", &["rev-parse", "--abbrev-ref", "--symbolic-full-name", "@{u}"], Some(&path)).ok();
                        let head = run_cmd("git", &["rev-parse", "HEAD"], Some(&path)).ok();
                        let remote = run_cmd("git", &["rev-parse", "@{u}"], Some(&path)).ok();
                        state.update = match (upstream, head, remote) { (Some(_), Some(h), Some(r)) => h.trim() != r.trim(), _ => false };
                    }
                    states.insert(app.name.clone(), state);
                }
                let _ = events.send(Event::Scanned(states));
                if let Some(repo) = nexora_repo_path() {
                    let fetched = run_cmd("git", &["fetch", "--quiet"], Some(&repo)).is_ok();
                    if fetched {
                        let local = run_cmd("git", &["rev-parse", "HEAD"], Some(&repo)).ok();
                        let remote = run_cmd("git", &["rev-parse", "@{u}"], Some(&repo)).ok();
                        let _ = events.send(Event::SelfUpdate(matches!((local, remote), (Some(l), Some(r)) if l.trim() != r.trim())));
                    }
                }
            }
            Ok(job) => process_job(job, &mut settings, &events),
            Err(crossbeam_channel::RecvTimeoutError::Disconnected) => break,
        }
    }
}
fn send_log(events: &Sender<Event>, app: &str, line: String) { let _ = events.send(Event::Log(app.to_string(), line)); }
fn process_job(job: Job, settings: &mut Settings, events: &Sender<Event>) {
    match job {
        Job::Scan => {},
        Job::UpdateSettings(updated) => *settings = updated,
        Job::Install(app) => {
            let key = app.name.clone();
            if !settings.apps.iter().any(|entry| entry.repo == app.repo) { settings.apps.push(app.clone()); save_settings(settings); }
            let path = app_path(settings, &app);
            let _ = events.send(Event::Progress(key.clone(), 0.05, "Загрузка исходного кода из GitHub".into()));
            if let Some(parent) = path.parent() { let _ = fs::create_dir_all(parent); }
            let mut command = Command::new("git");
            command.arg("clone").arg("--progress").arg(&app.repo).arg(&path);
            match stream_command(command, &key, events, "Клонирование репозитория") {
                Ok(()) => build_app(&app, &path, settings.native_cpu, events),
                Err(err) => { send_log(events, &key, err); let _ = events.send(Event::Finished(key, false, "Ошибка клонирования репозитория".into())); }
            }
        }
        Job::Update(app) => {
            let key = app.name.clone(); let path = app_path(settings, &app);
            let result = run_cmd("git", &["pull", "--ff-only"], Some(&path));
            match result { Ok(out) => { send_log(events, &key, out); build_app(&app, &path, settings.native_cpu, events); }, Err(err) => { send_log(events, &key, err); let _ = events.send(Event::Finished(key, false, "Не удалось обновить: проверьте локальные изменения".into())); } }
        }
        Job::Build(app) => { let path = app_path(settings, &app); build_app(&app, &path, settings.native_cpu, events); }
        Job::Remove(app) => {
            let key = app.name.clone(); let path = app_path(settings, &app);
            match fs::remove_dir_all(&path) { Ok(()) => { let _ = events.send(Event::Finished(key, true, "Приложение удалено".into())); }, Err(e) => { let _ = events.send(Event::Finished(key, false, format!("Ошибка удаления: {e}"))); } }
        }
        Job::Launch(app) => {
            let key = app.name.clone(); let path = app_path(settings, &app);
            let binary = path.join("target/release").join(&app.binary);
            match Command::new(&binary).current_dir(&path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn() {
                Ok(_) => { let _ = events.send(Event::Finished(key, true, "Приложение запущено".into())); }
                Err(e) => { let _ = events.send(Event::Finished(key, false, format!("Не удалось запустить {}: {e}", binary.display()))); }
            }
        }
        Job::Open(app) => {
            let path = app_path(settings, &app);
            let _ = Command::new("xdg-open").arg(path).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn();
        }
        Job::SelfUpdate => {
            let Some(path) = nexora_repo_path() else { let _ = events.send(Event::SelfUpdate(false)); return; };
            let result = (|| -> Result<bool, String> {
                run_cmd("git", &["fetch", "--quiet"], Some(&path)).map_err(|e| e)?;
                let local = run_cmd("git", &["rev-parse", "HEAD"], Some(&path))?;
                let remote = run_cmd("git", &["rev-parse", "@{u}"], Some(&path))?;
                if local.trim() == remote.trim() { return Ok(false); }
                run_cmd("git", &["pull", "--ff-only"], Some(&path))?;
                let status = Command::new("cargo").args(["build", "--release"]).current_dir(&path).status().map_err(|e| e.to_string())?;
                if !status.success() { return Err("Сборка Nexora завершилась с ошибкой".into()); }
                let exe = path.join("target/release/nexora");
                Command::new(exe).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|e| e.to_string())?;
                std::process::exit(0);
            })();
            let _ = events.send(Event::SelfUpdate(matches!(result, Ok(true))));
        }
    }
}
fn build_app(app: &AppEntry, path: &Path, native: bool, events: &Sender<Event>) {
    let key = app.name.clone();
    let _ = events.send(Event::Progress(key.clone(), 0.08, "Подготовка сборки".into()));
    let mut command = Command::new("cargo"); command.args(["build", "--release"]).current_dir(path);
    if native { command.env("RUSTFLAGS", "-C target-cpu=native"); }
    match stream_command(command, &key, events, "Выполняется cargo build --release") {
        Ok(()) => { create_desktop(app, path); let _ = events.send(Event::Finished(key, true, "Сборка завершена".into())); }
        Err(error) => { send_log(events, &key, error); let _ = events.send(Event::Finished(key, false, "Ошибка сборки. Подробности доступны в журнале".into())); }
    }
}
fn create_desktop(app: &AppEntry, path: &Path) {
    let Some(home) = dirs::home_dir() else { return; };
    let dir = home.join(".local/share/applications"); let _ = fs::create_dir_all(&dir);
    let icon = PathBuf::from(env!("CARGO_MANIFEST_DIR")).join("assets/icon.png");
    let content = format!("[Desktop Entry]\nType=Application\nName={}\nExec={}\nIcon={}\nTerminal=false\nCategories=Development;\n", app.name, path.join("target/release").join(&app.binary).display(), icon.display());
    let _ = fs::write(dir.join(format!("{}.desktop", safe_folder(&app.name).to_lowercase())), content);
}

struct Nexora {
    settings: Settings,
    states: HashMap<String, AppState>,
    jobs: Sender<Job>,
    events: Receiver<Event>,
    page: usize,
    logs: HashMap<String, Vec<String>>,
    show_logs: Option<String>,
    add_repo: String,
    add_name: String,
    add_binary: String,
    notice: String,
    self_update: bool,
    last_scan: std::time::Instant,
}
impl Nexora {
    fn new(cc: &eframe::CreationContext<'_>, jobs: Sender<Job>, events: Receiver<Event>) -> Self {
        let settings = load_settings();
        save_settings(&settings);
        let mut fonts = egui::FontDefinitions::default();
        if let Ok(data) = fs::read("/usr/share/fonts/noto/NotoSans-Regular.ttf").or_else(|_| fs::read("/usr/share/fonts/TTF/DejaVuSans.ttf")) {
            fonts.font_data.insert("nexora_cyrillic".into(), egui::FontData::from_owned(data).into());
            fonts.families.entry(egui::FontFamily::Proportional).or_default().insert(0, "nexora_cyrillic".into());
            fonts.families.entry(egui::FontFamily::Monospace).or_default().push("nexora_cyrillic".into());
        }
        egui_phosphor::add_to_fonts(&mut fonts, egui_phosphor::Variant::Regular);
        cc.egui_ctx.set_fonts(fonts);
        cc.egui_ctx.set_visuals(egui::Visuals::dark());
        let _ = jobs.send(Job::Scan);
        Self { settings, states: HashMap::new(), jobs, events, page: 0, logs: HashMap::new(), show_logs: None, add_repo: String::new(), add_name: String::new(), add_binary: String::new(), notice: String::new(), self_update: false, last_scan: std::time::Instant::now() }
    }
    fn theme(&self, ctx: &egui::Context) {
        let mut v = egui::Visuals::dark();
        v.panel_fill = egui::Color32::from_rgb(13, 16, 23);
        v.window_fill = egui::Color32::from_rgb(19, 23, 32);
        v.extreme_bg_color = egui::Color32::from_rgb(9, 12, 18);
        v.widgets.inactive.bg_fill = egui::Color32::from_rgb(30, 37, 49);
        v.widgets.hovered.bg_fill = egui::Color32::from_rgb(42, 53, 69);
        v.selection.bg_fill = egui::Color32::from_rgb(64, 120, 255);
        ctx.set_visuals(v);
    }
    fn add_app(&mut self) {
        let repo = self.add_repo.trim().trim_end_matches('/').trim_end_matches(".git").to_string();
        let short = repo.rsplit('/').next().unwrap_or("").to_string();
        if short.is_empty() { self.notice = "Введите ссылку на репозиторий GitHub".into(); return; }
        if repo.starts_with("https://") && !repo.starts_with("https://github.com/") {
            self.notice = "Укажите HTTPS-ссылку на GitHub или owner/repo".into(); return;
        }
        if !repo.starts_with("https://") && repo.split('/').count() != 2 {
            self.notice = "Формат репозитория: owner/repo".into(); return;
        }
        let url = if repo.starts_with("https://") { format!("{repo}.git") } else { format!("https://github.com/{repo}.git") };
        let app = AppEntry { name: if self.add_name.trim().is_empty() { short.replace('-', " ") } else { self.add_name.trim().into() }, repo: url, binary: if self.add_binary.trim().is_empty() { short.to_lowercase().replace('-', "-") } else { self.add_binary.trim().into() } };
        if self.settings.apps.iter().any(|a| a.repo == app.repo) { self.notice = "Это приложение уже добавлено".into(); return; }
        self.settings.apps.push(app.clone()); save_settings(&self.settings); let _ = self.jobs.send(Job::Install(app)); self.notice = "Загрузка и установка запущены в фоне".into(); self.page = 0;
    }
}
impl eframe::App for Nexora {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.theme(ctx);
        while let Ok(event) = self.events.try_recv() {
            match event {
                Event::Scanned(states) => self.states = states,
                Event::Log(app, line) => { let rows = self.logs.entry(app).or_default(); rows.push(line); if rows.len() > 800 { rows.remove(0); } }
                Event::Progress(app, progress, status) => { let state = self.states.entry(app).or_default(); state.busy = true; state.progress = progress; state.status = status; }
                Event::Finished(app, ok, status) => { let state = self.states.entry(app.clone()).or_default(); state.busy = false; state.progress = if ok { 1.0 } else { 0.0 }; state.status = status.clone(); self.notice = status; let _ = self.jobs.send(Job::Scan); }
                Event::SelfUpdate(update) => self.self_update = update,
            }
        }
        if self.last_scan.elapsed() > Duration::from_secs(self.settings.auto_check_seconds.max(5)) { let _ = self.jobs.send(Job::Scan); self.last_scan = std::time::Instant::now(); }
        ctx.request_repaint_after(Duration::from_millis(300));
        egui::SidePanel::left("sidebar").exact_width(235.0).resizable(false).show(ctx, |ui| {
            ui.add_space(20.0);
            ui.horizontal(|ui| { ui.label(egui::RichText::new(egui_phosphor::regular::CUBE).size(27.0).color(egui::Color32::from_rgb(88, 160, 255))); ui.heading(egui::RichText::new("NEXORA").size(23.0).strong()); });
            ui.label(egui::RichText::new("Центр приложений для Linux").small().color(egui::Color32::GRAY));
            ui.add_space(28.0);
            let nav = [("Все приложения", egui_phosphor::regular::SQUARES_FOUR), ("Установленные", egui_phosphor::regular::STACK), ("Обновления", egui_phosphor::regular::ARROW_CLOCKWISE), ("Добавить из GitHub", egui_phosphor::regular::PLUS_CIRCLE), ("Настройки", egui_phosphor::regular::GEAR)];
            for (idx, (title, icon)) in nav.iter().enumerate() {
                let selected = idx == self.page;
                let response = ui.add_sized([ui.available_width(), 42.0], egui::Button::new(egui::RichText::new(format!("{icon}   {title}")).size(14.0).color(if selected { egui::Color32::WHITE } else { egui::Color32::from_rgb(165, 174, 190) })).fill(if selected { egui::Color32::from_rgb(35, 53, 79) } else { egui::Color32::TRANSPARENT }).corner_radius(8.0));
                if response.clicked() { self.page = idx; }
                ui.add_space(5.0);
            }
            ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| { ui.label(egui::RichText::new("Версия 0.1.0 · Arch / CachyOS").small().color(egui::Color32::GRAY)); });
        });
        egui::TopBottomPanel::top("topbar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                ui.heading(match self.page { 0 => "Каталог приложений", 1 => "Установленные приложения", 2 => "Центр обновлений", 3 => "Добавить приложение", _ => "Настройки" });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if self.self_update { if ui.button(egui::RichText::new("Обновить Nexora").color(egui::Color32::from_rgb(255, 172, 65))).clicked() { let _ = self.jobs.send(Job::SelfUpdate); } }
                    else if ui.button(egui::RichText::new("Проверить Nexora").color(egui::Color32::from_rgb(150, 170, 200))).clicked() { let _ = self.jobs.send(Job::SelfUpdate); }
                    ui.label(egui::RichText::new(format!("● Проверка каждые {} сек", self.settings.auto_check_seconds)).small().color(egui::Color32::from_rgb(110, 205, 150)));
                });
            });
        });
        egui::CentralPanel::default().show(ctx, |ui| {
            egui::ScrollArea::vertical().show(ui, |ui| {
                ui.add_space(12.0);
                if !self.notice.is_empty() { ui.label(egui::RichText::new(&self.notice).color(egui::Color32::from_rgb(125, 195, 255))); ui.add_space(8.0); }
                match self.page {
                    0 | 1 | 2 => {
                        ui.label(egui::RichText::new(match self.page { 0 => "Ваши приложения в одном месте", 1 => "Быстрый запуск установленных приложений", _ => "Изменения в удалённых репозиториях GitHub" }).color(egui::Color32::from_rgb(159, 170, 190)));
                        ui.add_space(18.0);
                        let apps: Vec<AppEntry> = self.settings.apps.iter().filter(|a| {
                            let state = self.states.get(&a.name);
                            match self.page { 1 => state.is_some_and(|s| s.installed), 2 => state.is_some_and(|s| s.update), _ => true }
                        }).cloned().collect();
                        if apps.is_empty() { ui.label(if self.page == 2 { "Обновлений пока нет. Репозитории проверяются автоматически." } else { "Здесь пока нет приложений." }); }
                        for app in apps { self.app_card(ui, app); }
                    }
                    3 => self.add_page(ui),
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
impl Nexora {
    fn app_card(&mut self, ui: &mut egui::Ui, app: AppEntry) {
        let state = self.states.get(&app.name).cloned().unwrap_or_default();
        egui::Frame::group(ui.style()).fill(egui::Color32::from_rgb(20, 25, 34)).corner_radius(12.0).inner_margin(18.0).show(ui, |ui| {
            ui.horizontal(|ui| {
                ui.label(egui::RichText::new(egui_phosphor::regular::ROCKET_LAUNCH).size(29.0).color(egui::Color32::from_rgb(89, 156, 255)));
                ui.vertical(|ui| { ui.heading(&app.name); ui.label(egui::RichText::new(&app.repo).small().color(egui::Color32::GRAY)); });
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if state.update {
                        let pulse = ui.ctx().input(|input| input.time) as f32;
                        let color = if pulse.sin() > 0.0 { egui::Color32::from_rgb(255, 170, 67) } else { egui::Color32::from_rgb(112, 220, 153) };
                        ui.label(egui::RichText::new("ДОСТУПНО ОБНОВЛЕНИЕ").strong().color(color));
                    }
                    else if state.installed { ui.label(egui::RichText::new("УСТАНОВЛЕНО").color(egui::Color32::from_rgb(108, 216, 155))); }
                    else { ui.label(egui::RichText::new("НЕ УСТАНОВЛЕНО").color(egui::Color32::from_rgb(130, 160, 200))); }
                });
            });
            if state.busy { ui.add_space(12.0); ui.add(egui::ProgressBar::new(state.progress).animate(true).text(&state.status)); }
            ui.add_space(12.0);
            ui.horizontal_wrapped(|ui| {
                if state.busy { if ui.button("Открыть журнал сборки").clicked() { self.show_logs = Some(app.name.clone()); } }
                else if !state.installed {
                    if ui.add(egui::Button::new("Скачать и установить").fill(egui::Color32::from_rgb(35, 105, 205))).clicked() { self.states.entry(app.name.clone()).or_default().busy = true; let _ = self.jobs.send(Job::Install(app.clone())); }
                } else if state.update {
                    if ui.add(egui::Button::new("Вышло обновление! Обновить в один клик").fill(egui::Color32::from_rgb(190, 111, 36))).clicked() { self.states.entry(app.name.clone()).or_default().busy = true; let _ = self.jobs.send(Job::Update(app.clone())); }
                } else if ui.add(egui::Button::new("Запустить").fill(egui::Color32::from_rgb(39, 128, 82))).clicked() { let _ = self.jobs.send(Job::Launch(app.clone())); }
                if state.installed {
                    if ui.button("Открыть папку").clicked() { let _ = self.jobs.send(Job::Open(app.clone())); }
                    if ui.button("Пересобрать").clicked() { self.states.entry(app.name.clone()).or_default().busy = true; let _ = self.jobs.send(Job::Build(app.clone())); }
                    if ui.button("Удалить").clicked() { let _ = self.jobs.send(Job::Remove(app.clone())); }
                    if ui.button("Журнал").clicked() { self.show_logs = Some(app.name.clone()); }
                }
            });
            if let Some(path) = state.path { ui.add_space(7.0); ui.label(egui::RichText::new(path.display().to_string()).small().color(egui::Color32::GRAY)); }
        });
        ui.add_space(12.0);
    }
    fn add_page(&mut self, ui: &mut egui::Ui) {
        ui.label("Подключите публичный репозиторий GitHub, чтобы добавить приложение в каталог."); ui.add_space(16.0);
        egui::Frame::group(ui.style()).inner_margin(20.0).show(ui, |ui| {
            ui.set_max_width(650.0);
            ui.label("Репозиторий (owner/repo или HTTPS-ссылка)"); ui.text_edit_singleline(&mut self.add_repo);
            ui.add_space(9.0); ui.label("Название приложения"); ui.text_edit_singleline(&mut self.add_name);
            ui.add_space(9.0); ui.label("Имя исполняемого файла"); ui.text_edit_singleline(&mut self.add_binary);
            ui.add_space(15.0);
            if ui.add(egui::Button::new("Добавить и установить").fill(egui::Color32::from_rgb(35, 105, 205))).clicked() { self.add_app(); }
            ui.add_space(8.0); ui.label(egui::RichText::new("Список приложений сохраняется в ~/.config/nexora/apps.json").small().color(egui::Color32::GRAY));
        });
    }
    fn settings_page(&mut self, ui: &mut egui::Ui) {
        ui.label("Настройте каталоги и поведение Nexora."); ui.add_space(16.0);
        egui::Frame::group(ui.style()).inner_margin(20.0).show(ui, |ui| {
            ui.set_max_width(700.0);
            ui.label("Каталог установки приложений");
            ui.horizontal(|ui| { ui.text_edit_singleline(&mut self.settings.install_dir); if ui.button("Выбрать папку").clicked() { let _ = Command::new("xdg-open").arg(&self.settings.install_dir).spawn(); } });
            ui.add_space(15.0); ui.label("Интервал проверки репозиториев (секунды)");
            ui.add(egui::Slider::new(&mut self.settings.auto_check_seconds, 5..=300).suffix(" сек"));
            ui.add_space(10.0); ui.checkbox(&mut self.settings.native_cpu, "Оптимизировать сборки для процессора (target-cpu=native)");
            ui.add_space(18.0);
            if ui.add(egui::Button::new("Сохранить настройки").fill(egui::Color32::from_rgb(35, 105, 205))).clicked() { save_settings(&self.settings); let _ = self.jobs.send(Job::UpdateSettings(self.settings.clone())); self.notice = "Настройки сохранены".into(); }
        });
        ui.add_space(18.0);
        egui::Frame::group(ui.style()).inner_margin(20.0).show(ui, |ui| {
            ui.heading("Интеграция с рабочим столом"); ui.label("Создайте ярлык Nexora для меню приложений Linux.");
            if ui.button("Создать ярлык Nexora").clicked() { install_launcher(); self.notice = "Ярлык создан в ~/.local/share/applications".into(); }
        });
    }
}
fn install_launcher() {
    let Some(home) = dirs::home_dir() else { return; };
    let dir = home.join(".local/share/applications"); let _ = fs::create_dir_all(&dir);
    let exe = std::env::current_exe().unwrap_or_else(|_| PathBuf::from("nexora"));
    let icon = std::env::current_dir().unwrap_or_default().join("assets/icon.png");
    let content = format!("[Desktop Entry]\nType=Application\nName=Nexora\nComment=Центр приложений\nExec={}\nIcon={}\nTerminal=false\nCategories=Development;Utility;\n", exe.display(), icon.display());
    let _ = fs::write(dir.join("nexora.desktop"), content);
}
fn main() -> eframe::Result<()> {
    let (jobs_tx, jobs_rx) = unbounded(); let (events_tx, events_rx) = unbounded();
    thread::Builder::new().name("nexora-worker".into()).spawn(move || worker(jobs_rx, events_tx)).expect("Не удалось запустить фоновый обработчик");
    let options = eframe::NativeOptions { viewport: egui::ViewportBuilder::default().with_inner_size([1180.0, 780.0]).with_min_inner_size([900.0, 620.0]).with_title("Nexora"), ..Default::default() };
    eframe::run_native("Nexora", options, Box::new(move |cc| Ok(Box::new(Nexora::new(cc, jobs_tx, events_rx)))))
}
