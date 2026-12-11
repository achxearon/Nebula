mod auth;
mod config;
mod instance;
mod launch;
mod loader;
mod modpack;
mod modrinth;
mod mojang;

use anyhow::{Context, Result};
use eframe::egui::{self, Color32, RichText, Rounding, Vec2};
use std::process::Command;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;

use config::Config;

const ACCENT: Color32 = Color32::from_rgb(124, 92, 255);
const BG: Color32 = Color32::from_rgb(13, 11, 19);
const PANEL: Color32 = Color32::from_rgb(17, 14, 25);
const CARD: Color32 = Color32::from_rgb(25, 22, 36);
const MUTED: Color32 = Color32::from_rgb(148, 143, 168);

#[derive(Clone, Copy, PartialEq, Eq)]
enum Page {
    Home,
    Mods,
    Settings,
}

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([900.0, 620.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Nebula",
        options,
        Box::new(|cc| {
            setup_style(&cc.egui_ctx);
            Ok(Box::new(NebulaApp::new()))
        }),
    )
}

fn setup_style(ctx: &egui::Context) {
    let mut style = (*ctx.style()).clone();
    let mut visuals = egui::Visuals::dark();

    visuals.override_text_color = Some(Color32::from_rgb(228, 226, 238));
    visuals.panel_fill = BG;
    visuals.window_fill = CARD;
    visuals.extreme_bg_color = Color32::from_rgb(10, 9, 15);
    visuals.faint_bg_color = Color32::from_rgb(20, 18, 28);
    visuals.selection.bg_fill = ACCENT;
    visuals.selection.stroke.color = Color32::WHITE;
    visuals.hyperlink_color = ACCENT;
    visuals.window_rounding = Rounding::same(10.0);
    visuals.menu_rounding = Rounding::same(8.0);

    visuals.widgets.noninteractive.bg_fill = CARD;
    visuals.widgets.noninteractive.rounding = Rounding::same(6.0);
    visuals.widgets.inactive.bg_fill = Color32::from_rgb(31, 27, 44);
    visuals.widgets.inactive.weak_bg_fill = Color32::from_rgb(31, 27, 44);
    visuals.widgets.inactive.rounding = Rounding::same(6.0);
    visuals.widgets.hovered.bg_fill = Color32::from_rgb(43, 37, 62);
    visuals.widgets.hovered.weak_bg_fill = Color32::from_rgb(43, 37, 62);
    visuals.widgets.hovered.rounding = Rounding::same(6.0);
    visuals.widgets.active.bg_fill = ACCENT;
    visuals.widgets.active.weak_bg_fill = ACCENT;
    visuals.widgets.active.rounding = Rounding::same(6.0);

    style.visuals = visuals;
    style.spacing.item_spacing = Vec2::new(8.0, 8.0);
    style.spacing.button_padding = Vec2::new(10.0, 5.0);
    style.text_styles.insert(
        egui::TextStyle::Heading,
        egui::FontId::proportional(22.0),
    );
    style.text_styles.insert(
        egui::TextStyle::Body,
        egui::FontId::proportional(13.5),
    );
    style.text_styles.insert(
        egui::TextStyle::Button,
        egui::FontId::proportional(13.0),
    );
    style.text_styles.insert(
        egui::TextStyle::Small,
        egui::FontId::proportional(11.0),
    );
    ctx.set_style(style);
}

struct NebulaApp {
    status: String,
    versions: Vec<mojang::VersionEntry>,
    selected_version: Option<usize>,
    loading_versions: bool,
    busy: bool,
    progress: Arc<Mutex<String>>,

    mod_query: String,
    mod_results: Vec<modrinth::ProjectHit>,
    mod_searching: bool,
    installed_mods: Vec<modrinth::ModEntry>,
    updates: Vec<(String, modrinth::UpdateInfo)>,
    checking_updates: bool,

    loaders: Vec<String>,
    selected_loader: usize,

    session: Option<auth::Session>,
    auth_pending: Option<auth::DeviceCodeInfo>,
    auth_rx: Option<Receiver<auth::AuthEvent>>,

    page: Page,
    config: Config,
    instances: Vec<instance::InstanceSummary>,
    mods_instance: Option<String>,
    import_open: bool,
    import_path: String,
    initial_fetch_started: bool,

    ver_rx: Option<Receiver<Result<Vec<mojang::VersionEntry>>>>,
    mod_rx: Option<Receiver<Result<Vec<modrinth::ProjectHit>>>>,
    update_rx: Option<Receiver<Result<Vec<(String, modrinth::UpdateInfo)>>>>,
    task_rx: Option<Receiver<Result<String>>>,
}

fn scan_instances() -> Vec<instance::InstanceSummary> {
    instance::list()
}

/// Picks the instance the Mods page works on: an explicitly chosen instance,
/// then the instance matching the Home selection, then the first instance.
fn resolve_mods_target(
    mods_instance: Option<&str>,
    instances: &[instance::InstanceSummary],
    selected_version: Option<&str>,
    selected_loader: &str,
) -> Option<(String, String, String)> {
    if let Some(dir) = mods_instance {
        if let Some(inst) = instances.iter().find(|inst| inst.dir == dir) {
            return Some((inst.dir.clone(), inst.mc_version.clone(), inst.loader.clone()));
        }
    }
    if let Some(version) = selected_version {
        if let Some(inst) = instances.iter().find(|inst| inst.dir == version) {
            return Some((inst.dir.clone(), inst.mc_version.clone(), inst.loader.clone()));
        }
        return Some((
            version.to_string(),
            version.to_string(),
            selected_loader.to_string(),
        ));
    }
    instances
        .first()
        .map(|inst| (inst.dir.clone(), inst.mc_version.clone(), inst.loader.clone()))
}

