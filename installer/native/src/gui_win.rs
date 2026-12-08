//! The Windows installer window: native Windows controls, laid out like AMDB Bridge.

use std::cell::RefCell;
use std::collections::HashMap;
use std::io::Read;
use std::path::PathBuf;
use std::rc::Rc;
use std::sync::mpsc::{channel, Receiver, Sender};

use a380x_xp_engine::install::{self, Answers, Build, Ctx, Msg, Remembered, Sounds};
use a380x_xp_engine::liveries::{self, Livery};
use a380x_xp_engine::DEFAULT_REPO;
use native_windows_gui as nwg;

const VERSION: &str = env!("CARGO_PKG_VERSION");
const TITLE: &str = "A380 for X-Plane";
const TEXTURES: [(u32, &str); 4] = [(1024, "1K"), (2048, "2K"), (4096, "4K"), (8192, "8K")];
const NORMALS: [(u32, &str); 2] = [(1024, "1K"), (4096, "4K")];
const DETAIL: [&str; 2] = ["Full", "Decimated"];
const SOUNDS: [(Sounds, &str); 2] = [(Sounds::Ftsim, "FTSiM+"), (Sounds::Fbw, "FlyByWire")];

struct Status {
    installed: Option<String>,
    textures: Option<u32>,
    build: Option<Build>,
    latest: Result<String, String>,
}

enum Event {
    Status(Status),
    Job(Msg),
    Liveries(Result<Vec<Livery>, String>),
    Preview(String, Result<Vec<u8>, String>),
    SelfUpdate(Result<(String, PathBuf), String>),
}

#[derive(Default)]
struct Ui {
    window: nwg::Window,
    icon: nwg::Icon,
    font_title: nwg::Font,
    font_status: nwg::Font,
    font_header: nwg::Font,
    font_small: nwg::Font,
    title: nwg::Label,
    version: nwg::Label,
    subtitle: nwg::Label,
    status: nwg::Label,
    detail: nwg::Label,
    install: nwg::Button,
    sim_header: nwg::Label,
    sim_label: nwg::Label,
    sim: nwg::ComboBox<&'static str>,
    folder_label: nwg::Label,
    folder: nwg::TextInput,
    folder_change: nwg::Button,
    aircraft_header: nwg::Label,
    labels: [nwg::Label; 5],
    textures: nwg::ComboBox<&'static str>,
    normals: nwg::ComboBox<&'static str>,
    cockpit: nwg::ComboBox<&'static str>,
    cabin: nwg::ComboBox<&'static str>,
    sounds: nwg::ComboBox<&'static str>,
    note: nwg::Label,
    liveries: nwg::Button,
    reinstall: nwg::Button,
    uninstall: nwg::Button,
    refresh: nwg::Button,
    activity_header: nwg::Label,
    line: nwg::Label,
    progress: nwg::ProgressBar,
    log: nwg::TextBox,
    notice: nwg::Notice,
    folder_dialog: nwg::FileDialog,
    liv_window: nwg::Window,
    liv_list: nwg::ListView,
    liv_edition: nwg::ComboBox<&'static str>,
    liv_install: nwg::Button,
    liv_remove: nwg::Button,
    liv_close: nwg::Button,
    liv_note: nwg::Label,
    liv_preview: nwg::ImageFrame,
    liv_preview_note: nwg::Label,
}

#[derive(Default)]
struct State {
    status: Option<Status>,
    busy: bool,
    liveries: Vec<Livery>,
    previews: HashMap<String, Vec<u8>>,
    shown: Option<String>,
    bitmap: Option<nwg::Bitmap>,
}

struct App {
    ui: Ui,
    state: RefCell<State>,
    tx: Sender<Event>,
    rx: Receiver<Event>,
    handlers: RefCell<Vec<nwg::EventHandler>>,
}

fn label(parent: &nwg::Window, text: &str, font: Option<&nwg::Font>, pos: (i32, i32), size: (i32, i32), out: &mut nwg::Label) -> Result<(), nwg::NwgError> {
    nwg::Label::builder().parent(parent).text(text).font(font).position(pos).size(size).build(out)
}

