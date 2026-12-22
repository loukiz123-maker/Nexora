//! Craft Projects: отдельная третья зона пользовательских документов и презентаций.
//!
//! Не смешивается ни с Nexora `Projects/` (`~/.local/share/nexora/Projects`), ни с медиа-папками
//! `Media/` (`~/.local/share/nexora/Media`), ни с папками профилей/настроек самих приложений,
//! ни с данными оригинального OBS Studio.
//!
//! Форматы и расширения взяты только из проверенных исходников точных релизов:
//! - WordCraft `v0.21.0` (`crates/ui-egui/src/file_dialogs.rs`, фильтр `Documents` в `open_filters`):
//!   19 расширений DOCUMENTS. Расширения импорта списков рассылки (`RECIPIENT_EXTENSIONS` с `csv`/`xlsx`)
//!   к документам не относятся и сюда НЕ включены. Собственного `.wordcraft` в Open/MimeType нет.
//! - PdfCraft `v0.23.2` (`Info.plist` CFBundleTypeRole=Editor, `.desktop` MimeType, диалог Open):
//!   только `pdf` (`application/pdf`). Расширения `.pdfcraft` не существует.
//! - GridCraft `v0.20.0` (`.mime.xml`, `Info.plist` CFBundleTypeRole=Editor, диалог Open):
//!   `xlsx`, `xlsm`, `xlsb`, `ods`, `csv`, `tsv` (6 расширений).
//! - DeckCraft `v0.20.0` (`.mime.xml`, массив `mime_exts` и диалог Open):
//!   `deckcraft` (`application/x-deckcraft`, нативный файл презентации) и форматы PowerPoint
//!   `pptx`, `potx`, `ppsx`, `ppt`, `pot`, `pps`.

use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, HashSet},
    fs,
    path::{Component, Path, PathBuf},
};

pub(crate) const CRAFT_APP_NAMES: [&str; 4] = ["WordCraft", "PdfCraft", "GridCraft", "DeckCraft"];

/// Подпапка каждого из четырёх приложений внутри `<Documents>/Nexora/Craft Projects` (точные имена).
pub(crate) const CRAFT_SUBFOLDERS: [(&str, &str); 4] = [
    ("WordCraft", "WordCraft"),
    ("PdfCraft", "PdfCraft"),
    ("GridCraft", "GridCraft"),
    ("DeckCraft", "DeckCraft"),
];

/// Справочные расширения форматов диалога Open каждой программы Craft (lowercase, без точки).
/// Списки попарно не пересекаются. Используются ТОЛЬКО для справки в UI о форматах Open программы;
/// для автоматической привязки файла к приложению НЕ используются — только папка файла!
const WORDCRAFT_EXTS: &[&str] = &[
    "docx", "docm", "dotx", "dotm", "doc", "dot", "odt", "ott", "fodt", "rtf", "txt", "md", "html",
    "htm", "mht", "mhtml", "tex", "json", "xml",
];
const PDFCRAFT_EXTS: &[&str] = &["pdf"];
const GRIDCRAFT_EXTS: &[&str] = &["xlsx", "xlsm", "xlsb", "ods", "csv", "tsv"];
const DECKCRAFT_EXTS: &[&str] = &["deckcraft", "pptx", "potx", "ppsx", "ppt", "pot", "pps"];

pub(crate) fn is_craft_app_name(name: &str) -> bool {
    CRAFT_APP_NAMES.contains(&name)
}

pub(crate) fn craft_extensions(app_name: &str) -> &'static [&'static str] {
    match app_name {
        "WordCraft" => WORDCRAFT_EXTS,
        "PdfCraft" => PDFCRAFT_EXTS,
        "GridCraft" => GRIDCRAFT_EXTS,
        "DeckCraft" => DECKCRAFT_EXTS,
        _ => &[],
    }
}

