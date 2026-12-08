use std::path::PathBuf;
use std::sync::mpsc::{channel, Receiver};

use a380x_xp_engine::install::{self, Answers, Build, Ctx, Msg, Remembered, Sounds};
use a380x_xp_engine::liveries::{self, Livery};
use a380x_xp_engine::DEFAULT_REPO;
use eframe::egui;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const TEXTURES: [(u32, &str); 4] = [(1024, "1K"), (2048, "2K"), (4096, "4K"), (8192, "8K")];
const NORMALS: [(u32, &str); 2] = [(1024, "1K"), (4096, "4K")];

#[derive(Clone, Copy, PartialEq)]
enum Sim {
    Xp12,
    Xp11,
    /// X-Plane 12 on the dev channel: test builds, published as their own release chain.
    Xp12Dev,
    /// X-Plane 12 on the experimental channel: a change that needs flying, its own chain again.
    Xp12Exp,
}

impl Sim {
    fn channel(self) -> install::Channel {
        match self {
            Sim::Xp12Dev => install::Channel::Dev,
            Sim::Xp12Exp => install::Channel::Experimental,
            _ => install::Channel::Stable,
        }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Detail {
    Full,
    Decimated,
}

struct Status {
    installed: Option<String>,
    textures: Option<u32>,
    build: Option<Build>,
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
    confirm_reinstall: bool,
}

impl App {
    fn new(cc: &eframe::CreationContext) -> Self {
        egui_extras::install_image_loaders(&cc.egui_ctx);
        classic_style(&cc.egui_ctx);
        let mut app = App {
            sim: Sim::Xp12,
            xplane: String::new(),
            textures: install::FULL_TEXTURES,
            normals: 4096,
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
            confirm_reinstall: false,
        };
        app.pick_sim(Sim::Xp12);
        app
    }

    fn pick_sim(&mut self, sim: Sim) {
        self.sim = sim;
        install::set_xp11(sim == Sim::Xp11);
        install::set_channel(sim.channel());
        let found = Remembered::load().xplane.filter(|p| p.join("Aircraft").is_dir() && sim != Sim::Xp11).or_else(install::detect_xplane);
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
        let channel = self.sim.channel();
        std::thread::spawn(move || {
            install::set_xp11(xp11);
            install::set_channel(channel);
            let installed = xplane.as_deref().and_then(install::installed_version);
            let textures = xplane.as_deref().and_then(install::installed_textures);
            let build = xplane.as_deref().and_then(install::installed_build);
            let latest = install::latest_release(DEFAULT_REPO).map(|r| r.version);
            let _ = tx.send(Status { installed, textures, build, latest });
        });
        self.status_rx = Some(rx);
        self.liveries = None;
    }

    fn start(&mut self, job: Job, work: impl FnOnce(Ctx) + Send + 'static) {
        let (tx, rx) = channel();
        let xp11 = self.sim == Sim::Xp11;
        let channel = self.sim.channel();
        std::thread::spawn(move || {
            install::set_xp11(xp11);
            install::set_channel(channel);
            work(Ctx { json: false, sink: Some(tx) });
        });
        self.job = Some((job, rx));
        self.progress = 0.0;
        self.log.clear();
    }

    fn install(&mut self, clean: bool) {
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
            textures: (self.sim != Sim::Xp11).then_some(self.textures),
            clean,
            xplane12: None,
            sounds: Some(self.sounds),
            sounds_apply: true,
            build: (self.sim != Sim::Xp11).then(|| Build { normals: self.normals, cockpit_full: self.cockpit == Detail::Full, cabin_full: self.cabin == Detail::Full }),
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
                if let Some(b) = s.build {
                    self.normals = if b.normals == 1024 { 1024 } else { 4096 };
                    self.cockpit = if b.cockpit_full { Detail::Full } else { Detail::Decimated };
                    self.cabin = if b.cabin_full { Detail::Full } else { Detail::Decimated };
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

fn classic_style(ctx: &egui::Context) {
    let mut fonts = egui::FontDefinitions::default();
    for (name, path) in [("segoe", "C:/Windows/Fonts/segoeui.ttf"), ("segoe-bold", "C:/Windows/Fonts/segoeuib.ttf")] {
        if let Ok(bytes) = std::fs::read(path) {
            fonts.font_data.insert(name.to_owned(), egui::FontData::from_owned(bytes).into());
        }
    }
    if fonts.font_data.contains_key("segoe") {
        fonts.families.get_mut(&egui::FontFamily::Proportional).unwrap().insert(0, "segoe".to_owned());
    }
    let bold_family = if fonts.font_data.contains_key("segoe-bold") {
        vec!["segoe-bold".to_owned(), "segoe".to_owned()]
    } else {
        fonts.families[&egui::FontFamily::Proportional].clone()
    };
    fonts.families.insert(egui::FontFamily::Name("bold".into()), bold_family);
    ctx.set_fonts(fonts);

    let face = egui::Color32::from_gray(240);
    let button = egui::Color32::from_gray(225);
    let border = egui::Color32::from_gray(173);
    let text = egui::Color32::from_gray(0);
    let mut v = egui::Visuals::light();
    v.panel_fill = face;
    v.window_fill = face;
    v.extreme_bg_color = egui::Color32::WHITE;
    v.faint_bg_color = egui::Color32::WHITE;
    v.override_text_color = Some(text);
    v.selection.bg_fill = egui::Color32::from_gray(200);
    v.selection.stroke = egui::Stroke::new(1.0, text);
    v.window_corner_radius = egui::CornerRadius::ZERO;
    v.menu_corner_radius = egui::CornerRadius::ZERO;
    v.window_stroke = egui::Stroke::new(1.0, border);
    v.window_shadow = egui::epaint::Shadow::NONE;
    v.popup_shadow = egui::epaint::Shadow::NONE;
    for (w, fill, stroke) in [
        (&mut v.widgets.inactive, button, border),
        (&mut v.widgets.hovered, egui::Color32::from_gray(232), egui::Color32::from_gray(90)),
        (&mut v.widgets.active, egui::Color32::from_gray(204), egui::Color32::from_gray(60)),
        (&mut v.widgets.open, button, border),
    ] {
        w.bg_fill = fill;
        w.weak_bg_fill = fill;
        w.bg_stroke = egui::Stroke::new(1.0, stroke);
        w.fg_stroke = egui::Stroke::new(1.0, text);
        w.corner_radius = egui::CornerRadius::ZERO;
        w.expansion = 0.0;
    }
    v.widgets.noninteractive.bg_stroke = egui::Stroke::new(1.0, border);
    v.widgets.noninteractive.fg_stroke = egui::Stroke::new(1.0, text);
    v.widgets.noninteractive.corner_radius = egui::CornerRadius::ZERO;
    ctx.set_visuals_of(egui::Theme::Light, v);
    ctx.set_theme(egui::Theme::Light);
    ctx.style_mut_of(egui::Theme::Light, |s| {
        s.spacing.button_padding = egui::vec2(14.0, 5.0);
        s.spacing.item_spacing = egui::vec2(8.0, 7.0);
        s.spacing.interact_size.y = 28.0;
        s.text_styles.insert(egui::TextStyle::Body, egui::FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Button, egui::FontId::proportional(15.0));
        s.text_styles.insert(egui::TextStyle::Monospace, egui::FontId::proportional(13.5));
        s.text_styles.insert(egui::TextStyle::Heading, egui::FontId::new(30.0, egui::FontFamily::Name("bold".into())));
    });
}

fn bold(text: &str, size: f32) -> egui::RichText {
    egui::RichText::new(text).font(egui::FontId::new(size, egui::FontFamily::Name("bold".into())))
}

fn choice<T: PartialEq + Copy>(ui: &mut egui::Ui, value: &mut T, options: &[(T, &str)]) {
    let current = options.iter().find(|(v, _)| v == value).map_or("", |(_, l)| *l);
    egui::ComboBox::from_id_salt(options.as_ptr()).selected_text(current).width(180.0).show_ui(ui, |ui| {
        for (v, label) in options {
            ui.selectable_value(value, *v, *label);
        }
    });
}

fn row(ui: &mut egui::Ui, label: &str, enabled: bool, add: impl FnOnce(&mut egui::Ui)) {
    ui.horizontal(|ui| {
        ui.add_sized([86.0, 22.0], egui::Label::new(label));
        ui.add_enabled_ui(enabled, add);
    });
}

fn big_button(ui: &mut egui::Ui, enabled: bool, text: &str, width: f32) -> bool {
    ui.add_enabled(enabled, egui::Button::new(text).min_size(egui::vec2(width, 34.0))).clicked()
}

fn boxed(ui: &mut egui::Ui, height: f32, add: impl FnOnce(&mut egui::Ui)) {
    egui::Frame::new().fill(egui::Color32::WHITE).stroke(egui::Stroke::new(1.0, egui::Color32::from_gray(130))).inner_margin(6.0).show(ui, |ui| {
        ui.set_min_height(height);
        ui.set_width(ui.available_width());
        egui::ScrollArea::vertical().max_height(height).stick_to_bottom(true).auto_shrink([false, false]).show(ui, add);
    });
}

impl eframe::App for App {
    fn ui(&mut self, root: &mut egui::Ui, _frame: &mut eframe::Frame) {
        let ctx = &root.ctx().clone();
        self.poll(ctx);
        let busy = self.job.is_some();
        let xp12 = self.sim != Sim::Xp11;
        let installed = self.status.as_ref().and_then(|s| s.installed.clone());

        egui::CentralPanel::default_margins().show(root, |ui| {
            ui.horizontal(|ui| {
                ui.heading("A380 for X-Plane");
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| ui.label(format!("Version {VERSION}")));
            });
            ui.label("Installs and updates the A380 for X-Plane 12 and X-Plane 11.");
            ui.add_space(6.0);

            ui.horizontal(|ui| {
                let text = match &self.status {
                    None => "Checking for updates...".to_owned(),
                    Some(s) => match (&s.installed, &s.latest) {
                        (Some(i), Ok(l)) if i == l => format!("Up to date ({i})"),
                        (Some(i), Ok(l)) => format!("Update available ({i} \u{2192} {l})"),
                        (None, Ok(l)) => format!("Not installed \u{00b7} latest {l}"),
                        (_, Err(e)) => format!("Could not check for updates: {e}"),
                    },
                };
                ui.label(bold(&text, 19.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    let label = if installed.is_some() { "Update" } else { "Install" };
                    if big_button(ui, !busy && self.xplane_dir().is_some(), label, 200.0) {
                        self.install(false);
                    }
                });
            });
            ui.add_space(8.0);

            ui.label(bold("Simulator", 16.0));
            ui.add_enabled_ui(!busy, |ui| {
                row(ui, "Version", true, |ui| {
                    let mut sim = self.sim;
                    choice(ui, &mut sim, &[(Sim::Xp12, "X-Plane 12"), (Sim::Xp11, "X-Plane 11"), (Sim::Xp12Dev, "X-Plane 12 (dev build)"), (Sim::Xp12Exp, "X-Plane 12 (experimental)")]);
                    if sim != self.sim {
                        self.pick_sim(sim);
                    }
                });
                row(ui, "Folder", true, |ui| {
                    let edit = ui.add(egui::TextEdit::singleline(&mut self.xplane).desired_width(360.0));
                    if ui.button("Change...").clicked() {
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
                    ui.label("That folder has no Aircraft folder; pick your X-Plane folder.");
                }

                ui.add_space(6.0);
                ui.label(bold("Aircraft", 16.0));
                row(ui, "Textures", xp12, |ui| choice(ui, &mut self.textures, &TEXTURES));
                row(ui, "Normals", xp12, |ui| choice(ui, &mut self.normals, &NORMALS));
                row(ui, "Cockpit", xp12, |ui| choice(ui, &mut self.cockpit, &[(Detail::Full, "Full"), (Detail::Decimated, "Decimated")]));
                row(ui, "Cabin", xp12, |ui| choice(ui, &mut self.cabin, &[(Detail::Full, "Full"), (Detail::Decimated, "Decimated")]));
                row(ui, "Sounds", true, |ui| choice(ui, &mut self.sounds, &[(Sounds::Ftsim, "FTSiM+"), (Sounds::Fbw, "FlyByWire")]));
                ui.label("Full adds FlyByWire's whole cockpit and cabin detail; Decimated is lighter on older computers.");
            });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                let ok = !busy && self.xplane_dir().is_some();
                let w = (ui.available_width() - 24.0) / 4.0;
                if big_button(ui, ok, "Liveries...", w) {
                    self.liveries_open = true;
                    if self.liveries.is_none() && self.liveries_rx.is_none() {
                        self.load_liveries();
                    }
                }
                if big_button(ui, ok, "Reinstall", w) {
                    self.confirm_reinstall = true;
                }
                if big_button(ui, ok && installed.is_some(), "Uninstall", w) {
                    self.confirm_uninstall = true;
                }
                if big_button(ui, !busy, "Refresh", w) {
                    self.refresh();
                }
            });

            ui.add_space(8.0);
            ui.horizontal(|ui| {
                ui.label(bold("Activity", 16.0));
                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if busy {
                        ui.label(format!("{:.0}%", self.progress * 100.0));
                    }
                    ui.label(&self.line);
                });
            });
            if busy {
                ui.add(egui::ProgressBar::new(self.progress).fill(egui::Color32::from_gray(120)).corner_radius(0.0).desired_height(10.0));
            }
            let h = (ui.available_height() - 20.0).max(80.0);
            boxed(ui, h, |ui| {
                for l in &self.log {
                    ui.monospace(l);
                }
            });
        });

        if self.confirm_uninstall {
            egui::Window::new("Uninstall").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label("Remove the A380 from this X-Plane folder?");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if big_button(ui, true, "Uninstall", 110.0) {
                        self.confirm_uninstall = false;
                        self.uninstall();
                    }
                    if big_button(ui, true, "Cancel", 110.0) {
                        self.confirm_uninstall = false;
                    }
                });
            });
        }

        if self.confirm_reinstall {
            egui::Window::new("Reinstall").collapsible(false).resizable(false).anchor(egui::Align2::CENTER_CENTER, [0.0, 0.0]).show(ctx, |ui| {
                ui.label("Remove the installed A380 and install it again from scratch?");
                ui.label("The whole aircraft is downloaded again. Liveries and your settings are removed with it.");
                ui.add_space(6.0);
                ui.horizontal(|ui| {
                    if big_button(ui, true, "Reinstall", 110.0) {
                        self.confirm_reinstall = false;
                        self.install(true);
                    }
                    if big_button(ui, true, "Cancel", 110.0) {
                        self.confirm_reinstall = false;
                    }
                });
            });
        }

        if self.liveries_open {
            let mut open = true;
            let mut action = None;
            egui::Window::new("Liveries").open(&mut open).collapsible(false).default_size([560.0, 480.0]).show(ctx, |ui| match &mut self.liveries {
                None => {
                    ui.label("Loading the livery list...");
                }
                Some(Err(e)) => {
                    ui.label(e.as_str());
                }
                Some(Ok(rows)) => {
                    egui::ScrollArea::vertical().show(ui, |ui| {
                        for r in rows.iter_mut() {
                            ui.horizontal(|ui| {
                                if let Some(url) = &r.livery.preview_url {
                                    ui.add(egui::Image::new(url.as_str()).fit_to_exact_size([112.0, 63.0].into()));
                                }
                                ui.vertical(|ui| {
                                    ui.label(bold(&format!("{} {}", r.livery.airline, r.livery.name), 15.0));
                                    ui.label(format!("{} \u{00b7} {}", r.livery.model, r.livery.engines));
                                    ui.horizontal(|ui| {
                                        for (name, e) in &r.livery.editions {
                                            let label = if e.installed { format!("{name} (installed)") } else { name.clone() };
                                            ui.selectable_value(&mut r.edition, name.clone(), label);
                                        }
                                        let chosen = r.livery.editions.get(&r.edition);
                                        if chosen.is_some_and(|e| e.installed) {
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

pub fn run() -> eframe::Result {
    let icon = eframe::icon_data::from_png_bytes(include_bytes!("../assets/icon.png")).ok();
    let mut viewport = egui::ViewportBuilder::default().with_inner_size([640.0, 690.0]).with_resizable(false).with_title("A380 for X-Plane");
    if let Some(icon) = icon {
        viewport = viewport.with_icon(icon);
    }
    eframe::run_native("A380 for X-Plane", eframe::NativeOptions { viewport, ..Default::default() }, Box::new(|cc| Ok(Box::new(App::new(cc)))))
}