fn open_path(path: &std::path::Path) {
    let _ = std::process::Command::new("xdg-open").arg(path).spawn();
}

fn is_modpack_file(path: &std::path::Path) -> bool {
    path.extension()
        .and_then(|ext| ext.to_str())
        .map(|ext| ext.eq_ignore_ascii_case("mrpack") || ext.eq_ignore_ascii_case("zip"))
        .unwrap_or(false)
}

fn pick_modpack_file() -> Option<String> {
    if let Ok(output) = Command::new("zenity")
        .args([
            "--file-selection",
            "--title=Import modpack",
            "--file-filter=Modrinth modpacks (*.mrpack) | *.mrpack",
        ])
        .output()
    {
        if output.status.success() {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !path.is_empty() {
                return Some(path);
            }
        }
    }
    let home = std::env::var("HOME").unwrap_or_else(|_| ".".to_string());
    if let Ok(output) = Command::new("kdialog")
        .args([
            "--getopenfilename",
            &home,
            "*.mrpack|Modrinth modpacks",
        ])
        .output()
    {
        if output.status.success() {
            let path = String::from_utf8_lossy(&output.stdout).trim().to_string();
            if !path.is_empty() {
                return Some(path);
            }
        }
    }
    None
}

fn nav_item(ui: &mut egui::Ui, page: &mut Page, target: Page, label: &str) {
    let selected = *page == target;
    let text = RichText::new(label).color(if selected {
        Color32::WHITE
    } else {
        MUTED
    });
    let button = egui::Button::new(text)
        .fill(if selected {
            Color32::from_rgb(38, 31, 62)
        } else {
            Color32::TRANSPARENT
        })
        .rounding(Rounding::same(7.0))
        .min_size(Vec2::new(ui.available_width(), 32.0));
    if ui.add(button).clicked() {
        *page = target;
    }
    ui.add_space(2.0);
}

impl NebulaApp {
    fn new() -> Self {
        let session = auth::load_session().ok().flatten();
        let status = match &session {
            Some(s) => format!("Signed in as {}.", s.name),
            None => "Choose a version to get started.".to_string(),
        };
        Self {
            status,
            versions: Vec::new(),
            selected_version: None,
            loading_versions: false,
            busy: false,
            progress: Arc::new(Mutex::new(String::new())),
            mod_query: String::new(),
            mod_results: Vec::new(),
            mod_searching: false,
            installed_mods: Vec::new(),
            updates: Vec::new(),
            checking_updates: false,
            loaders: vec![
                "Vanilla".into(),
                "Fabric".into(),
                "Quilt".into(),
                "NeoForge".into(),
                "Forge".into(),
            ],
            selected_loader: 0,
            session,
            auth_pending: None,
            auth_rx: None,
            page: Page::Home,
            config: Config::load(),
            instances: scan_instances(),
            mods_instance: None,
            import_open: false,
            import_path: String::new(),
            initial_fetch_started: false,
            ver_rx: None,
            mod_rx: None,
            update_rx: None,
            task_rx: None,
        }
    }

    fn selected_version_id(&self) -> Option<String> {
        self.selected_version
            .and_then(|i| self.versions.get(i))
            .map(|v| v.id.clone())
    }

    fn loader_label(&self) -> String {
        self.loaders
            .get(self.selected_loader)
            .cloned()
            .unwrap_or_default()
    }

    /// The instance that the Mods page operates on: an explicitly chosen
    /// instance, otherwise the one matching the Home selection, otherwise the
    /// only/first installed instance.
    fn mods_target(&self) -> Option<(String, String, String)> {
        let selected = self.selected_version_id();
        let loader = self.loader_label();
        resolve_mods_target(
            self.mods_instance.as_deref(),
            &self.instances,
            selected.as_deref(),
            &loader,
        )
    }

    fn refresh_mods(&mut self) {
        self.installed_mods = match self.mods_target() {
            Some((dir, _, _)) => launch::instance_dir(&dir)
                .map(|path| modrinth::installed_entries(&path))
                .unwrap_or_default(),
            None => Vec::new(),
        };
        self.updates.clear();
    }