pub(crate) fn craft_format_summary(app_name: &str) -> &'static str {
    match app_name {
        "WordCraft" => "Текстовые документы: DOCX/DOCM/DOTX/DOTM, DOC/DOT, ODT/OTT/FODT, RTF, TXT, Markdown (md), HTML/HTM/MHT/MHTML, TeX, JSON, XML (фильтр Open «Documents» WordCraft). Формата `.wordcraft` нет.",
        "PdfCraft" => "PDF-документы (.pdf, application/pdf). Это формат PDF, а не специальный «проект PdfCraft» — расширения `.pdfcraft` не существует.",
        "GridCraft" => "Электронные таблицы: XLSX, XLSM, XLSB, ODS, CSV, TSV (типы редактора из .mime.xml и Info.plist). CSV относится к таблицам GridCraft, а не к WordCraft.",
        "DeckCraft" => "Презентации: нативный формат презентации DeckCraft `.deckcraft` (application/x-deckcraft) и форматы PowerPoint PPTX, POTX, PPSX, PPT, POT, PPS.",
        _ => "",
    }
}

/// Основной корень: `<XDG Documents>/Nexora/Craft Projects`.
/// Запасной (когда системная папка «Документы» не определена, например нет `user-dirs.dirs`):
/// `<XDG_DATA_HOME или ~/.local/share>/nexora/Craft Projects`.
/// Папки на диске эта функция НЕ создаёт.
pub(crate) fn craft_projects_root(documents: Option<&Path>, data_local: &Path) -> PathBuf {
    match documents {
        Some(docs) if !docs.as_os_str().is_empty() => docs.join("Nexora").join("Craft Projects"),
        _ => data_local.join("nexora").join("Craft Projects"),
    }
}

pub(crate) fn craft_projects_root_runtime() -> PathBuf {
    craft_projects_root(
        dirs::document_dir().as_deref(),
        &dirs::data_local_dir().unwrap_or_else(|| PathBuf::from(".")),
    )
}

/// Четыре подпапки `(имя приложения, путь)` в точном порядке `CRAFT_APP_NAMES`. Ничего не создаёт.
pub(crate) fn craft_subfolders(root: &Path) -> Vec<(String, PathBuf)> {
    CRAFT_SUBFOLDERS
        .iter()
        .map(|(app, folder)| ((*app).to_string(), root.join(folder)))
        .collect()
}

pub(crate) fn craft_folder_for(app_name: &str, root: &Path) -> Option<PathBuf> {
    CRAFT_SUBFOLDERS
        .iter()
        .find(|(name, _)| *name == app_name)
        .map(|(_, folder)| root.join(folder))
}

/// Зарегистрированные пользователем папки для каждой из 4 программ Craft.
/// Хранится в отдельном файле `craft-folders.json` в каталоге настроек Hub (`Config/`),
/// поэтому не смешивается с файлом карточек каталога и не перезаписывает его.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq, Eq)]
pub(crate) struct CraftFolderRegistry {
    #[serde(default)]
    pub folders: BTreeMap<String, Vec<PathBuf>>,
}

/// Лексическая очистка абсолютного пути без обращения к диску (`..` разрешаются внутри корня, симлинки не трогаются).
fn lexical_normalize(path: &Path) -> PathBuf {
    let mut result = PathBuf::new();
    for component in path.components() {
        match component {
            Component::Prefix(prefix) => result.push(prefix.as_os_str()),
            Component::RootDir => result.push(component.as_os_str()),
            Component::CurDir => {}
            Component::ParentDir => {
                if !result.pop() {
                    result.push(component.as_os_str());
                }
            }
            Component::Normal(part) => result.push(part),
        }
    }
    result
}

fn is_inside(path: &Path, folder: &Path) -> bool {
    if folder.as_os_str().is_empty() {
        return false;
    }
    let path_norm = lexical_normalize(path);
    let folder_norm = lexical_normalize(folder);
    path_norm != folder_norm && path_norm.starts_with(&folder_norm)
}

impl CraftFolderRegistry {
    pub(crate) fn list_for(&self, app_name: &str) -> &[PathBuf] {
        self.folders.get(app_name).map(Vec::as_slice).unwrap_or(&[])
    }