fn combo(parent: &nwg::Window, items: Vec<&'static str>, selected: usize, pos: (i32, i32), out: &mut nwg::ComboBox<&'static str>) -> Result<(), nwg::NwgError> {
    nwg::ComboBox::builder().parent(parent).collection(items).selected_index(Some(selected)).position(pos).size((200, 26)).build(out)
}

fn button(parent: &nwg::Window, text: &str, pos: (i32, i32), size: (i32, i32), out: &mut nwg::Button) -> Result<(), nwg::NwgError> {
    nwg::Button::builder().parent(parent).text(text).position(pos).size(size).build(out)
}

impl App {
    fn build() -> Result<Rc<App>, nwg::NwgError> {
        let mut ui = Ui::default();
        let res = nwg::EmbedResource::load(None)?;
        ui.icon = res.icon(1, None).unwrap_or_default();
        nwg::Font::builder().family("Segoe UI Semibold").size(32).build(&mut ui.font_title)?;
        nwg::Font::builder().family("Segoe UI Semibold").size(24).build(&mut ui.font_status)?;
        nwg::Font::builder().family("Segoe UI Semibold").size(18).build(&mut ui.font_header)?;
        nwg::Font::builder().family("Segoe UI").size(15).build(&mut ui.font_small)?;

        nwg::Window::builder()
            .flags(nwg::WindowFlags::WINDOW | nwg::WindowFlags::MINIMIZE_BOX | nwg::WindowFlags::VISIBLE)
            .size((640, 720))
            .center(true)
            .title(TITLE)
            .icon(Some(&ui.icon))
            .build(&mut ui.window)?;
        let w = &ui.window;

        label(w, TITLE, Some(&ui.font_title), (20, 10), (420, 36), &mut ui.title)?;
        nwg::Label::builder().parent(w).text(&format!("Version {VERSION}")).h_align(nwg::HTextAlign::Right).position((460, 20)).size((160, 20)).build(&mut ui.version)?;
        label(w, "Installs and updates the A380 for X-Plane 12 and X-Plane 11.", None, (20, 46), (600, 20), &mut ui.subtitle)?;
        label(w, "Checking for updates…", Some(&ui.font_status), (20, 80), (440, 30), &mut ui.status)?;
        nwg::Button::builder().parent(w).text("Install").font(Some(&ui.font_header)).position((480, 76)).size((140, 38)).build(&mut ui.install)?;
        label(w, "", None, (20, 116), (600, 20), &mut ui.detail)?;

        label(w, "Simulator", Some(&ui.font_header), (20, 150), (300, 22), &mut ui.sim_header)?;
        label(w, "Version", None, (20, 183), (90, 22), &mut ui.sim_label)?;
        combo(w, vec!["X-Plane 12", "X-Plane 11", "X-Plane 12 (dev build)", "X-Plane 12 (experimental)"], 0, (110, 180), &mut ui.sim)?;
        label(w, "Folder", None, (20, 218), (90, 22), &mut ui.folder_label)?;
        nwg::TextInput::builder().parent(w).position((110, 215)).size((404, 25)).build(&mut ui.folder)?;
        button(w, "Change…", (522, 213), (98, 29), &mut ui.folder_change)?;

        label(w, "Aircraft", Some(&ui.font_header), (20, 258), (300, 22), &mut ui.aircraft_header)?;
        for (i, text) in ["Textures", "Normal maps", "Cockpit", "Cabin", "Sounds"].into_iter().enumerate() {
            label(w, text, None, (20, 291 + i as i32 * 34), (90, 22), &mut ui.labels[i])?;
        }
        combo(w, TEXTURES.iter().map(|t| t.1).collect(), 2, (110, 288), &mut ui.textures)?;
        combo(w, NORMALS.iter().map(|n| n.1).collect(), 1, (110, 322), &mut ui.normals)?;
        combo(w, DETAIL.to_vec(), 0, (110, 356), &mut ui.cockpit)?;
        combo(w, DETAIL.to_vec(), 0, (110, 390), &mut ui.cabin)?;
        combo(w, SOUNDS.iter().map(|s| s.1).collect(), 0, (110, 424), &mut ui.sounds)?;
        label(w, "Full adds FlyByWire's whole cockpit and cabin detail; Decimated is lighter on older computers.", None, (20, 460), (600, 20), &mut ui.note)?;

        button(w, "Liveries…", (20, 492), (144, 30), &mut ui.liveries)?;
        button(w, "Reinstall", (172, 492), (144, 30), &mut ui.reinstall)?;
        button(w, "Uninstall", (324, 492), (144, 30), &mut ui.uninstall)?;
        button(w, "Refresh", (476, 492), (144, 30), &mut ui.refresh)?;

        label(w, "Activity", Some(&ui.font_header), (20, 538), (100, 22), &mut ui.activity_header)?;
        nwg::Label::builder().parent(w).text("Ready").h_align(nwg::HTextAlign::Right).position((130, 540)).size((490, 20)).build(&mut ui.line)?;
        nwg::ProgressBar::builder().parent(w).range(0..1000).position((20, 566)).size((600, 14)).build(&mut ui.progress)?;
        nwg::TextBox::builder()
            .parent(w)
            .readonly(true)
            .flags(nwg::TextBoxFlags::VISIBLE | nwg::TextBoxFlags::VSCROLL | nwg::TextBoxFlags::AUTOVSCROLL | nwg::TextBoxFlags::TAB_STOP)
            .font(Some(&ui.font_small))
            .position((20, 588))
            .size((600, 116))
            .build(&mut ui.log)?;

        nwg::Notice::builder().parent(w).build(&mut ui.notice)?;
        nwg::FileDialog::builder().title("Your X-Plane folder").action(nwg::FileDialogAction::OpenDirectory).build(&mut ui.folder_dialog)?;

        nwg::Window::builder()
            .flags(nwg::WindowFlags::WINDOW)
            .size((980, 520))
            .center(true)
            .title("Liveries")
            .icon(Some(&ui.icon))
            .build(&mut ui.liv_window)?;
        let lw = &ui.liv_window;
        nwg::ListView::builder()
            .parent(lw)
            .list_style(nwg::ListViewStyle::Detailed)
            .flags(nwg::ListViewFlags::VISIBLE | nwg::ListViewFlags::SINGLE_SELECTION | nwg::ListViewFlags::TAB_STOP)
            .ex_flags(nwg::ListViewExFlags::FULL_ROW_SELECT)
            .position((20, 20))
            .size((600, 400))
            .build(&mut ui.liv_list)?;
        for (i, (name, width)) in [("Livery", 230), ("Aircraft", 120), ("Engines", 110), ("Installed", 120)].into_iter().enumerate() {
            ui.liv_list.insert_column(nwg::InsertListViewColumn { index: Some(i as i32), fmt: None, width: Some(width), text: Some(name.to_string()) });
        }
        ui.liv_list.set_headers_enabled(true);
        nwg::ComboBox::builder().parent(lw).collection(vec!["2K", "4K"]).selected_index(Some(0)).position((20, 434)).size((90, 26)).build(&mut ui.liv_edition)?;
        nwg::Button::builder().parent(lw).text("Install").position((118, 432)).size((120, 30)).build(&mut ui.liv_install)?;
        nwg::Button::builder().parent(lw).text("Remove").position((246, 432)).size((120, 30)).build(&mut ui.liv_remove)?;
        nwg::Button::builder().parent(lw).text("Close").position((500, 432)).size((120, 30)).build(&mut ui.liv_close)?;
        nwg::Label::builder().parent(lw).text("Loading the livery list…").position((20, 474)).size((600, 20)).build(&mut ui.liv_note)?;
        nwg::ImageFrame::builder().parent(lw).position((640, 20)).size((320, 180)).background_color(Some([24, 26, 31])).build(&mut ui.liv_preview)?;
        nwg::Label::builder().parent(lw).text("Pick a livery to see it.").position((640, 210)).size((320, 40)).build(&mut ui.liv_preview_note)?;

        let (tx, rx) = channel();
        let app = Rc::new(App { ui, state: RefCell::new(State::default()), tx, rx, handlers: RefCell::new(Vec::new()) });
        app.bind();
        app.pick_sim();
        app.check_for_update();
        Ok(app)
    }

