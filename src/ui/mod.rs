pub(crate) mod apps;
pub(crate) mod downloads;
pub(crate) mod projects;
pub(crate) mod settings;
pub(crate) mod system;
pub(crate) mod theme;
pub(crate) mod topbar;
pub(crate) mod updates;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Tab {
    Apps,
    Projects,
    Downloads,
    System,
    Settings,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ProjectsTab {
    Files,
    Craft,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppsFilter {
    All,
    Installed,
    Updates,
    InDevelopment,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum AppsSort {
    Name,
    Status,
}

pub(crate) fn show_page(
    nexora: &mut crate::Nexora,
    ui: &mut eframe::egui::Ui,
    palette: theme::Palette,
) {
    theme::top_down_left(ui, |ui| match nexora.page {
        Tab::Apps => apps::show(nexora, ui, palette),
        Tab::Projects => projects::show(nexora, ui),
        Tab::Downloads => downloads::show(nexora, ui, palette),
        Tab::System => nexora.system_page(ui),
        Tab::Settings => nexora.settings_page(ui),
    });
}