    /// Проверяет допустимость записи и сохраняет её в списке в памяти (с дедупликацией).
    /// Папки пользователя и корни Craft НЕ создаёт, существующие файлы не перемещает и не копирует.
    pub(crate) fn register(&mut self, app_name: &str, raw_path: &Path) -> Result<PathBuf, String> {
        if !is_craft_app_name(app_name) {
            return Err(format!("«{app_name}» не входит в четыре приложения Craft Projects (WordCraft, PdfCraft, GridCraft, DeckCraft)."));
        }
        if raw_path.as_os_str().is_empty() {
            return Err("Путь папки не указан.".into());
        }
        if !raw_path.is_absolute() {
            return Err(format!(
                "Укажите полный (абсолютный) путь к папке, а не относительный: {}",
                raw_path.display()
            ));
        }
        if raw_path
            .to_string_lossy()
            .split(std::path::MAIN_SEPARATOR)
            .any(|seg| seg == ".." || seg == ".")
        {
            return Err("Путь не должен содержать сегменты «.» или «..»: укажите точный путь к папке (Hub не подменяет путь на соседнюю папку через «..»)".into());
        }
        let clean = lexical_normalize(raw_path);
        let entry = self.folders.entry(app_name.to_string()).or_default();
        if !entry.contains(&clean) {
            entry.push(clean.clone());
        }
        Ok(clean)
    }

    /// Убирает запись из списка настроек (сама папка и файлы в ней на диске не удаляются).
    pub(crate) fn unregister(&mut self, app_name: &str, path: &Path) -> bool {
        let mut removed = false;
        let mut should_drop_key = false;
        if let Some(list) = self.folders.get_mut(app_name) {
            let before = list.len();
            let target = lexical_normalize(path);
            list.retain(|item| item != &target);
            removed = list.len() != before;
            should_drop_key = list.is_empty();
        }
        if should_drop_key {
            self.folders.remove(app_name);
        }
        removed
    }

    pub(crate) fn load(path: &Path) -> Self {
        fs::read_to_string(path)
            .ok()
            .and_then(|text| serde_json::from_str::<Self>(&text).ok())
            .map(|mut registry| {
                let names: Vec<String> = registry.folders.keys().cloned().collect();
                for name in names {
                    let raw = registry.folders.remove(&name).unwrap_or_default();
                    for folder in raw {
                        let _ = registry.register(&name, &folder);
                    }
                }
                registry
            })
            .unwrap_or_default()
    }

    pub(crate) fn save(&self, path: &Path) -> Result<(), String> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| {
                format!(
                    "Не удалось создать каталог настроек Hub {}: {e}",
                    parent.display()
                )
            })?;
        }
        let text = serde_json::to_string_pretty(self)
            .map_err(|e| format!("Не удалось подготовить список папок Craft: {e}"))?;
        let tmp = path.with_extension("json.tmp");
        fs::write(&tmp, text)
            .map_err(|e| format!("Не удалось записать список папок Craft: {e}"))?;
        fs::rename(&tmp, path).map_err(|e| {
            let _ = fs::remove_file(&tmp);
            format!("Не удалось сохранить список папок Craft: {e}")
        })
    }
}

pub(crate) fn craft_registry_file(config_dir: &Path) -> PathBuf {
    config_dir.join("craft-folders.json")
}

/// Связь файла с одним из 4 приложений Craft — СТРОГО по папке (без fallback по расширению):
/// 1. Файл лежит СТРОГО ВНУТРИ подпапки конкретного приложения `<craft_root>/<Приложение>/...`
///    (сама папка подпапки, сам корень `craft_root` и файл прямо в корне `craft_root` НЕ привязываются).
/// 2. Иначе — файл СТРОГО ВНУТРИ зарегистрированной пользователем папки этого приложения из
///    `CraftFolderRegistry`. При вложенности побеждает самая вложенная (самый глубокий путь папки);
///    при равной глубине — порядок `CRAFT_APP_NAMES`.
///
/// Расширение файла (`.csv`, `.odt`, `.pdf`, `.PPTX`, `.docx`, `.deckcraft` и т.п.) НИКОГДА не привязывает
/// файл к программе вне этих папок. Функция чистая: не читает и не создаёт папки на диске.
pub(crate) fn craft_app_for_file(
    path: &Path,
    craft_root: &Path,
    registered: &CraftFolderRegistry,
) -> Option<&'static str> {
    for (app, folder_name) in CRAFT_SUBFOLDERS {
        let folder = craft_root.join(folder_name);
        if is_inside(path, &folder) {
            return Some(app);
        }
    }
    let mut best_registered: Option<(usize, &'static str)> = None;
    for name in CRAFT_APP_NAMES {
        for folder in registered.list_for(name) {
            if is_inside(path, folder) {
                let depth = lexical_normalize(folder).components().count();
                let better = match best_registered {
                    None => true,
                    Some((best_depth, _)) => depth > best_depth,
                };
                if better {
                    best_registered = Some((depth, name));
                }
            }
        }
    }
    best_registered.map(|(_, name)| name)
}