    fn bind(self: &Rc<Self>) {
        for window in [self.ui.window.handle, self.ui.liv_window.handle] {
            let weak = Rc::downgrade(self);
            let handler = nwg::full_bind_event_handler(&window, move |evt, data, handle| {
                if let Some(app) = weak.upgrade() {
                    app.on_event(evt, &data, handle);
                }
            });
            self.handlers.borrow_mut().push(handler);
        }
    }

    fn on_event(&self, evt: nwg::Event, data: &nwg::EventData, handle: nwg::ControlHandle) {
        use nwg::Event as E;
        let ui = &self.ui;
        match evt {
            E::OnWindowClose if handle == ui.liv_window.handle => {
                if let nwg::EventData::OnWindowClose(close) = data {
                    close.close(false);
                }
                ui.liv_window.set_visible(false);
            }
            E::OnWindowClose if handle == ui.window.handle => nwg::stop_thread_dispatch(),
            E::OnNotice if handle == ui.notice.handle => self.drain(),
            E::OnComboxBoxSelection if handle == ui.sim.handle => self.pick_sim(),
            E::OnTextInput if handle == ui.folder.handle => self.update_buttons(),
            E::OnListViewItemChanged | E::OnListViewClick if handle == ui.liv_list.handle => self.show_preview(),
            E::OnButtonClick => {
                if handle == ui.install.handle {
                    self.install(false);
                } else if handle == ui.folder_change.handle {
                    if ui.folder_dialog.run(Some(&ui.window)) {
                        if let Ok(p) = ui.folder_dialog.get_selected_item() {
                            ui.folder.set_text(&PathBuf::from(p).display().to_string());
                            self.refresh();
                        }
                    }
                } else if handle == ui.refresh.handle {
                    self.refresh();
                } else if handle == ui.reinstall.handle {
                    self.reinstall();
                } else if handle == ui.uninstall.handle {
                    self.uninstall();
                } else if handle == ui.liveries.handle {
                    ui.liv_window.set_visible(true);
                    self.load_liveries();
                } else if handle == ui.liv_close.handle {
                    ui.liv_window.set_visible(false);
                } else if handle == ui.liv_install.handle {
                    self.livery(true);
                } else if handle == ui.liv_remove.handle {
                    self.livery(false);
                }
            }
            _ => {}
        }
    }