    fn start_refresh(&mut self, ctx: egui::Context) {
        if self.loading_versions {
            return;
        }
        self.loading_versions = true;
        self.status = "Fetching versions...".to_string();
        let (tx, rx) = mpsc::channel();
        self.ver_rx = Some(rx);
        thread::spawn(move || {
            let res = mojang::VersionManifest::fetch().map(|m| m.supported_releases());
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    fn start_install(&mut self, launch_after: bool, ctx: egui::Context) {
        let Some(idx) = self.selected_version else {
            return;
        };
        let Some(entry) = self.versions.get(idx).cloned() else {
            return;
        };
        if self.busy {
            return;
        }
        self.busy = true;
        self.set_progress("Starting...");
        let progress = self.progress.clone();
        let session = self.session.clone();
        let loader_name = self.loader_label();
        let java = self.config.java_path.clone();
        let memory_mb = self.config.memory_mb;
        let (tx, rx) = mpsc::channel();
        self.task_rx = Some(rx);
        thread::spawn(move || {
            let res = (|| -> Result<String> {
                let base_json = launch::fetch_version_json(&entry)?;
                let base_meta = launch::version_meta_from_json(&base_json)?;
                let (meta, loader_version) = loader::install_exact(
                    loader::Loader::from_label(&loader_name),
                    &base_json,
                    &base_meta,
                    None,
                    &progress,
                )?;
                let mut plan = launch::install(&meta, progress.clone())?;
                let is_modpack = instance::load(&plan.game_dir)
                    .map(|m| m.modpack.is_some())
                    .unwrap_or(false);
                if !is_modpack {
                    let instance_meta = instance::InstanceMeta {
                        name: entry.id.clone(),
                        mc_version: entry.id.clone(),
                        loader: loader_name.clone(),
                        loader_version,
                        modpack: None,
                        version_url: entry.url.clone(),
                    };
                    instance::save(&plan.game_dir, &instance_meta)?;
                }
                if !java.trim().is_empty() {
                    plan.java = java;
                }
                plan.memory_mb = memory_mb;
                if let Some(session) = session {
                    let session = auth::ensure_valid(&session)?;
                    plan.username = session.name;
                    plan.uuid = session.uuid;
                    plan.access_token = session.access_token;
                    plan.user_type = "msa".to_string();
                }
                if launch_after {
                    launch::launch(&plan)?;
                    Ok("Launched.".to_string())
                } else {
                    Ok("Install complete.".to_string())
                }
            })();
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    fn start_instance(&mut self, dir: String, ctx: egui::Context) {
        if self.busy {
            return;
        }
        let Some(inst) = self
            .instances
            .iter()
            .find(|candidate| candidate.dir == dir)
            .cloned()
        else {
            self.status = format!("Instance {dir} was not found.");
            return;
        };

        self.busy = true;
        self.set_progress("Preparing instance...");
        let progress = self.progress.clone();
        let session = self.session.clone();
        let java = self.config.java_path.clone();
        let memory_mb = self.config.memory_mb;
        let (tx, rx) = mpsc::channel();
        self.task_rx = Some(rx);
        thread::spawn(move || {
            let res = (|| -> Result<String> {
                let base_json = if inst.version_url.is_empty() {
                    let manifest = mojang::VersionManifest::fetch()?;
                    let entry = manifest
                        .versions
                        .iter()
                        .find(|version| version.id == inst.mc_version)
                        .with_context(|| {
                            format!(
                                "Minecraft {} is not in the version manifest",
                                inst.mc_version
                            )
                        })?;
                    launch::fetch_version_json(entry)?
                } else {
                    launch::fetch_json_url(&inst.version_url)?
                };
                let base_meta = launch::version_meta_from_json(&base_json)?;
                let exact = if inst.loader_version.is_empty() {
                    None
                } else {
                    Some(inst.loader_version.as_str())
                };
                let (meta, _) = loader::install_exact(
                    loader::Loader::from_label(&inst.loader),
                    &base_json,
                    &base_meta,
                    exact,
                    &progress,
                )?;
                let mut plan = launch::install_into(&meta, &inst.dir, progress.clone())?;
                if !java.trim().is_empty() {
                    plan.java = java;
                }
                plan.memory_mb = memory_mb;
                if let Some(session) = session {
                    let session = auth::ensure_valid(&session)?;
                    plan.username = session.name;
                    plan.uuid = session.uuid;
                    plan.access_token = session.access_token;
                    plan.user_type = "msa".to_string();
                }
                launch::launch(&plan)?;
                Ok("Launched.".to_string())
            })();
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    fn start_modpack_import(&mut self, source: String, ctx: egui::Context) {
        if self.busy || source.trim().is_empty() {
            return;
        }
        self.busy = true;
        self.set_progress("Importing modpack...");
        let source = source.trim().to_string();
        let progress = self.progress.clone();
        let (tx, rx) = mpsc::channel();
        self.task_rx = Some(rx);
        thread::spawn(move || {
            let res = modpack::import(&source, &progress).map(|pack| {
                format!(
                    "Imported modpack: {} ({} / {} {})",
                    pack.name, pack.mc_version, pack.loader, pack.loader_version
                )
            });
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    fn start_mod_search(&mut self, ctx: egui::Context) {
        let Some((_, version, loader)) = self.mods_target() else {
            return;
        };
        let query = self.mod_query.trim().to_string();
        if query.is_empty() || self.mod_searching {
            return;
        }
        self.mod_searching = true;
        self.status = "Searching mods...".to_string();
        let (tx, rx) = mpsc::channel();
        self.mod_rx = Some(rx);
        thread::spawn(move || {
            let res = modrinth::search(&query, &version, &loader, 20);
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    fn start_mod_install(&mut self, project_id: String, title: String, ctx: egui::Context) {
        let Some((instance, version, loader)) = self.mods_target() else {
            return;
        };
        if self.busy {
            return;
        }
        if loader == "Vanilla" {
            self.status = "Choose Fabric, Quilt, NeoForge or Forge to install mods.".to_string();
            return;
        }
        let Ok(instance) = launch::instance_dir(&instance) else {
            return;
        };
        self.busy = true;
        self.set_progress("Installing mod...");
        let progress = self.progress.clone();
        let (tx, rx) = mpsc::channel();
        self.task_rx = Some(rx);
        thread::spawn(move || {
            let res = (|| -> Result<String> {
                let installed = modrinth::install_with_dependencies(
                    &project_id,
                    &title,
                    &version,
                    &loader,
                    &instance,
                    &progress,
                )?;
                let names = installed
                    .iter()
                    .map(|m| m.name.as_str())
                    .collect::<Vec<_>>()
                    .join(", ");
                Ok(format!("Mods installed: {names}"))
            })();
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    fn start_update_check(&mut self, ctx: egui::Context) {
        let Some((_, version, loader)) = self.mods_target() else {
            return;
        };
        if self.checking_updates {
            return;
        }
        let entries = self.installed_mods.clone();
        if entries.iter().all(|m| m.project_id.is_empty() || !m.explicit) {
            self.status = "No Modrinth mods to check.".to_string();
            return;
        }
        self.checking_updates = true;
        self.status = "Checking mod updates...".to_string();
        let progress = self.progress.clone();
        let (tx, rx) = mpsc::channel();
        self.update_rx = Some(rx);
        thread::spawn(move || {
            let res = modrinth::check_updates(&entries, &version, &loader, &progress);
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    fn remove_mod(&mut self, file: &str) {
        let Some((instance, _, _)) = self.mods_target() else {
            return;
        };
        let Ok(dir) = launch::instance_dir(&instance) else {
            return;
        };
        match modrinth::remove_mod(&dir, file) {
            Ok(()) => {
                self.status = format!("Removed {file}.");
                self.refresh_mods();
            }
            Err(e) => self.status = format!("Could not remove {file}: {e:#}"),
        }
    }

    fn start_sign_in(&mut self) {
        if self.auth_rx.is_some() {
            return;
        }
        self.auth_pending = None;
        self.status = "Starting Microsoft sign-in...".to_string();
        self.auth_rx = Some(auth::spawn_login());
    }

    fn sign_out(&mut self) {
        match auth::clear_session() {
            Ok(()) => {
                self.session = None;
                self.status = "Signed out.".to_string();
            }
            Err(e) => self.status = format!("Sign-out error: {e:#}"),
        }
    }

    fn set_progress(&self, msg: &str) {
        if let Ok(mut p) = self.progress.lock() {
            *p = msg.to_string();
        }
    }

    fn poll_receivers(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.auth_rx {
            match rx.try_recv() {
                Ok(auth::AuthEvent::Code(info)) => {
                    self.auth_pending = Some(info);
                    self.status = "Waiting for Microsoft sign-in...".to_string();
                }
                Ok(auth::AuthEvent::Done(res)) => {
                    self.auth_rx = None;
                    self.auth_pending = None;
                    match res {
                        Ok(session) => {
                            self.status = format!("Signed in as {}.", session.name);
                            self.session = Some(session);
                        }
                        Err(e) => self.status = format!("Sign-in error: {e:#}"),
                    }
                }
                Err(mpsc::TryRecvError::Empty) => {}
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.auth_rx = None;
                    self.auth_pending = None;
                }
            }
        }
        if let Some(rx) = &self.ver_rx {
            if let Ok(res) = rx.try_recv() {
                self.loading_versions = false;
                self.ver_rx = None;
                match res {
                    Ok(versions) => {
                        self.status = format!("Loaded {} versions.", versions.len());
                        self.versions = versions;
                        if self.selected_version.is_none() && !self.versions.is_empty() {
                            self.selected_version = Some(0);
                        }
                    }
                    Err(e) => self.status = format!("Error: {e:#}"),
                }
            }
        }
        if let Some(rx) = &self.mod_rx {
            if let Ok(res) = rx.try_recv() {
                self.mod_searching = false;
                self.mod_rx = None;
                match res {
                    Ok(hits) => {
                        self.status = format!("Found {} mods.", hits.len());
                        self.mod_results = hits;
                    }
                    Err(e) => self.status = format!("Mod search error: {e:#}"),
                }
            }
        }
        if let Some(rx) = &self.update_rx {
            if let Ok(res) = rx.try_recv() {
                self.checking_updates = false;
                self.update_rx = None;
                match res {
                    Ok(updates) => {
                        self.status = if updates.is_empty() {
                            "All mods are up to date.".to_string()
                        } else {
                            format!("{} mod update(s) available.", updates.len())
                        };
                        self.updates = updates;
                    }
                    Err(e) => self.status = format!("Update check error: {e:#}"),
                }
            }
        }
        if let Some(rx) = &self.task_rx {
            if let Ok(res) = rx.try_recv() {
                self.busy = false;
                self.task_rx = None;
                match res {
                    Ok(msg) => {
                        let launched = msg == "Launched.";
                        let installed_mod = msg.starts_with("Mods installed");
                        let imported_modpack = msg.starts_with("Imported modpack");
                        self.status = msg.clone();
                        self.set_progress(&msg);
                        if !launched {
                            self.instances = scan_instances();
                        }
                        if imported_modpack {
                            self.import_open = false;
                            self.import_path.clear();
                        }
                        if installed_mod || self.page == Page::Mods {
                            self.refresh_mods();
                        }
                        if launched && self.config.close_after_launch {
                            ctx.send_viewport_cmd(egui::ViewportCommand::Close);
                        }
                    }
                    Err(e) => {
                        let msg = format!("Error: {e:#}");
                        self.status = msg.clone();
                        self.set_progress(&msg);
                    }
                }
            }
        }
    }

    fn sidebar(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("sidebar")
            .exact_width(168.0)
            .resizable(false)
            .frame(
                egui::Frame::none()
                    .fill(PANEL)
                    .inner_margin(egui::Margin::symmetric(12.0, 14.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("●").color(ACCENT).size(11.0));
                    ui.label(RichText::new("NEBULA").strong().size(14.0));
                });
                ui.add_space(20.0);
                nav_item(ui, &mut self.page, Page::Home, "Home");
                nav_item(ui, &mut self.page, Page::Mods, "Mods");
                nav_item(ui, &mut self.page, Page::Settings, "Settings");

                ui.with_layout(egui::Layout::bottom_up(egui::Align::LEFT), |ui| {
                    match &self.session {
                        Some(session) => {
                            ui.label(RichText::new(&session.name).size(12.0));
                            ui.label(
                                RichText::new("Microsoft account")
                                    .color(MUTED)
                                    .size(10.0),
                            );
                        }
                        None => {
                            ui.label(RichText::new("Not signed in").color(MUTED).size(12.0));
                            ui.label(
                                RichText::new("Microsoft account")
                                    .color(MUTED)
                                    .size(10.0),
                            );
                        }
                    }
                });
            });
    }

    fn topbar(&mut self, ctx: &egui::Context) {
        let title = match self.page {
            Page::Home => "Home",
            Page::Mods => "Mods",
            Page::Settings => "Settings",
        };
        let mut sign_in = false;
        let mut sign_out = false;

        egui::TopBottomPanel::top("topbar")
            .frame(
                egui::Frame::none()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(18.0, 10.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new(title).size(18.0).strong());
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        match &self.session {
                            Some(session) => {
                                if ui.small_button("Sign out").clicked() {
                                    sign_out = true;
                                }
                                ui.label(RichText::new(&session.name).color(MUTED).size(12.0));
                                ui.label(RichText::new("●").color(ACCENT).size(9.0));
                            }
                            None => {
                                if self.auth_rx.is_some() {
                                    ui.spinner();
                                    ui.label(
                                        RichText::new("Signing in...").color(MUTED).size(12.0),
                                    );
                                } else if ui.button("Sign in").clicked() {
                                    sign_in = true;
                                }
                            }
                        }
                    });
                });
            });

        if sign_in {
            self.start_sign_in();
        }
        if sign_out {
            self.sign_out();
        }
    }

    fn bottom_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("statusbar")
            .frame(
                egui::Frame::none()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(18.0, 6.0)),
            )
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    let progress = self.progress.lock().map(|p| p.clone()).unwrap_or_default();
                    let shown = if self.busy && !progress.is_empty() {
                        progress
                    } else {
                        self.status.clone()
                    };
                    ui.label(RichText::new(shown).color(MUTED).size(11.0));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(format!("v{}", env!("CARGO_PKG_VERSION")))
                                .color(MUTED)
                                .size(10.0),
                        );
                    });
                });
            });
    }

    fn import_window(&mut self, ctx: &egui::Context) {
        let mut open = self.import_open;
        let mut browse = false;
        let mut start = false;

        egui::Window::new("Import modpack")
            .open(&mut open)
            .collapsible(false)
            .resizable(false)
            .anchor(egui::Align2::CENTER_CENTER, Vec2::ZERO)
            .show(ctx, |ui| {
                ui.set_min_width(440.0);
                ui.label(
                    RichText::new("Modrinth .mrpack file or URL")
                        .color(MUTED)
                        .size(11.0),
                );
                ui.add(
                    egui::TextEdit::singleline(&mut self.import_path)
                        .hint_text("/path/to/pack.mrpack")
                        .desired_width(f32::INFINITY),
                );
                ui.add_space(4.0);
                ui.horizontal(|ui| {
                    if ui.button("Browse...").clicked() {
                        browse = true;
                    }
                    if ui
                        .add_enabled(
                            !self.busy && !self.import_path.trim().is_empty(),
                            egui::Button::new(RichText::new("Import").color(Color32::WHITE))
                                .fill(ACCENT),
                        )
                        .clicked()
                    {
                        start = true;
                    }
                    if self.busy {
                        ui.spinner();
                    }
                });
                ui.add_space(4.0);
                ui.small("You can also drag a .mrpack file onto the window.");
                ui.small(
                    "CurseForge .zip packs are not supported yet; importing those needs an API key.",
                );
            });

        if browse {
            if let Some(path) = pick_modpack_file() {
                self.import_path = path;
            } else {
                self.status = "No file selected (zenity or kdialog is required to browse).".to_string();
            }
        }
        if start {
            let source = self.import_path.trim().to_string();
            self.start_modpack_import(source, ctx.clone());
        }
        self.import_open = open;
    }

    fn home_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.add_space(4.0);
        let mut play = false;
        let mut install = false;

        egui::Frame::none()
            .fill(Color32::from_rgb(31, 24, 56))
            .rounding(Rounding::same(12.0))
            .inner_margin(egui::Margin::same(20.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.set_min_height(148.0);
                ui.label(RichText::new("FEATURED INSTALLATION").color(MUTED).size(9.0));
                ui.add_space(6.0);
                ui.label(RichText::new("Minecraft").size(30.0).strong());
                let subtitle = match self.selected_version_id() {
                    Some(version) => {
                        format!("Java Edition · {version} · {}", self.loader_label())
                    }
                    None => "Java Edition · choose a version below".to_string(),
                };
                ui.label(RichText::new(subtitle).color(MUTED).size(12.0));
                ui.add_space(16.0);
                ui.horizontal(|ui| {
                    let can = !self.busy && self.selected_version.is_some();
                    let play_button = egui::Button::new(RichText::new("Play").color(Color32::WHITE))
                        .fill(ACCENT)
                        .rounding(Rounding::same(7.0))
                        .min_size(Vec2::new(92.0, 30.0));
                    if ui.add_enabled(can, play_button).clicked() {
                        play = true;
                    }
                    if ui
                        .add_enabled(
                            can,
                            egui::Button::new("Install").min_size(Vec2::new(78.0, 30.0)),
                        )
                        .clicked()
                    {
                        install = true;
                    }
                    if self.busy {
                        ui.spinner();
                    }
                });
            });

        if install {
            self.start_install(false, ctx.clone());
        }
        if play {
            self.start_install(true, ctx.clone());
        }

        ui.add_space(10.0);
        let mut refresh = false;
        egui::Frame::none()
            .fill(CARD)
            .rounding(Rounding::same(9.0))
            .inner_margin(egui::Margin::symmetric(14.0, 10.0))
            .show(ui, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("Version").color(MUTED).size(11.0));
                    let selected_label = self
                        .selected_version
                        .and_then(|i| self.versions.get(i))
                        .map(|v| v.id.clone())
                        .unwrap_or_else(|| "Select".to_string());
                    egui::ComboBox::from_id_salt("version")
                        .selected_text(selected_label)
                        .show_ui(ui, |ui| {
                            for (i, version) in self.versions.iter().enumerate() {
                                ui.selectable_value(&mut self.selected_version, Some(i), &version.id);
                            }
                        });
                    ui.add_space(8.0);
                    ui.label(RichText::new("Loader").color(MUTED).size(11.0));
                    let loader_label = self.loader_label();
                    let loader_before = self.selected_loader;
                    egui::ComboBox::from_id_salt("loader")
                        .selected_text(loader_label)
                        .show_ui(ui, |ui| {
                            for (i, loader) in self.loaders.iter().enumerate() {
                                ui.selectable_value(&mut self.selected_loader, i, loader);
                            }
                        });
                    if loader_before != self.selected_loader {
                        self.updates.clear();
                    }
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        if ui
                            .add_enabled(!self.loading_versions, egui::Button::new("Refresh"))
                            .clicked()
                        {
                            refresh = true;
                        }
                        if self.loading_versions {
                            ui.spinner();
                        }
                    });
                });
            });
        if refresh {
            self.start_refresh(ctx.clone());
        }

        if self.session.is_none() {
            ui.add_space(14.0);
            let mut sign_in = false;
            egui::Frame::none()
                .fill(CARD)
                .rounding(Rounding::same(9.0))
                .inner_margin(egui::Margin::same(16.0))
                .show(ui, |ui| {
                    ui.label(RichText::new("Sign in to Nebula").size(16.0).strong());
                    ui.label(
                        RichText::new(
                            "Use your Microsoft account to play Minecraft with your own profile.",
                        )
                        .color(MUTED)
                        .size(12.0),
                    );
                    ui.add_space(10.0);
                    if ui
                        .add_enabled(
                            self.auth_rx.is_none(),
                            egui::Button::new(RichText::new("Connect with Microsoft").color(Color32::WHITE))
                                .fill(ACCENT),
                        )
                        .clicked()
                    {
                        sign_in = true;
                    }
                    if let Some(info) = &self.auth_pending {
                        ui.add_space(8.0);
                        ui.horizontal_wrapped(|ui| {
                            ui.label("Open");
                            ui.hyperlink_to(&info.verification_uri, &info.verification_uri);
                            ui.label("and enter the code:");
                        });
                        ui.horizontal(|ui| {
                            ui.monospace(RichText::new(&info.user_code).size(16.0).strong());
                        });
                        ui.small(&info.message);
                    }
                });
            if sign_in {
                self.start_sign_in();
            }
        }

        ui.add_space(16.0);
        let mut open_import = false;
        let mut refresh_instances = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Installs").size(15.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(!self.busy, egui::Button::new("Import modpack").small())
                    .clicked()
                {
                    open_import = true;
                }
                if ui.small_button("Refresh").clicked() {
                    refresh_instances = true;
                }
            });
        });
        if open_import {
            self.import_open = true;
        }
        if refresh_instances {
            self.instances = scan_instances();
        }
        ui.add_space(4.0);
        if self.instances.is_empty() {
            ui.label(
                RichText::new("No instances yet. Install a version above or import a modpack.")
                    .color(MUTED)
                    .size(12.0),
            );
        } else {
            let mut play_instance: Option<String> = None;
            for inst in &self.instances {
                let path = launch::instance_dir(&inst.dir).ok();
                egui::Frame::none()
                    .fill(CARD)
                    .rounding(Rounding::same(8.0))
                    .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.horizontal(|ui| {
                                    ui.label(RichText::new(&inst.name).size(13.0));
                                    if inst.modpack.is_some() {
                                        ui.label(
                                            RichText::new("MODPACK").color(ACCENT).size(9.0),
                                        );
                                    }
                                });
                                let loader = if inst.loader_version.is_empty() {
                                    inst.loader.clone()
                                } else {
                                    format!("{} {}", inst.loader, inst.loader_version)
                                };
                                ui.label(
                                    RichText::new(format!(
                                        "Minecraft {} · {}",
                                        inst.mc_version, loader
                                    ))
                                    .color(MUTED)
                                    .size(10.5),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add_enabled(
                                            !self.busy,
                                            egui::Button::new("Play").small(),
                                        )
                                        .clicked()
                                    {
                                        play_instance = Some(inst.dir.clone());
                                    }
                                    if let Some(path) = &path {
                                        if ui.small_button("Open folder").clicked() {
                                            open_path(path);
                                        }
                                    }
                                },
                            );
                        });
                    });
                ui.add_space(5.0);
            }
            if let Some(dir) = play_instance {
                self.start_instance(dir, ctx.clone());
            }
        }
    }

    fn mods_ui(&mut self, ui: &mut egui::Ui, ctx: &egui::Context) {
        ui.add_space(4.0);
        ui.label(RichText::new("Search Modrinth").size(15.0).strong());
        ui.add_space(2.0);
        let target = self.mods_target();
        let mut choices: Vec<(String, String)> = self
            .instances
            .iter()
            .map(|inst| {
                (
                    inst.dir.clone(),
                    format!("{} · Minecraft {}", inst.name, inst.mc_version),
                )
            })
            .collect();
        if let Some((dir, version, loader)) = &target {
            if !choices.iter().any(|(choice, _)| choice == dir) {
                choices.insert(0, (dir.clone(), format!("{version} · {loader} (not installed)")));
            }
        }
        let current_label = target
            .as_ref()
            .and_then(|(dir, version, loader)| {
                choices
                    .iter()
                    .find(|(choice, _)| choice == dir)
                    .map(|(_, label)| label.clone())
                    .or_else(|| Some(format!("{version} · {loader}")))
            })
            .unwrap_or_else(|| "Select an instance".to_string());

        let mut target_changed = false;
        ui.horizontal(|ui| {
            ui.label(RichText::new("Instance").color(MUTED).size(11.0));
            egui::ComboBox::from_id_salt("mods-instance")
                .selected_text(current_label)
                .show_ui(ui, |ui| {
                    for (dir, label) in &choices {
                        let selected = target
                            .as_ref()
                            .map(|(current, _, _)| current == dir)
                            .unwrap_or(false);
                        if ui.selectable_label(selected, label).clicked() {
                            self.mods_instance = Some(dir.clone());
                            target_changed = true;
                        }
                    }
                });
        });
        if target_changed {
            self.refresh_mods();
        }
        let target = self.mods_target();
        ui.add_space(2.0);
        let profile = match &target {
            Some((_, version, loader)) => format!("{} · {}", version, loader),
            None => "No instance available".to_string(),
        };
        ui.label(
            RichText::new(format!("Find mods for {profile}."))
                .color(MUTED)
                .size(12.0),
        );
        ui.add_space(8.0);

        let mut search = false;
        ui.horizontal(|ui| {
            ui.add(
                egui::TextEdit::singleline(&mut self.mod_query)
                    .hint_text("Search mods...")
                    .desired_width(280.0),
            );
            let can_search =
                !self.mod_searching && !self.mod_query.trim().is_empty() && target.is_some();
            if ui
                .add_enabled(can_search, egui::Button::new("Search"))
                .clicked()
            {
                search = true;
            }
            if self.mod_searching {
                ui.spinner();
            }
        });
        if search {
            self.start_mod_search(ctx.clone());
        }

        ui.add_space(16.0);
        ui.horizontal(|ui| {
            ui.label(RichText::new("Installed mods").size(15.0).strong());
            ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                if ui
                    .add_enabled(
                        !self.checking_updates
                            && !self.installed_mods.is_empty()
                            && target.is_some(),
                        egui::Button::new("Check updates"),
                    )
                    .clicked()
                {
                    self.start_update_check(ctx.clone());
                }
                if self.checking_updates {
                    ui.spinner();
                }
            });
        });
        ui.add_space(4.0);
        if self.installed_mods.is_empty() {
            let text = if target.is_some() {
                "No mods installed for this instance."
            } else {
                "Import a modpack or install a version first."
            };
            ui.label(RichText::new(text).color(MUTED).size(12.0));
        } else {
            let mut remove: Option<String> = None;
            let mut update: Option<(String, String)> = None;
            for entry in &self.installed_mods {
                let update_number = self
                    .updates
                    .iter()
                    .find(|(project, _)| project == &entry.project_id)
                    .map(|(_, info)| info.version_number.clone());
                egui::Frame::none()
                    .fill(CARD)
                    .rounding(Rounding::same(8.0))
                    .inner_margin(egui::Margin::symmetric(12.0, 7.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&entry.name).size(12.5));
                                let detail = if entry.version_number.is_empty() {
                                    entry.file.clone()
                                } else {
                                    format!("{} · {}", entry.version_number, entry.file)
                                };
                                ui.label(RichText::new(detail).color(MUTED).size(10.5));
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("Remove").clicked() {
                                        remove = Some(entry.file.clone());
                                    }
                                    match &update_number {
                                        Some(number) => {
                                            if ui.small_button("Update").clicked() {
                                                update = Some((
                                                    entry.project_id.clone(),
                                                    entry.name.clone(),
                                                ));
                                            }
                                            ui.label(
                                                RichText::new(format!("→ {number}"))
                                                    .color(ACCENT)
                                                    .size(10.5),
                                            );
                                        }
                                        None => {}
                                    }
                                },
                            );
                        });
                    });
                ui.add_space(4.0);
            }
            if let Some(file) = remove {
                self.remove_mod(&file);
            }
            if let Some((project_id, name)) = update {
                self.start_mod_install(project_id, name, ctx.clone());
            }
        }
        if target.is_some() && ui.small_button("Refresh list").clicked() {
            self.refresh_mods();
        }

        ui.add_space(16.0);
        ui.label(RichText::new("Popular for your profile").size(15.0).strong());
        ui.add_space(4.0);
        if self.mod_results.is_empty() {
            ui.label(
                RichText::new("Search to see mods from Modrinth.")
                    .color(MUTED)
                    .size(12.0),
            );
        } else {
            let can_install = target
                .as_ref()
                .map(|(_, _, loader)| loader != "Vanilla")
                .unwrap_or(false)
                && !self.busy;
            let mut install: Option<(String, String)> = None;
            for hit in &self.mod_results {
                egui::Frame::none()
                    .fill(CARD)
                    .rounding(Rounding::same(8.0))
                    .inner_margin(egui::Margin::symmetric(12.0, 8.0))
                    .show(ui, |ui| {
                        ui.horizontal(|ui| {
                            ui.vertical(|ui| {
                                ui.label(RichText::new(&hit.title).size(13.0).strong());
                                ui.label(
                                    RichText::new(&hit.description).color(MUTED).size(11.0),
                                );
                            });
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui
                                        .add_enabled(
                                            can_install,
                                            egui::Button::new("Install").small(),
                                        )
                                        .clicked()
                                    {
                                        install =
                                            Some((hit.project_id.clone(), hit.title.clone()));
                                    }
                                    ui.label(
                                        RichText::new(format!("{}", hit.downloads))
                                            .color(MUTED)
                                            .size(10.0),
                                    );
                                },
                            );
                        });
                    });
                ui.add_space(5.0);
            }
            if let Some((project_id, title)) = install {
                self.start_mod_install(project_id, title, ctx.clone());
            }
        }
    }

    fn settings_ui(&mut self, ui: &mut egui::Ui) {
        let before = self.config.clone();
        ui.add_space(4.0);
        ui.label(RichText::new("Settings").size(20.0).strong());
        ui.add_space(2.0);
        ui.label(
            RichText::new("Configure Nebula's appearance and game runtime options.")
                .color(MUTED)
                .size(12.0),
        );
        ui.add_space(12.0);

        egui::Frame::none()
            .fill(CARD)
            .rounding(Rounding::same(10.0))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new("LAUNCHER").color(MUTED).size(10.0));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("Theme");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new(&self.config.theme).color(MUTED));
                    });
                });
                ui.horizontal(|ui| {
                    ui.label("Language");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(RichText::new("English").color(MUTED));
                    });
                });
                ui.checkbox(
                    &mut self.config.close_after_launch,
                    "Close launcher after starting Minecraft",
                );
            });

        ui.add_space(10.0);
        egui::Frame::none()
            .fill(CARD)
            .rounding(Rounding::same(10.0))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new("GAME RUNTIME").color(MUTED).size(10.0));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    ui.label("Java path");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::TextEdit::singleline(&mut self.config.java_path)
                                .desired_width(260.0)
                                .hint_text("java"),
                        );
                    });
                });
                ui.horizontal(|ui| {
                    ui.label("Memory allocation");
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.add(
                            egui::Slider::new(&mut self.config.memory_mb, 1024..=8192)
                                .step_by(512.0)
                                .suffix(" MB"),
                        );
                    });
                });
            });

        ui.add_space(10.0);
        egui::Frame::none()
            .fill(CARD)
            .rounding(Rounding::same(10.0))
            .inner_margin(egui::Margin::same(14.0))
            .show(ui, |ui| {
                ui.set_min_width(ui.available_width());
                ui.label(RichText::new("GAME DIRECTORY").color(MUTED).size(10.0));
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    match launch::data_dir() {
                        Ok(dir) => {
                            let path = dir.join("instances");
                            ui.label(RichText::new(path.to_string_lossy()).color(MUTED).size(12.0));
                            ui.with_layout(
                                egui::Layout::right_to_left(egui::Align::Center),
                                |ui| {
                                    if ui.small_button("Open folder").clicked() {
                                        open_path(&path);
                                    }
                                },
                            );
                        }
                        Err(e) => {
                            ui.label(RichText::new(format!("Unavailable: {e}")).color(MUTED));
                        }
                    }
                });
            });

        if before != self.config {
            if let Err(e) = self.config.save() {
                self.status = format!("Failed to save settings: {e:#}");
            }
        }
    }
}