/// Реальный найденный файл Craft Projects (только с диска, без демо-данных).
#[derive(Clone, Debug)]
pub(crate) struct CraftFileItem {
    pub path: PathBuf,
    pub app_name: &'static str,
    pub size: u64,
    pub modified: Option<std::time::SystemTime>,
    pub origin_note: String,
}

const MAX_CRAFT_ITEMS: usize = 600;
const MAX_CRAFT_VISITS: usize = 6000;

fn should_skip_folder_name(name: &str) -> bool {
    name.starts_with('.') || matches!(name, "target" | "build" | "node_modules")
}

/// Сканирует ТОЛЬКО существующие папки: 4 подпапки `craft_root` и явно зарегистрированные пользователем пути.
/// Никогда не обходит весь домашний каталог, `projects` Hub, `media` Hub или данные OBS.
/// Несуществующие папки просто пропускаются (не создаются).
pub(crate) fn scan_craft_files(
    craft_root: &Path,
    registered: &CraftFolderRegistry,
) -> Vec<CraftFileItem> {
    let mut items = Vec::new();
    let mut seen_paths = HashSet::new();
    let mut visits = 0usize;
    for (_, folder) in craft_subfolders(craft_root) {
        if !folder.is_dir() {
            continue;
        }
        // Корень подпапки используется как путь для правила 1.
        collect_craft_files_in_root(
            &folder,
            craft_root,
            registered,
            0,
            &mut visits,
            &mut items,
            &mut seen_paths,
        );
    }
    for app in CRAFT_APP_NAMES {
        for reg_dir in registered.list_for(app) {
            if !reg_dir.is_dir() {
                continue;
            }
            collect_craft_files_in_root(
                reg_dir,
                craft_root,
                registered,
                0,
                &mut visits,
                &mut items,
                &mut seen_paths,
            );
        }
    }
    items.sort_by(|a, b| {
        b.modified
            .cmp(&a.modified)
            .then_with(|| a.path.cmp(&b.path))
    });
    items.truncate(MAX_CRAFT_ITEMS);
    items
}

fn collect_craft_files_in_root(
    scan_root: &Path,
    craft_root: &Path,
    registered: &CraftFolderRegistry,
    depth: usize,
    visited: &mut usize,
    out: &mut Vec<CraftFileItem>,
    seen_paths: &mut HashSet<PathBuf>,
) {
    if depth > 3
        || *visited > MAX_CRAFT_VISITS
        || out.len() >= MAX_CRAFT_ITEMS
        || !scan_root.is_dir()
    {
        return;
    }
    let Ok(entries) = fs::read_dir(scan_root) else {
        return;
    };
    let mut entries: Vec<PathBuf> = entries.flatten().map(|entry| entry.path()).collect();
    entries.sort();
    for path in entries {
        if *visited > MAX_CRAFT_VISITS || out.len() >= MAX_CRAFT_ITEMS {
            break;
        }
        *visited += 1;
        let name = path
            .file_name()
            .and_then(|value| value.to_str())
            .unwrap_or("");
        if should_skip_folder_name(name) {
            continue;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            collect_craft_files_in_root(
                &path,
                craft_root,
                registered,
                depth + 1,
                visited,
                out,
                seen_paths,
            );
        } else if meta.is_file() {
            if let Some(app_name) = craft_app_for_file(&path, craft_root, registered) {
                if seen_paths.insert(path.clone()) {
                    out.push(CraftFileItem {
                        path: path.clone(),
                        app_name,
                        size: meta.len(),
                        modified: meta.modified().ok(),
                        origin_note: scan_root.display().to_string(),
                    });
                }
            }
        }
    }
}

/// Явное действие пользователя по кнопке: создаёт корень `craft_root` и 4 подпапки с точными именами
/// (и ничего кроме них). Идемпотентно: уже существующие папки не удаляет и не перезаписывает.
pub(crate) fn create_craft_folders(craft_root: &Path) -> Result<Vec<PathBuf>, String> {
    fs::create_dir_all(craft_root)
        .map_err(|e| format!("Не удалось создать папку {}: {e}", craft_root.display()))?;
    let mut created = Vec::new();
    for (_, folder) in craft_subfolders(craft_root) {
        fs::create_dir_all(&folder)
            .map_err(|e| format!("Не удалось создать папку {}: {e}", folder.display()))?;
        created.push(folder);
    }
    Ok(created)
}