    fn xplane_dir(&self) -> Option<PathBuf> {
        let p = PathBuf::from(self.ui.folder.text().trim());
        p.join("Aircraft").is_dir().then_some(p)
    }

    fn xp11(&self) -> bool {
        self.ui.sim.selection() == Some(1)
    }

    /// A test build is its own release chain, so the installed version decides whether a switch is a patch or a reinstall.
    fn channel(&self) -> install::Channel {
        match self.ui.sim.selection() {
            Some(2) => install::Channel::Dev,
            Some(3) => install::Channel::Experimental,
            _ => install::Channel::Stable,
        }
    }

    fn pick_sim(&self) {
        let xp11 = self.xp11();
        install::set_xp11(xp11);
        install::set_channel(self.channel());
        let found = Remembered::load().xplane.filter(|p| p.join("Aircraft").is_dir() && !xp11).or_else(install::detect_xplane);
        self.ui.folder.set_text(&found.map(|p| p.display().to_string()).unwrap_or_default());
        for c in [&self.ui.textures, &self.ui.normals, &self.ui.cockpit, &self.ui.cabin] {
            c.set_enabled(!xp11);
        }
        self.refresh();
    }

    fn refresh(&self) {
        self.state.borrow_mut().status = None;
        self.ui.status.set_text("Checking for updates…");
        self.ui.detail.set_text("");
        self.update_buttons();
        let xplane = self.xplane_dir();
        let xp11 = self.xp11();
        let channel = self.channel();
        let tx = self.tx.clone();
        let notice = self.ui.notice.sender();
        std::thread::spawn(move || {
            install::set_xp11(xp11);
            install::set_channel(channel);
            let installed = xplane.as_deref().and_then(install::installed_version);
            let textures = xplane.as_deref().and_then(install::installed_textures);
            let build = xplane.as_deref().and_then(install::installed_build);
            let latest = install::latest_release(DEFAULT_REPO).map(|r| r.version);
            let _ = tx.send(Event::Status(Status { installed, textures, build, latest }));
            notice.notice();
        });
    }

