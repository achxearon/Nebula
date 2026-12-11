mod auth;
mod launch;
mod loader;
mod modrinth;
mod mojang;

use anyhow::Result;
use eframe::egui;
use std::sync::mpsc::{self, Receiver};
use std::sync::{Arc, Mutex};
use std::thread;

fn main() -> eframe::Result<()> {
    let options = eframe::NativeOptions {
        viewport: egui::ViewportBuilder::default().with_inner_size([760.0, 520.0]),
        ..Default::default()
    };
    eframe::run_native(
        "Nebula",
        options,
        Box::new(|_cc| Ok(Box::new(NebulaApp::new()))),
    )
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

    loaders: Vec<String>,
    selected_loader: usize,

    session: Option<auth::Session>,
    auth_pending: Option<auth::DeviceCodeInfo>,
    auth_rx: Option<Receiver<auth::AuthEvent>>,

    ver_rx: Option<Receiver<Result<Vec<mojang::VersionEntry>>>>,
    mod_rx: Option<Receiver<Result<Vec<modrinth::ProjectHit>>>>,
    task_rx: Option<Receiver<Result<String>>>,
}

impl NebulaApp {
    fn new() -> Self {
        let session = auth::load_session().ok().flatten();
        let status = match &session {
            Some(s) => format!("Signed in as {}.", s.name),
            None => "Ready. Click Refresh versions.".to_string(),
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
            ver_rx: None,
            mod_rx: None,
            task_rx: None,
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

    fn selected_version_id(&self) -> Option<String> {
        self.selected_version
            .and_then(|i| self.versions.get(i))
            .map(|v| v.id.clone())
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
        let Some(idx) = self.selected_version else { return; };
        let Some(entry) = self.versions.get(idx).cloned() else { return; };
        if self.busy {
            return;
        }
        self.busy = true;
        self.set_progress("Starting...");
        let progress = self.progress.clone();
        let session = self.session.clone();
        let loader_name = self
            .loaders
            .get(self.selected_loader)
            .cloned()
            .unwrap_or_default();
        let (tx, rx) = mpsc::channel();
        self.task_rx = Some(rx);
        thread::spawn(move || {
            let res = (|| -> Result<String> {
                let base_json = launch::fetch_version_json(&entry)?;
                let base_meta = launch::version_meta_from_json(&base_json)?;
                let meta = loader::install(
                    loader::Loader::from_label(&loader_name),
                    &base_json,
                    &base_meta,
                    &progress,
                )?;
                let mut plan = launch::install(&meta, progress.clone())?;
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

    fn start_mod_search(&mut self, ctx: egui::Context) {
        let Some(ver) = self.selected_version_id() else { return; };
        let query = self.mod_query.trim().to_string();
        if query.is_empty() || self.mod_searching {
            return;
        }
        self.mod_searching = true;
        self.status = "Searching mods...".to_string();
        let (tx, rx) = mpsc::channel();
        self.mod_rx = Some(rx);
        thread::spawn(move || {
            let res = modrinth::search(&query, &ver, 20);
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    fn start_mod_install(&mut self, project_id: String, ctx: egui::Context) {
        let Some(ver) = self.selected_version_id() else { return; };
        if self.busy {
            return;
        }
        self.busy = true;
        self.set_progress("Installing mod...");
        let (tx, rx) = mpsc::channel();
        self.task_rx = Some(rx);
        thread::spawn(move || {
            let res = (|| -> Result<String> {
                let mods_dir = launch::instance_dir(&ver)?.join("mods");
                let name = modrinth::install_mod(&project_id, &ver, &mods_dir)?;
                Ok(format!("Installed mod: {name}"))
            })();
            let _ = tx.send(res);
            ctx.request_repaint();
        });
    }

    fn set_progress(&self, msg: &str) {
        if let Ok(mut p) = self.progress.lock() {
            *p = msg.to_string();
        }
    }

    fn poll_receivers(&mut self) {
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
                    Ok(v) => {
                        self.status = format!("Loaded {} versions.", v.len());
                        self.versions = v;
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
        if let Some(rx) = &self.task_rx {
            if let Ok(res) = rx.try_recv() {
                self.busy = false;
                self.task_rx = None;
                match res {
                    Ok(msg) => {
                        self.status = msg.clone();
                        self.set_progress(&msg);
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
}

impl eframe::App for NebulaApp {
    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        self.poll_receivers();

        egui::CentralPanel::default().show(ctx, |ui| {
            ui.heading("Nebula");
            ui.add_space(8.0);

            let signed_in_name = self.session.as_ref().map(|s| s.name.clone());
            let auth_running = self.auth_rx.is_some();
            let mut sign_out_clicked = false;
            let mut sign_in_clicked = false;
            ui.horizontal(|ui| match &signed_in_name {
                Some(name) => {
                    ui.label(format!("Signed in as {name}"));
                    if ui.button("Sign out").clicked() {
                        sign_out_clicked = true;
                    }
                }
                None => {
                    if ui
                        .add_enabled(!auth_running, egui::Button::new("Sign in with Microsoft"))
                        .clicked()
                    {
                        sign_in_clicked = true;
                    }
                    if auth_running {
                        ui.spinner();
                    }
                }
            });
            if sign_out_clicked {
                self.sign_out();
            }
            if sign_in_clicked {
                self.start_sign_in();
            }
            if let Some(info) = &self.auth_pending {
                ui.horizontal_wrapped(|ui| {
                    ui.label("Open");
                    ui.hyperlink_to(&info.verification_uri, &info.verification_uri);
                    ui.label("and enter the code:");
                });
                ui.horizontal(|ui| {
                    ui.monospace(&info.user_code);
                });
                ui.small(&info.message);
            }
            ui.add_space(8.0);

            ui.horizontal(|ui| {
                if ui
                    .add_enabled(!self.loading_versions, egui::Button::new("Refresh versions"))
                    .clicked()
                {
                    self.start_refresh(ctx.clone());
                }
                if self.loading_versions {
                    ui.spinner();
                }
            });

            let selected_label = self
                .selected_version
                .and_then(|i| self.versions.get(i))
                .map(|v| v.id.clone())
                .unwrap_or_else(|| "Select version".to_string());

            egui::ComboBox::from_label("Version")
                .selected_text(selected_label)
                .show_ui(ui, |ui| {
                    for (i, v) in self.versions.iter().enumerate() {
                        ui.selectable_value(&mut self.selected_version, Some(i), &v.id);
                    }
                });

            let loader_label = self
                .loaders
                .get(self.selected_loader)
                .cloned()
                .unwrap_or_default();
            egui::ComboBox::from_label("Loader")
                .selected_text(loader_label)
                .show_ui(ui, |ui| {
                    for (i, l) in self.loaders.iter().enumerate() {
                        ui.selectable_value(&mut self.selected_loader, i, l);
                    }
                });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let can_act = !self.busy && self.selected_version.is_some();
                if ui.add_enabled(can_act, egui::Button::new("Install")).clicked() {
                    self.start_install(false, ctx.clone());
                }
                if ui.add_enabled(can_act, egui::Button::new("Play")).clicked() {
                    self.start_install(true, ctx.clone());
                }
                if self.busy {
                    ui.spinner();
                }
            });

            ui.add_space(8.0);
            ui.separator();
            ui.label("Mods (Modrinth)");
            ui.horizontal(|ui| {
                ui.text_edit_singleline(&mut self.mod_query);
                let can_search = !self.mod_searching
                    && !self.mod_query.trim().is_empty()
                    && self.selected_version.is_some();
                if ui.add_enabled(can_search, egui::Button::new("Search")).clicked() {
                    self.start_mod_search(ctx.clone());
                }
                if self.mod_searching {
                    ui.spinner();
                }
            });

            let mut install_project: Option<String> = None;
            egui::ScrollArea::vertical().max_height(180.0).show(ui, |ui| {
                for hit in &self.mod_results {
                    ui.horizontal(|ui| {
                        ui.label(&hit.title);
                        ui.small(format!("({} downloads)", hit.downloads));
                        if ui.small_button("Install").clicked() {
                            install_project = Some(hit.project_id.clone());
                        }
                    });
                    ui.small(&hit.description);
                    ui.add_space(4.0);
                }
            });
            if let Some(project_id) = install_project {
                self.start_mod_install(project_id, ctx.clone());
            }

            ui.add_space(8.0);
            ui.separator();
            let progress_text = self.progress.lock().map(|p| p.clone()).unwrap_or_default();
            if self.busy && !progress_text.is_empty() {
                ui.label(&progress_text);
            } else {
                ui.label(&self.status);
            }
        });

        if self.busy || self.loading_versions || self.mod_searching || self.auth_rx.is_some() {
            ctx.request_repaint();
        }
    }
}