impl eframe::App for NebulaApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        if !self.initial_fetch_started && self.versions.is_empty() && !self.loading_versions {
            self.initial_fetch_started = true;
            self.start_refresh(ctx.clone());
        }

        self.poll_receivers(ctx);

        if let Some(path) = ctx.input(|input| {
            input
                .raw
                .dropped_files
                .iter()
                .find_map(|file| file.path.clone())
        }) {
            if is_modpack_file(&path) {
                self.import_path = path.to_string_lossy().to_string();
                self.import_open = true;
            } else {
                self.status = "Drop a .mrpack file to import a modpack.".to_string();
            }
        }

        let previous_page = self.page;
        self.sidebar(ctx);
        self.topbar(ctx);
        self.bottom_bar(ctx);

        egui::CentralPanel::default()
            .frame(
                egui::Frame::none()
                    .fill(BG)
                    .inner_margin(egui::Margin::symmetric(18.0, 8.0)),
            )
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| match self.page {
                        Page::Home => self.home_ui(ui, ctx),
                        Page::Mods => self.mods_ui(ui, ctx),
                        Page::Settings => self.settings_ui(ui),
                    });
            });

        if self.page != previous_page && self.page == Page::Mods {
            self.refresh_mods();
        }

        if self.import_open {
            self.import_window(ctx);
        }

        if self.busy || self.loading_versions || self.mod_searching || self.auth_rx.is_some() {
            ctx.request_repaint();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn inst(dir: &str, mc: &str, loader: &str) -> instance::InstanceSummary {
        instance::InstanceSummary {
            dir: dir.to_string(),
            name: dir.to_string(),
            mc_version: mc.to_string(),
            loader: loader.to_string(),
            loader_version: String::new(),
            modpack: None,
            version_url: String::new(),
        }
    }

    #[test]
    fn mods_target_prefers_explicit_instance() {
        let instances = vec![inst("pack", "1.20.1", "Forge"), inst("1.21.11", "1.21.11", "Fabric")];
        let target = resolve_mods_target(Some("pack"), &instances, Some("1.21.11"), "Fabric");
        assert_eq!(target, Some(("pack".into(), "1.20.1".into(), "Forge".into())));
    }

    #[test]
    fn mods_target_uses_selected_instance_metadata() {
        let instances = vec![inst("pack", "1.20.1", "Forge")];
        let target = resolve_mods_target(None, &instances, Some("pack"), "Vanilla");
        assert_eq!(target, Some(("pack".into(), "1.20.1".into(), "Forge".into())));
    }

    #[test]
    fn mods_target_falls_back_to_selected_version() {
        let instances = vec![inst("pack", "1.20.1", "Forge")];
        let target = resolve_mods_target(None, &instances, Some("1.21.11"), "NeoForge");
        assert_eq!(
            target,
            Some(("1.21.11".into(), "1.21.11".into(), "NeoForge".into()))
        );
    }

    #[test]
    fn mods_target_falls_back_to_first_instance() {
        let instances = vec![inst("pack", "1.20.1", "Forge")];
        let target = resolve_mods_target(None, &instances, None, "Vanilla");
        assert_eq!(target, Some(("pack".into(), "1.20.1".into(), "Forge".into())));
    }

    #[test]
    fn mods_target_is_empty_without_instances_or_selection() {
        assert_eq!(resolve_mods_target(None, &[], None, "Vanilla"), None);
    }
}