    fn start(&self, work: impl FnOnce(Ctx) + Send + 'static) {
        self.state.borrow_mut().busy = true;
        self.ui.progress.set_pos(0);
        self.ui.log.set_text("");
        self.update_buttons();
        let (job_tx, job_rx) = channel::<Msg>();
        let tx = self.tx.clone();
        let notice = self.ui.notice.sender();
        let xp11 = self.xp11();
        let channel = self.channel();
        std::thread::spawn(move || {
            let relay = std::thread::spawn(move || {
                for m in job_rx {
                    let done = matches!(m, Msg::Done(_));
                    let _ = tx.send(Event::Job(m));
                    notice.notice();
                    if done {
                        break;
                    }
                }
            });
            install::set_xp11(xp11);
            install::set_channel(channel);
            work(Ctx { json: false, sink: Some(job_tx) });
            let _ = relay.join();
        });
    }

    /// A full reinstall: everything installed is removed and the release is built from its base again.
    fn reinstall(&self) {
        if self.xplane_dir().is_none() {
            return;
        }
        let params = nwg::MessageParams {
            title: TITLE,
            content: "Remove the installed A380 and install it again from scratch?

The whole aircraft is downloaded again. Liveries and your settings are removed with it.",
            buttons: nwg::MessageButtons::YesNo,
            icons: nwg::MessageIcons::Question,
        };
        if nwg::modal_message(&self.ui.window, &params) != nwg::MessageChoice::Yes {
            return;
        }
        self.install(true);
    }

    fn install(&self, clean: bool) {
        let Some(xplane) = self.xplane_dir() else { return };
        let textures = TEXTURES[self.ui.textures.selection().unwrap_or(2)].0;
        let sounds = SOUNDS[self.ui.sounds.selection().unwrap_or(0)].0;
        let answers = Answers {
            xplane,
            msfs_package: install::detect_fbw_package(),
            livery: None,
            sasl: None,
            sound_pack: install::detect_sound_pack(),
            converter: None,
            repo: DEFAULT_REPO.to_owned(),
            cockpit_cap: None,
            textures: (!self.xp11()).then_some(textures),
            clean,
            xplane12: None,
            sounds: Some(sounds),
            sounds_apply: true,
            build: (!self.xp11()).then(|| Build {
                normals: NORMALS[self.ui.normals.selection().unwrap_or(1)].0,
                cockpit_full: self.ui.cockpit.selection() == Some(0),
                cabin_full: self.ui.cabin.selection() == Some(0),
            }),
        };
        self.ui.line.set_text("Starting…");
        self.start(move |ctx| {
            install::run(answers, &ctx);
        });
    }

    fn uninstall(&self) {
        let Some(xplane) = self.xplane_dir() else { return };
        let params = nwg::MessageParams { title: TITLE, content: "Remove the A380 from this X-Plane folder?", buttons: nwg::MessageButtons::YesNo, icons: nwg::MessageIcons::Question };
        if nwg::modal_message(&self.ui.window, &params) != nwg::MessageChoice::Yes {
            return;
        }
        self.start(move |ctx| {
            let r = install::uninstall(&xplane, &ctx);
            ctx.send(Msg::Done(r));
        });
    }

    fn load_liveries(&self) {
        self.ui.liv_note.set_text("Loading the livery list…");
        let tx = self.tx.clone();
        let notice = self.ui.notice.sender();
        std::thread::spawn(move || {
            let _ = tx.send(Event::Liveries(liveries::available(DEFAULT_REPO)));
            notice.notice();
        });
    }

    fn livery(&self, install: bool) {
        let Some(xplane) = self.xplane_dir() else { return };
        let Some(row) = self.ui.liv_list.selected_item() else {
            self.ui.liv_note.set_text("Pick a livery in the list first.");
            return;
        };
        let Some(l) = self.state.borrow().liveries.get(row).cloned() else { return };
        let edition = ["2K", "4K"][self.ui.liv_edition.selection().unwrap_or(0)].to_owned();
        let Some(e) = l.editions.get(&edition) else {
            self.ui.liv_note.set_text(&format!("{} has no {edition} version.", l.name));
            return;
        };
        let folder = e.folder.clone();
        self.ui.liv_note.set_text(if install { "Installing…" } else { "Removing…" });
        self.start(move |ctx| {
            let r = if install { liveries::install(&xplane, DEFAULT_REPO, &l.id, &edition, &ctx) } else { liveries::remove(&xplane, &folder) };
            ctx.send(Msg::Done(r));
        });
    }

