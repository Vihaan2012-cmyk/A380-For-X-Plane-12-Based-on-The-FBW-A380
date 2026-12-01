#![cfg_attr(windows, windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};

use a380x_xp_engine::install::{self, Answers, Ctx, Msg, Remembered, Sounds};
use a380x_xp_engine::liveries::{self, Livery};
use a380x_xp_engine::DEFAULT_REPO;
use eframe::egui;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const TEXTURES: [(u32, &str); 4] = [(1024, "1K"), (2048, "2K"), (4096, "4K"), (8192, "8K")];
const NORMALS: [(u32, &str); 3] = [(1024, "1K"), (2048, "2K"), (4096, "4K")];

#[derive(Clone, Copy, PartialEq)]
enum Sim {
    Xp12,
    Xp11,
}

#[derive(Clone, Copy, PartialEq)]
enum Detail {
    Full,
    Decimated,
}

struct Status {
    installed: Option<String>,
    textures: Option<u32>,
    latest: Result<String, String>,
}

enum Job {
    Install,
    Uninstall,
    Livery,
}

struct LiveryRow {
    livery: Livery,
    edition: String,
}

struct App {
    sim: Sim,
    xplane: String,
    textures: u32,
    normals: u32,
    cockpit: Detail,
    cabin: Detail,
    sounds: Sounds,
    status: Option<Status>,
    status_rx: Option<Receiver<Status>>,
    job: Option<(Job, Receiver<Msg>)>,
    progress: f32,
    line: String,
    log: Vec<String>,
    liveries_open: bool,
    liveries: Option<Result<Vec<LiveryRow>, String>>,
    liveries_rx: Option<Receiver<Result<Vec<Livery>, String>>>,
    confirm_uninstall: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        cc.egui_ctx.set_visuals(egui::Visuals::light());
        let mut app = App {
            sim: Sim::Xp12,
            xplane: String::new(),
            textures: install::FULL_TEXTURES,
            normals: 2048,
            cockpit: Detail::Full,
            cabin: Detail::Full,
            sounds: Sounds::Ftsim,
            status: None,
            status_rx: None,
            job: None,
            progress: 0.0,
            line: "Ready".to_owned(),
            log: Vec::new(),
            liveries_open: false,
            liveries: None,
            liveries_rx: None,
            confirm_uninstall: false,
        };
        app.pick_sim(Sim::Xp12);
        app
    }

    fn pick_sim(&mut self, sim: Sim) {
        self.sim = sim;
        install::set_xp11(sim == Sim::Xp11);
        let found = Remembered::load().xplane.filter(|p| p.join("Aircraft").is_dir() && sim == Sim::Xp12).or_else(install::detect_xplane);
        self.xplane = found.map(|p| p.display().to_string()).unwrap_or_default();
        self.refresh();
    }

    fn xplane_dir(&self) -> Option<PathBuf> {
        let p = PathBuf::from(self.xplane.trim());
        p.join("Aircraft").is_dir().then_some(p)
    }

    fn refresh(&mut self) {
        let (tx, rx) = channel();
        let xplane = self.xplane_dir();
        let xp11 = self.sim == Sim::Xp11;
        std::thread::spawn(move || {
            install::set_xp11(xp11);
            let installed = xplane.as_deref().and_then(install::installed_version);
            let textures = xplane.as_deref().and_then(install::installed_textures);
            let latest = install::latest_release(DEFAULT_REPO).map(|r| r.version);
            let _ = tx.send(Status { installed, textures, latest });
        });
        self.status_rx = Some(rx);
        self.liveries = None;
    }

    fn start(&mut self, job: Job, work: impl FnOnce(Ctx) + Send + 'static) {
        let (tx, rx) = channel();
        let xp11 = self.sim == Sim::Xp11;
        std::thread::spawn(move || {
            install::set_xp11(xp11);
            work(Ctx { json: false, sink: Some(tx) });
        });
        self.job = Some((job, rx));
        self.progress = 0.0;
        self.log.clear();
    }

    fn install(&mut self) {
        let Some(xplane) = self.xplane_dir() else { return };
        let answers = Answers {
            xplane,
            msfs_package: install::detect_fbw_package(),
            livery: None,
            sasl: None,
            sound_pack: install::detect_sound_pack(),
            converter: None,
            repo: DEFAULT_REPO.to_owned(),
            cockpit_cap: None,
            textures: (self.sim == Sim::Xp12).then_some(self.textures),
            clean: false,
            xplane12: None,
            sounds: Some(self.sounds),
            sounds_apply: true,
        };
        self.line = "Starting...".to_owned();
        self.start(Job::Install, move |ctx| {
            install::run(answers, &ctx);
        });
    }

    fn uninstall(&mut self) {
        let Some(xplane) = self.xplane_dir() else { return };
        self.start(Job::Uninstall, move |ctx| {
            let r = install::uninstall(&xplane, &ctx);
            ctx.send(Msg::Done(r));
        });
    }

    fn livery(&mut self, id: String, edition: Option<String>, folder: Option<String>) {
        let Some(xplane) = self.xplane_dir() else { return };
        self.start(Job::Livery, move |ctx| {
            let r = match (edition, folder) {
                (Some(e), _) => liveries::install(&xplane, DEFAULT_REPO, &id, &e, &ctx),
                (None, Some(f)) => liveries::remove(&xplane, &f),
                _ => Err("nothing to do".to_owned()),
            };
            ctx.send(Msg::Done(r));
        });
    }

    fn load_liveries(&mut self) {
        let (tx, rx) = channel();
        std::thread::spawn(move || {
            let _ = tx.send(liveries::available(DEFAULT_REPO));
        });
        self.liveries_rx = Some(rx);
    }

    fn poll(&mut self, ctx: &egui::Context) {
        if let Some(rx) = &self.status_rx {
            if let Ok(s) = rx.try_recv() {
                if let Some(t) = s.textures {
                    self.textures = t;
                }
                self.status = Some(s);
                self.status_rx = None;
            }
        }
        if let Some(rx) = &self.liveries_rx {
            if let Ok(r) = rx.try_recv() {
                let dir = self.xplane_dir().map(|x| liveries::liveries_dir(&x));
                self.liveries = Some(r.map(|mut list| {
                    if let Some(d) = &dir {
                        liveries::mark_installed(&mut list, d);
                    }
                    list.into_iter()
                        .map(|livery| {
                            let edition = livery.editions.keys().next().cloned().unwrap_or_default();
                            LiveryRow { livery, edition }
                        })
                        .collect()
                }));
                self.liveries_rx = None;
            }
        }
        let mut finished = None;
        if let Some((job, rx)) = &self.job {
            for m in rx.try_iter() {
                match m {
                    Msg::Status(s) => self.line = s,
                    Msg::Log(s) => self.log.push(s),
                    Msg::Progress(p) => self.progress = p.clamp(0.0, 1.0) as f32,
                    Msg::Done(r) => {
                        self.line = match &r {
                            Ok(s) => s.clone(),
                            Err(e) => format!("Failed: {e}"),
                        };
                        self.log.push(self.line.clone());
                        finished = Some(matches!(job, Job::Livery));
                    }
                }
            }
        }
        if let Some(livery_job) = finished {
            self.job = None;
            self.progress = 1.0;
            self.refresh();
            if livery_job {
                self.load_liveries();
            }
        }
        if self.job.is_some() || self.status_rx.is_some() || self.liveries_rx.is_some() {
            ctx.request_repaint_after(std::time::Duration::from_millis(100));
        }
    }
}