/// Кандидаты путей данных оригинального OBS Studio для проверки `is_dir()` в UI.
/// Пути проверяются только на существование: никакого чтения конфигов, перемещения, копирования или импорта.
pub(crate) fn obs_data_candidates(home: &Path) -> Vec<PathBuf> {
    vec![
        home.join(".config/obs-studio"),
        home.join(".config/obs-studio/basic/profiles"),
        home.join(".config/obs-studio/basic/scenes"),
        home.join(".var/app/com.obsproject.Studio/config/obs-studio"),
        home.join(".var/app/com.obsproject.Studio/config/obs-studio/basic/profiles"),
        home.join(".var/app/com.obsproject.Studio/config/obs-studio/basic/scenes"),
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicUsize, Ordering};

    static COUNTER: AtomicUsize = AtomicUsize::new(0);
    fn temp_root(tag: &str) -> PathBuf {
        let n = COUNTER.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!("craft-proj-{tag}-{}-{n}", std::process::id()));
        fs::create_dir_all(&dir).unwrap();
        dir
    }

    #[test]
    fn craft_root_is_documents_or_explicit_fallback_never_projects_or_media() {
        let base = temp_root("root");
        let docs = base.join("UserDocs");
        let data_local = base.join("local-share");
        let main_root = craft_projects_root(Some(&docs), &data_local);
        assert_eq!(main_root, docs.join("Nexora").join("Craft Projects"));
        let fallback = craft_projects_root(None, &data_local);
        assert_eq!(fallback, data_local.join("nexora").join("Craft Projects"));
        assert_ne!(main_root, data_local.join("nexora").join("Projects"));
        assert!(!main_root.starts_with(data_local.join("nexora").join("Media")));
        assert!(!fallback.to_string_lossy().contains("obs-studio"));
        assert!(!docs.exists(), "вычисление путей не создаёт папки на диске");

        let sub = craft_subfolders(&main_root);
        assert_eq!(sub.len(), 4);
        assert_eq!(
            sub[0],
            ("WordCraft".to_string(), main_root.join("WordCraft"))
        );
        assert_eq!(sub[1], ("PdfCraft".to_string(), main_root.join("PdfCraft")));
        assert_eq!(
            sub[2],
            ("GridCraft".to_string(), main_root.join("GridCraft"))
        );
        assert_eq!(
            sub[3],
            ("DeckCraft".to_string(), main_root.join("DeckCraft"))
        );
        assert!(!main_root.exists(), "вычисление подпапок не создаёт их");
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn extensions_match_verified_upstream_lists_and_never_invent_formats() {
        assert_eq!(craft_extensions("WordCraft"), WORDCRAFT_EXTS);
        assert_eq!(WORDCRAFT_EXTS.len(), 19);
        assert!(
            !WORDCRAFT_EXTS.contains(&"csv"),
            "csv — таблица GridCraft, не документ WordCraft из Open"
        );
        assert!(
            !WORDCRAFT_EXTS.contains(&"pdf"),
            "pdf принадлежит PdfCraft по типу файла"
        );
        assert!(!WORDCRAFT_EXTS.contains(&"wordcraft"));
        assert_eq!(craft_extensions("PdfCraft"), &["pdf"]);
        assert_eq!(
            craft_extensions("GridCraft"),
            &["xlsx", "xlsm", "xlsb", "ods", "csv", "tsv"]
        );
        assert_eq!(
            craft_extensions("DeckCraft"),
            &["deckcraft", "pptx", "potx", "ppsx", "ppt", "pot", "pps"]
        );
        assert!(!craft_format_summary("PdfCraft").is_empty());
        assert!(craft_format_summary("PdfCraft").contains("PDF-документы"));
        assert!(!craft_format_summary("PdfCraft").contains("проектный формат"));
        for a in CRAFT_APP_NAMES {
            for b in CRAFT_APP_NAMES {
                if a != b {
                    for ext in craft_extensions(a) {
                        assert!(
                            !craft_extensions(b).contains(ext),
                            "расширение {ext} общее для {a} и {b}"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn file_linking_priority_subfolder_then_registered_then_extension_only() {
        let base = temp_root("link");
        let craft_root = base.join("Documents/Nexora/Craft Projects");
        let mut reg = CraftFolderRegistry::default();
        let custom_word = base.join("my-work/letters");
        let nested_grid = custom_word.join("tables");
        reg.register("WordCraft", &custom_word).unwrap();
        reg.register("GridCraft", &nested_grid).unwrap();

        // 1. Своя подпапка — важнее расширения и не зависит от имени.
        let own = craft_root.join("WordCraft/таблица.csv");
        assert_eq!(
            craft_app_for_file(&own, &craft_root, &reg),
            Some("WordCraft")
        );
        let own_ext = craft_root.join("GridCraft/без_расширения_файл");
        assert_eq!(
            craft_app_for_file(&own_ext, &craft_root, &reg),
            Some("GridCraft")
        );

        // Сам корень и сама папка подпапки — это папки, а не файлы документов.
        assert_eq!(
            craft_app_for_file(&craft_root.join("WordCraft"), &craft_root, &reg),
            None
        );

        // 2. Зарегистрированная папка работает, при вложенности побеждает самая вложенная папка.
        assert_eq!(
            craft_app_for_file(&custom_word.join("письмо.docx"), &craft_root, &reg),
            Some("WordCraft")
        );
        assert_eq!(
            craft_app_for_file(&custom_word.join("без_типа"), &craft_root, &reg),
            Some("WordCraft")
        );
        assert_eq!(
            craft_app_for_file(&nested_grid.join("данные.csv"), &craft_root, &reg),
            Some("GridCraft")
        );
        assert_eq!(
            craft_app_for_file(&nested_grid.join("данные.docx"), &craft_root, &reg),
            Some("GridCraft"),
            "вложенная папка GridCraft важнее внешней папки WordCraft"
        );

        // 3. Отмена fallback по расширению: вне подпапок Craft и зарегистрированных папок расширение НИКОГДА не привязывает!
        for rel in [
            "elsewhere/word-черновик.csv",
            "elsewhere/grid-статья.odt",
            "elsewhere/pdf-презентация.pdf",
            "elsewhere/deck-таблица.PPTX",
            "elsewhere/слайды.deckcraft",
            "Downloads/обычный-договор.docx",
            "Downloads/прайс.csv",
        ] {
            assert_eq!(
                craft_app_for_file(&base.join(rel), &craft_root, &reg),
                None,
                "вне подпапок Craft и зарегистрированных папок расширение не привязывает: {rel}"
            );
        }
        assert_eq!(
            craft_app_for_file(&craft_root.join("Отчёт.DOCX"), &craft_root, &reg),
            None,
            "файл прямо в корне craft_root не привязывается ни по расширению .DOCX, ни по имени"
        );
        assert_eq!(
            craft_app_for_file(&craft_root.join("таблица.csv"), &craft_root, &reg),
            None,
            "csv прямо в корне craft_root не привязывается к GridCraft"
        );
        assert_eq!(
            craft_app_for_file(
                &base.join("elsewhere/wordcraft-без-расширения"),
                &craft_root,
                &reg
            ),
            None,
            "слово wordcraft в имени не является доказательством принадлежности"
        );
        assert_eq!(
            craft_app_for_file(
                &craft_root.join("WordCraft/../Отчёт.docx"),
                &craft_root,
                &reg
            ),
            None,
            "путь с .. нормализуется лексически и выходит из подпапки WordCraft"
        );
        assert_eq!(
            craft_app_for_file(
                &craft_root.join("WordCraft-sibling/x.docx"),
                &craft_root,
                &reg
            ),
            None,
            "соседняя папка с похожим префиксом не считается внутри WordCraft"
        );
        assert_eq!(
            craft_app_for_file(&base.join("elsewhere/video.mp4"), &craft_root, &reg),
            None
        );
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn registration_validates_paths_and_never_creates_user_folders_or_files() {
        let base = temp_root("reg");
        let registry_file = craft_registry_file(&base.join("Config"));
        let user_dir = base.join("real-user-folder");
        let craft_root = base.join("Craft Projects");

        let mut reg = CraftFolderRegistry::default();
        assert!(
            reg.register("WordCraft", Path::new("relative/path"))
                .is_err(),
            "относительный путь отклоняется"
        );
        assert!(
            reg.register("WordCraft", Path::new("")).is_err(),
            "пустой путь отклоняется"
        );
        assert!(
            reg.register("VLC", &user_dir).is_err(),
            "не-Craft программа отклоняется"
        );
        assert!(reg.register("OBS Studio", &user_dir).is_err());
        let dotdot = base.join("unused-segment/../escaped-folder");
        assert!(
            reg.register("WordCraft", &dotdot).is_err(),
            "сегмент .. отклоняется до нормализации и не подменяется соседней папкой"
        );
        let dot_segment = base.join("unused-segment/./also-skipped");
        assert!(
            reg.register("GridCraft", &dot_segment).is_err(),
            "сегмент . тоже отклоняется — путь регистрируется строго как указан"
        );
        assert!(
            !base.join("escaped-folder").exists(),
            "путь с .. не создаёт ни саму папку, ни соседнюю цель"
        );
        assert!(
            !base.join("unused-segment").exists(),
            "родительский сегмент из отклонённого пути не создаётся"
        );

        // Путь ещё не существует на диске — регистрация пути разрешена, но папка НЕ создаётся!
        let saved_path = reg.register("PdfCraft", &user_dir).unwrap();
        assert_eq!(saved_path, user_dir);
        assert!(
            !user_dir.exists(),
            "регистрация пути НЕ должна создавать папку пользователя"
        );
        assert!(
            !craft_root.exists(),
            "регистрация НЕ должна создавать Craft Projects"
        );

        reg.save(&registry_file).unwrap();
        assert!(
            registry_file.is_file(),
            "создан только JSON-файл в каталоге конфигурации Hub"
        );
        assert!(registry_file.starts_with(base.join("Config")));
        let mut loaded = CraftFolderRegistry::load(&registry_file);
        assert_eq!(loaded.list_for("PdfCraft"), &[user_dir.clone()]);
        assert_eq!(loaded.list_for("WordCraft"), &[] as &[PathBuf]);

        // Сканирование несуществующей папки не создаёт её и не выдумывает файлы.
        assert!(scan_craft_files(&craft_root, &loaded).is_empty());
        assert!(!user_dir.exists());
        assert!(!craft_root.exists());

        // Реальное сканирование видит только реальные файлы и не трогает их.
        fs::create_dir_all(&user_dir).unwrap();
        fs::write(user_dir.join("инструкция.pdf"), b"%PDF-1.4 test").unwrap();
        fs::create_dir_all(user_dir.join(".cache")).unwrap();
        fs::write(user_dir.join(".cache/hidden.pdf"), b"skip").unwrap();
        fs::create_dir_all(user_dir.join("target")).unwrap();
        fs::write(user_dir.join("target/built.pdf"), b"skip target").unwrap();
        let files = scan_craft_files(&craft_root, &loaded);
        assert_eq!(files.len(), 1);
        assert_eq!(files[0].app_name, "PdfCraft");
        assert_eq!(files[0].path, user_dir.join("инструкция.pdf"));
        assert!(
            user_dir.join("инструкция.pdf").is_file(),
            "файл остался на месте"
        );

        assert!(loaded.unregister("PdfCraft", &user_dir));
        assert!(!loaded.unregister("PdfCraft", &user_dir));
        assert!(
            user_dir.exists(),
            "удаление записи регистрации не удаляет папку с диска"
        );
        assert!(
            user_dir.join("инструкция.pdf").is_file(),
            "удаление регистрации не удаляет файлы"
        );

        // Явное создание — только по отдельной функции create_craft_folders.
        let created = create_craft_folders(&craft_root).unwrap();
        assert_eq!(created.len(), 4);
        for folder in &created {
            assert!(folder.is_dir());
        }
        fs::remove_dir_all(&base).unwrap();
    }

    #[test]
    fn obs_candidates_are_isolated_from_craft_and_workspace_roots() {
        let home = Path::new("/tmp/home-example");
        let obs = obs_data_candidates(home);
        let craft_root = craft_projects_root(
            Some(Path::new("/tmp/home-example/Documents")),
            Path::new("/tmp/home-example/.local/share"),
        );
        for path in &obs {
            assert!(path.to_string_lossy().contains("obs-studio"));
            assert!(!path.starts_with(&craft_root));
            assert!(!craft_root.starts_with(path));
        }
    }
}