    /// A newer installer on the latest release replaces this one and restarts it.
    fn check_for_update(&self) {
        let Ok(exe) = std::env::current_exe() else { return };
        let _ = std::fs::remove_file(a380x_xp_engine::self_update::old_copy(&exe));
        let tx = self.tx.clone();
        let sender = self.ui.notice.sender();
        std::thread::spawn(move || {
            let found = match a380x_xp_engine::self_update::available(DEFAULT_REPO, VERSION, "A380-for-X-Plane-Installer-windows-x64.exe") {
                Ok(Some(found)) => found,
                _ => return,
            };
            let r = a380x_xp_engine::self_update::install(&found.1, &exe).map(|p| (found.0, p));
            let _ = tx.send(Event::SelfUpdate(r));
            sender.notice();
        });
    }

    fn show_preview(&self) {
        let Some(row) = self.ui.liv_list.selected_item() else { return };
        let Some(l) = self.state.borrow().liveries.get(row).cloned() else { return };
        self.ui.liv_preview_note.set_text(&format!("{} {}
{} · {}", l.airline, l.name, l.model, l.engines));
        let Some(url) = l.preview_url.clone() else {
            self.ui.liv_preview.set_bitmap(None);
            self.ui.liv_preview_note.set_text(&format!("{} {}: no picture yet", l.airline, l.name));
            return;
        };
        if self.state.borrow().shown.as_deref() == Some(url.as_str()) {
            return;
        }
        self.state.borrow_mut().shown = Some(url.clone());
        let cached = self.state.borrow().previews.get(&url).cloned();
        if let Some(bytes) = cached {
            self.draw_preview(&bytes);
            return;
        }
        let tx = self.tx.clone();
        let sender = self.ui.notice.sender();
        std::thread::spawn(move || {
            let r = install::github_get(&url).and_then(|resp| {
                let mut bytes = Vec::new();
                resp.into_reader().take(16 << 20).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
                Ok(bytes)
            });
            let _ = tx.send(Event::Preview(url, r));
            sender.notice();
        });
    }

    fn draw_preview(&self, bytes: &[u8]) {
        let drawn = (|| -> Result<nwg::Bitmap, nwg::NwgError> {
            let decoder = nwg::ImageDecoder::new()?;
            let frame = decoder.from_stream(bytes)?.frame(0)?;
            let scale = nwg::scale_factor();
            let (w, h) = ((320.0 * scale) as u32, (180.0 * scale) as u32);
            decoder.resize_image(&frame, [w, h])?.as_bitmap()
        })();
        match drawn {
            Ok(bmp) => {
                self.ui.liv_preview.set_bitmap(Some(&bmp));
                self.state.borrow_mut().bitmap = Some(bmp);
            }
            Err(e) => self.ui.liv_preview_note.set_text(&format!("Could not show the picture: {e}")),
        }
    }

    fn fill_liveries(&self, list: Vec<Livery>) {
        let mut list = list;
        if let Some(x) = self.xplane_dir() {
            liveries::mark_installed(&mut list, &liveries::liveries_dir(&x));
        }
        let lv = &self.ui.liv_list;
        lv.set_redraw(false);
        lv.clear();
        for (row, l) in list.iter().enumerate() {
            let installed: Vec<&str> = l.editions.iter().filter(|(_, e)| e.installed).map(|(n, _)| n.as_str()).collect();
            let cells = [format!("{} {}", l.airline, l.name), l.model.clone(), l.engines.clone(), installed.join(", ")];
            for (col, text) in cells.into_iter().enumerate() {
                lv.insert_item(nwg::InsertListViewItem { index: Some(row as i32), column_index: col as i32, text: Some(text) });
            }
        }
        lv.set_redraw(true);
        self.ui.liv_note.set_text(&format!("{} liveries. Pick one, choose 2K or 4K, then Install or Remove.", list.len()));
        self.state.borrow_mut().liveries = list;
    }

    fn drain(&self) {
        while let Ok(e) = self.rx.try_recv() {
            match e {
                Event::Status(s) => {
                    let (head, detail) = match (&s.installed, &s.latest) {
                        (Some(i), Ok(l)) if i == l => (format!("Up to date ({i})"), format!("Installed {i}")),
                        (Some(i), Ok(l)) => (format!("Update available ({i} → {l})"), format!("Installed {i} · latest {l}")),
                        (None, Ok(l)) => ("Not installed".to_owned(), format!("Latest {l}")),
                        (_, Err(e)) => ("Could not check for updates".to_owned(), e.clone()),
                    };
                    self.ui.status.set_text(&head);
                    self.ui.detail.set_text(&detail);
                    if let Some(i) = s.textures.and_then(|t| TEXTURES.iter().position(|x| x.0 == t)) {
                        self.ui.textures.set_selection(Some(i));
                    }
                    if let Some(b) = s.build {
                        self.ui.normals.set_selection(Some(if b.normals == 1024 { 0 } else { 1 }));
                        self.ui.cockpit.set_selection(Some(if b.cockpit_full { 0 } else { 1 }));
                        self.ui.cabin.set_selection(Some(if b.cabin_full { 0 } else { 1 }));
                    }
                    self.state.borrow_mut().status = Some(s);
                    self.update_buttons();
                }
                Event::Liveries(Ok(list)) => self.fill_liveries(list),
                Event::Liveries(Err(e)) => self.ui.liv_note.set_text(&e),
                Event::SelfUpdate(Ok((version, exe))) => {
                    if self.state.borrow().busy {
                        self.ui.log.appendln(&format!("Installer {version} is downloaded; it starts the next time you open the installer."));
                    } else if std::process::Command::new(&exe).spawn().is_ok() {
                        nwg::stop_thread_dispatch();
                    }
                }
                Event::SelfUpdate(Err(e)) => self.ui.log.appendln(&format!("The installer could not update itself: {e}")),
                Event::Preview(url, Ok(bytes)) => {
                    self.state.borrow_mut().previews.insert(url.clone(), bytes.clone());
                    if self.state.borrow().shown.as_deref() == Some(url.as_str()) {
                        self.draw_preview(&bytes);
                    }
                }
                Event::Preview(url, Err(e)) => {
                    if self.state.borrow().shown.as_deref() == Some(url.as_str()) {
                        self.state.borrow_mut().shown = None;
                        self.ui.liv_preview_note.set_text(&format!("Could not load the picture: {e}"));
                    }
                }
                Event::Job(m) => match m {
                    Msg::Status(s) => self.ui.line.set_text(&s),
                    Msg::Log(s) => self.ui.log.appendln(&s),
                    Msg::Progress(p) => self.ui.progress.set_pos((p.clamp(0.0, 1.0) * 1000.0) as u32),
                    Msg::Done(r) => {
                        let text = match r {
                            Ok(s) => s,
                            Err(e) => format!("Failed: {e}"),
                        };
                        self.ui.line.set_text(&text);
                        self.ui.log.appendln(&text);
                        self.ui.progress.set_pos(1000);
                        self.state.borrow_mut().busy = false;
                        self.refresh();
                        if self.ui.liv_window.visible() {
                            self.load_liveries();
                        }
                    }
                },
            }
        }
    }

    fn update_buttons(&self) {
        let st = self.state.borrow();
        let ok = !st.busy && self.xplane_dir().is_some();
        let installed = st.status.as_ref().is_some_and(|s| s.installed.is_some());
        self.ui.install.set_text(if installed { "Update" } else { "Install" });
        self.ui.install.set_enabled(ok);
        self.ui.reinstall.set_enabled(ok);
        self.ui.uninstall.set_enabled(ok && installed);
        self.ui.liveries.set_enabled(ok);
        self.ui.refresh.set_enabled(!st.busy);
        self.ui.folder_change.set_enabled(!st.busy);
        self.ui.sim.set_enabled(!st.busy);
        self.ui.liv_install.set_enabled(ok);
        self.ui.liv_remove.set_enabled(ok);
    }
}

pub fn run() {
    if let Err(e) = nwg::init() {
        eprintln!("could not start the window system: {e}");
        return;
    }
    let mut font = nwg::Font::default();
    let _ = nwg::Font::builder().family("Segoe UI").size(17).build(&mut font);
    nwg::Font::set_global_default(Some(font));
    match App::build() {
        Ok(_app) => nwg::dispatch_thread_events(),
        Err(e) => {
            nwg::simple_message(TITLE, &format!("The window could not be created: {e}"));
        }
    }
}