fn choice<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str)]) {
    for (v, label) in options {
        ui.selectable_value(value, *v, *label);
    }
}

fn row(ui: &mut egui::Ui, label: &str, enabled: bool, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.add_sized([78.0, 20.0], egui::Label::new(egui::RichText::new(label).strong()));
        ui.add_enabled_ui(enabled, add);
    });
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        self.poll(ctx);
        let busy = self.job.is_some();
        let xp12 = self.sim == Sim::Xp12;

        egui::CentralPanel::default_margins().show(root, |ui| {
            ui.horizontal(|ui| {
                ui.heading("A380 for X-Plane");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.weak(format!("Installer {VERSION}")));
            });
            ui.horizontal(|ui| match &self.status {
                None => {
                    ui.spinner();
                    ui.label("Checking for updates...");
                }
                Some(s) => {
                    let installed = s.installed.clone().unwrap_or_else(|| "not installed".to_owned());
                    match &s.latest {
                        Ok(l) => ui.label(format!("Installed {installed} · Latest {l}")),
                        Err(e) => ui.colored_label(egui::Color32::DARK_RED, format!("Installed {installed} · {e}")),
                    };
                }
            });
            ui.separator();

            ui.add_enabled_ui(!busy, |ui| {
                row(ui, "Simulator", true, |ui| {
                    let mut sim = self.sim;
                    choice(ui, &mut sim, &[(Sim::Xp12, "X-Plane 12"), (Sim::Xp11, "X-Plane 11")]);
                    if sim != self.sim {
                        self.pick_sim(sim);
                    }
                });
                row(ui, "X-Plane", true, |ui| {
                    let edit = ui.add(egui::TextEdit::singleline(&mut self.xplane).desired_width(330.0));
                    if ui.button("Browse...").clicked() {
                        if let Some(p) = rfd::FileDialog::new().set_title("Your X-Plane folder").pick_folder() {
                            self.xplane = p.display().to_string();
                            self.refresh();
                        }
                    }
                    if edit.lost_focus() {
                        self.refresh();
                    }
                });
                if !self.xplane.is_empty() && self.xplane_dir().is_none() {
                    ui.colored_label(egui::Color32::DARK_RED, "That folder has no Aircraft folder; pick your X-Plane folder.");
                }
                ui.add_space(6.0);
                row(ui, "Textures", xp12, |ui| choice(ui, &mut self.textures, &TEXTURES));
                row(ui, "Normals", false, |ui| choice(ui, &mut self.normals, &NORMALS));
                row(ui, "Cockpit", false, |ui| choice(ui, &mut self.cockpit, &[(Detail::Full, "Full"), (Detail::Decimated, "Decimated")]));
                row(ui, "Cabin", false, |ui| choice(ui, &mut self.cabin, &[(Detail::Full, "Full"), (Detail::Decimated, "Decimated")]));
                row(ui, "Sounds", true, |ui| choice(ui, &mut self.sounds, &[(Sounds::Ftsim, "FTSiM+"), (Sounds::Fbw, "FlyByWire")]));
                ui.weak("Normals, cockpit and cabin choices arrive with the next release.");
            });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let ok = !busy && self.xplane_dir().is_some();
                if ui.add_enabled(ok, egui::Button::new("Liveries...")).clicked() {
                    self.liveries_open = true;
                    if self.liveries.is_none() && self.liveries_rx.is_none() {
                        self.load_liveries();
                    }
                }
                if ui.add_enabled(ok && self.status.as_ref().is_some_and(|s| s.installed.is_some()), egui::Button::new("Uninstall")).clicked() {
                    self.confirm_uninstall = true;
                }
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if self.status.as_ref().is_some_and(|s| s.installed.is_some()) { "Update" } else { "Install" };
                    if ui.add_enabled(ok, egui::Button::new(egui::RichText::new(label).strong()).min_size([110.0, 26.0].into())).clicked() {
                        self.install();
                    }
                });
            });

            ui.add_space(6.0);
            ui.add(egui::ProgressBar::new(self.progress).show_percentage());
            ui.label(&self.line);
            egui::ScrollArea::vertical().max_height(110.0).stick_to_bottom(true).show(ui, |ui| {
                for l in &self.log {
                    ui.monospace(l);
                }
            });
        });

        if self.confirm_uninstall {
            egui::Window::new("Uninstall?").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label("This removes the A380 from this X-Plane folder.");
                ui.horizontal(|ui| {
                    if ui.button("Uninstall").clicked() {
                        self.confirm_uninstall = false;
                        self.uninstall();
                    }
                    if ui.button("Cancel").clicked() {
                        self.confirm_uninstall = false;
                    }
                });
            });
        }

        if self.liveries_open {
            let mut open = true;
            let mut action = None;
            egui::Window::new("Liveries").open(&mut open).default_size([520.0, 460.0]).show(ctx, |ui| match &mut self.liveries {
                None => {
                    ui.spinner();
                }
                Some(Err(e)) => {
                    ui.colored_label(egui::Color32::DARK_RED, e.as_str());
                }
                Some(Ok(rows)) => {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for r in rows.iter_mut() {
                            ui.horizontal(|ui| {
                                if let Some(url) = &r.livery.preview_url {
                                    ui.add(egui::Image::new(url.as_str()).fit_to_exact_size([96.0, 54.0].into()).corner_radius(3.0));
                                }
                                ui.vertical(|ui| {
                                    ui.strong(format!("{} {}", r.livery.airline, r.livery.name));
                                    ui.weak(format!("{} · {}", r.livery.model, r.livery.engines));
                                    ui.horizontal(|ui| {
                                        for (name, e) in &r.livery.editions {
                                            let label = if e.installed { format!("{name} ✔") } else { name.clone() };
                                            ui.selectable_value(&mut r.edition, name.clone(), label);
                                        }
                                        let chosen = r.livery.editions.get(&r.edition);
                                        let installed = chosen.is_some_and(|e| e.installed);
                                        if installed {
                                            if ui.add_enabled(!busy, egui::Button::new("Remove")).clicked() {
                                                action = Some((r.livery.id.clone(), None, chosen.map(|e| e.folder.clone())));
                                            }
                                        } else if ui.add_enabled(!busy, egui::Button::new("Install")).clicked() {
                                            action = Some((r.livery.id.clone(), Some(r.edition.clone()), None));
                                        }
                                    });
                                });
                            });
                            ui.separator();
                        }
                    });
                }
            });
            self.liveries_open = open;
            if let Some((id, edition, folder)) = action {
                self.livery(id, edition, folder);
            }
        }
    }
}

fn main() -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../icon.png")).ok();
    let mut viewport = egui::ViewportBuilder::default().with_inner_size([560.0, 560.0]).with_resizable(false).with_title("A380 for X-Plane");
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    eframe::run_native("A380 for X-Plane", eframe::NativeOptions { viewport, ..Default::default() }, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
