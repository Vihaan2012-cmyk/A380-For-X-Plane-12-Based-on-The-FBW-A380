use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

use super::data::Source;

use efb_pages::docs::{DocsData, DocsState};
use efb_pages::flight::{flight_plan_content, FlightPlanView};
use efb_pages::home::home_page;
use efb_pages::model::{ChecklistRow, EfbModel, Landing, Maintenance, StatusModel};
use efb_pages::WeightUnit;
use efb_pages::settings::{settings_page, Item, SettingsTable, CALLOUTS};
use fms_data::{TakeoffAntiIce, TakeoffPacks};
use fms_host::efb_perf;
use mfd_tree::{Kid, Node, Shape};
use serde_json::{json, Map, Value};

use super::doc::{Built, NodeInfo, Styler};

/// Styles EFB pages on their own thread: a page with many elements takes tens of
/// milliseconds to cascade, too long for the flight loop.
struct StyleWorker {
    work: std::sync::mpsc::Sender<(u64, Node, String)>,
    done: std::sync::mpsc::Receiver<(u64, Built)>,
}

impl StyleWorker {
    fn spawn() -> Option<StyleWorker> {
        let (work, rx) = std::sync::mpsc::channel::<(u64, Node, String)>();
        let (tx, done) = std::sync::mpsc::channel();
        let started = std::thread::Builder::new()
            .name("fbw-efb-style".into())
            .spawn(move || {
                let styler = Styler::new(&[]);
                // One line a minute: the loadsheet tab restyled slowly every 2 s and logged each time.
                let (mut slow, mut logged_at) = (0u32, None::<std::time::Instant>);
                // Its sender lives in a thread_local (`host::HOST`), dropped only by
                // the TLS destructors during the unload: it stops on its own (issue #87).
                loop {
                    let mut job = match rx.recv_timeout(std::time::Duration::from_millis(200)) {
                        Ok(job) => job,
                        Err(std::sync::mpsc::RecvTimeoutError::Timeout) if !crate::shutdown::stopping() => continue,
                        Err(_) => return,
                    };
                    while let Ok(newer) = rx.try_recv() {
                        job = newer;
                    }
                    let (gen, body, tab) = job;
                    let started = std::time::Instant::now();
                    let built = styler.build(&body, &tab);
                    let ms = started.elapsed().as_secs_f64() * 1e3;
                    if ms >= 15.0 {
                        slow += 1;
                        if logged_at.map_or(true, |t| t.elapsed().as_secs() >= 60) {
                            crate::log(&format!("efb: slow page styling {ms:.1} ms (off the flight loop), tab {tab}, {} elements; {slow} slow since the last line", built.nodes.len()));
                            (slow, logged_at) = (0, Some(std::time::Instant::now()));
                        }
                    }
                    if tx.send((gen, built)).is_err() {
                        return;
                    }
                }
            })
            .ok()?;
        crate::shutdown::register(started);
        Some(StyleWorker { work, done })
    }
}
use super::hit::{self, Rect};
use super::scroll::{Scrolls, Tracker, DEAD_ZONE_PX, WHEEL_STEP_PX};
use super::text::{self, Key, Outcome, TextEdit};

/// Everything the EFB reads from or does to the rest of the plugin. The
/// plugin implements it with the functions its HTTP routes call
/// (`host::PluginBackend`); tests use an in-memory one.
/// An airport on the Performance page that wants its weather.
pub struct PerfAirport {
    pub icao: String,
    pub lat: f64,
    pub lon: f64,
    pub elevation_ft: f64,
}

/// The page's weather inputs an airport's weather fills in; the wind direction is true.
#[derive(Clone, Debug)]
pub struct PerfWeather {
    source: String,
    fields: Vec<(&'static str, String)>,
}

impl PerfWeather {
    pub fn simulated(icao: &str, wind_direction: f64, wind_speed_kt: f64, temperature_c: f64, qnh_hpa: f64) -> Self {
        let speed = wind_speed_kt.round();
        let direction = if speed > 0.0 { format!("{}", wind_direction.round()) } else { String::new() };
        let fields = vec![("wdir", direction), ("wspd", whole(speed)), ("oat", whole(temperature_c)), ("qnh", whole(qnh_hpa))];
        PerfWeather { source: format!("Weather from X-Plane at {icao}"), fields }
    }

    pub fn reported(icao: &str, metar: &str) -> Option<Self> {
        let fields = metar_fields(metar);
        (!fields.is_empty()).then(|| PerfWeather { source: format!("Weather from X-Plane's METAR for {icao}"), fields })
    }
}

/// Where a weather input on the Performance page came from. One without an entry is a default.
#[derive(Clone, Copy, Debug, PartialEq)]
enum PerfSource {
    /// Typed: nothing but the pilot replaces it.
    Typed,
    /// A FROM button: stays until another airport is picked.
    Picked,
    /// Filled in by itself, and kept up to date.
    Auto,
}

const PERF_WEATHER: [(&str, &str); 4] = [("wdir", "wind"), ("wspd", "wind"), ("oat", "OAT"), ("qnh", "QNH")];
const PERF_WEATHER_EVERY_MS: f64 = 60_000.0;

pub trait Backend {
    fn load_settings(&mut self) -> Map<String, Value>;
    fn save_settings(&mut self, values: &Map<String, Value>) -> Result<(), String>;
    /// The plugin route `method path` with `body`, answered in-process.
    fn route(&mut self, method: &str, path: &str, body: &str) -> Option<(u16, String)>;
    /// An app action (`restart-all`, `open-logs`, ...); the message to show.
    fn app_action(&mut self, name: &str) -> Option<String>;
    /// GET `url` without blocking: `None` until the answer is in.
    fn fetch(&mut self, url: &str) -> Option<(u16, String)>;
    fn status(&mut self) -> StatusModel;
    fn clipboard_get(&mut self) -> String;
    fn clipboard_set(&mut self, text: &str);
    /// Take X-Plane's keyboard while a text field has focus.
    fn keyboard_capture(&mut self, on: bool);
    /// The FMS behind the MFD, or `None` before it runs.
    fn fms_snapshot(&mut self) -> Option<fms_host::Snapshot>;
    fn fms_send(&mut self, commands: Vec<fms_host::HostCommand>);
    /// The navigation database the FMS uses, once loaded.
    fn navdb(&mut self) -> Option<Arc<dyn fms::navdb::NavDatabase + Send + Sync>>;
}

pub const SECTIONS: &[(&str, &str, &[(&str, &str)])] = &[
    ("home", "Home", &[("Home", "home")]),
    ("flight", "Flight", &[("Flight Plan", "flightplan"), ("Payload & Fuel", "loadsheet"), ("Cargo", "cargo"), ("Performance", "performance"), ("Charts", "charts"), ("ATC", "atc")]),
    ("checklists", "Documents", &[("Documents", "checklists")]),
    ("ground", "Ground", &[("Ground Services", "ground")]),
    ("cabin", "Cabin", &[("Flight Attendant Panel", "fap")]),
    ("aircraft", "Systems", &[("Systems", "study")]),
    ("components", "Components", &[("Components", "components")]),
    ("wear", "Wear & Tear", &[("Wear & Tear", "wear")]),
    ("maint", "Maintenance", &[("MEL & Maintenance", "maintenance")]),
    ("breakers", "Breakers", &[("Circuit Breakers", "breakers")]),
    ("failures", "Failures", &[("Failures", "failures")]),
    ("settings", "Settings", &[("Settings", "settings"), ("Saves", "saves"), ("Throttle", "throttle"), ("Status", "status"), ("Diagnostics", "diagnostics"), ("Support", "support")]),
];

const TABS: &[(&str, &str)] = &[
    ("home", "Home"), ("study", "Study"), ("failures", "Failures"), ("breakers", "Circuit Breakers"), ("maintenance", "MEL & Maintenance"),
    ("components", "Components"), ("wear", "Wear & Tear"), ("flightplan", "Flight Plan"), ("ground", "Ground Services"), ("pushback", "Pushback"),
    ("fap", "FAP"), ("charts", "Charts"), ("loadsheet", "Payload & Fuel"), ("cargo", "Cargo"), ("atc", "ATC"), ("performance", "Performance"),
    ("checklists", "Documents"), ("throttle", "Throttle"), ("saves", "Saves"), ("settings", "Settings"), ("status", "Status"), ("support", "Support"),
    ("diagnostics", "Diagnostics"),
];

const ICONS: &[(&str, &[&str])] = &[
    ("home", &["M4 11.5 12 5l8 6.5", "M6.5 10v9h11v-9"]),
    ("flight", &["M21 14v-2l-8-5V3.5a1.3 1.3 0 0 0-2.6 0V7l-8 5v2l8-2.5V16l-2 1.4v1.6l3.3-1 3.3 1v-1.6L13 16v-4.5z"]),
    ("checklists", &["M4 5.5A2.5 2.5 0 0 1 6.5 3H20v15H6.5A2.5 2.5 0 0 0 4 20.5z", "M4 20.5A2.5 2.5 0 0 0 6.5 23H20v-5", "M8 7.5h8M8 11h6"]),
    ("ground", &["M3 10.5h12v6H3z", "M15 12.5h3l2.5 2.5v1.5H15"]),
    ("cabin", &["M4 18V9a3 3 0 0 1 3-3h10a3 3 0 0 1 3 3v9", "M4 18h16", "M8 6v12M12 6v12M16 6v12"]),
    ("aircraft", &["M3 12a9 9 0 1 0 18 0a9 9 0 1 0-18 0", "M12 7v5l3.4 2"]),
    ("components", &["M6.5 6.5h11v11h-11z", "M9.5 3v3.5M14.5 3v3.5M9.5 17.5V21M14.5 17.5V21M3 9.5h3.5M3 14.5h3.5M17.5 9.5H21M17.5 14.5H21"]),
    ("wear", &["M4.5 16.5a8 8 0 1 1 15 0", "M12 13.5l4-4.5"]),
    ("maint", &["M14.7 6.3a4 4 0 0 0-5.4 5.2L4 16.8V20h3.2l5.3-5.3a4 4 0 0 0 5.2-5.4l-2.6 2.6-2.4-.6-.6-2.4z"]),
    ("breakers", &["M5 3.5h14v17H5z", "M9 8h6M9 12h6M9 16h6"]),
    ("failures", &["M12 3 2.5 20h19z", "M12 10v4.5", "M12 17.4v.1"]),
    ("settings", &["M15 12a3 3 0 1 1-6 0a3 3 0 1 1 6 0", "M12 2.8v2.4M12 18.8v2.4M2.8 12h2.4M18.8 12h2.4M5.3 5.3l1.7 1.7M17 17l1.7 1.7M5.3 18.7l1.7-1.7M17 7l1.7-1.7"]),
];

const DROPDOWN_ID: &str = "efbn-dropdown";
const MENU_W: f64 = 190.0;
const MENU_H: f64 = 96.0;
const ZOOMS: &[(&str, &str)] = &[("0.9", "Small"), ("1", "Normal"), ("1.15", "Large"), ("1.3", "Larger"), ("1.5", "Largest")];
const INTERVALS: &[(&str, &str)] = &[("0", "Off"), ("2", "Every 2 min"), ("5", "Every 5 min"), ("10", "Every 10 min"), ("15", "Every 15 min"), ("30", "Every 30 min")];
const ARM_MS: f64 = 4000.0;
const POLL_MS: f64 = 1000.0;
const FAIL_WINDOW_PX: f64 = 1600.0;

#[derive(Clone, Debug, PartialEq)]
pub enum Field {
    Setting(String),
    Search,
    FpUser,
    SavesName,
    Modal,
    Efb(String),
    FailSearch,
    /// A Performance page input, `to:icao`.
    Perf(String),
    /// A throttle detent number, `center:2`.
    Throttle(String),
    AtcSearch,
    DiagNote,
    FsPick,
    FsValue,
    MaintFilter,
    /// The MEL search box of one defect.
    MelQuery(String),
    DocsQuery,
    ChartsIcao,
}

impl Field {
    fn parse(s: &str) -> Option<Field> {
        Some(match s {
            "search" => Field::Search,
            "fp-user" => Field::FpUser,
            "saves-name" => Field::SavesName,
            "modal" => Field::Modal,
            "fail-search" => Field::FailSearch,
            "atc-search" => Field::AtcSearch,
            "diag-note" => Field::DiagNote,
            "fs-pick" => Field::FsPick,
            "fs-value" => Field::FsValue,
            "maint-filter" => Field::MaintFilter,
            "docs-q" => Field::DocsQuery,
            "charts-icao" => Field::ChartsIcao,
            _ if s.starts_with("mel-q:") => Field::MelQuery(s[6..].to_string()),
            _ if s.starts_with("payload/") || s.starts_with("refuel/") => Field::Efb(s.to_string()),
            _ if s.starts_with("pc:") => Field::Perf(s[3..].to_string()),
            _ if s.starts_with("thr:") => Field::Throttle(s[4..].to_string()),
            _ => Field::Setting(s.strip_prefix("set:")?.to_string()),
        })
    }
}

#[derive(Clone, Debug)]
struct Dropdown {
    target: String,
    options: Vec<(String, String)>,
    anchor: Option<Rect>,
}

#[derive(Clone, Debug)]
struct Modal {
    title: String,
    prompt: bool,
    ok: String,
}

#[derive(Clone, Debug)]
enum Gesture {
    Press,
    Scroll(String),
    Range(String, usize),
    Pad(usize),
    Pan(f64, f64),
}

/// The FMS's anti-ice settings as the Performance page names them.
const ANTI_ICE: [(TakeoffAntiIce, &str); 3] = [(TakeoffAntiIce::Off, "OFF"), (TakeoffAntiIce::EngOnly, "ENG"), (TakeoffAntiIce::EngWings, "ENG+WING")];
/// What FROM AIRCRAFT reads on the Performance page.
pub const PERF_VARS: &[&str] = &["A32NX_AIRFRAME_GW", "A32NX_AIRFRAME_GW_CG_PERCENT_MAC", "AMBIENT TEMPERATURE", "SEA LEVEL PRESSURE", "AMBIENT WIND DIRECTION", "AMBIENT WIND VELOCITY"];
/// What the ATC page reads: the aircraft position and COM 1.
pub const ATC_VARS: &[&str] = &["PLANE LATITUDE", "PLANE LONGITUDE", "COM ACTIVE FREQUENCY:1", "COM STANDBY FREQUENCY:1"];
pub const PB_VARS: &[&str] = &["PLANE HEADING DEGREES TRUE", "PLANE LATITUDE", "PLANE LONGITUDE", "GROUND VELOCITY", "PUSHBACK ATTACHED", "A32NX_PARK_BRAKE_LEVER_POS"];

#[derive(Clone, Debug)]
struct PushStep {
    turn: bool,
    dist: f64,
    angle: f64,
    tail_left: bool,
    speed: f64,
}

#[derive(Clone, Debug)]
struct AutoPush {
    steps: Vec<PushStep>,
    i: usize,
    hdg: f64,
    pos: (f64, f64),
}

fn pb_dist(a: (f64, f64), b: (f64, f64)) -> f64 {
    let (p1, p2) = (a.0.to_radians(), b.0.to_radians());
    let (dp, dl) = (p2 - p1, (b.1 - a.1).to_radians());
    let h = (dp / 2.0).sin().powi(2) + p1.cos() * p2.cos() * (dl / 2.0).sin().powi(2);
    2.0 * 6_371_000.0 * h.sqrt().asin()
}

fn pb_turned(from: f64, to: f64) -> f64 {
    let mut d = to - from;
    while d > 180.0 {
        d -= 360.0;
    }
    while d < -180.0 {
        d += 360.0;
    }
    d
}

#[derive(Clone, Debug)]
struct Press {
    x: f64,
    y: f64,
    last_y: f64,
    act: Option<String>,
    scroller: Option<String>,
    gesture: Gesture,
    track: Tracker,
}

pub struct Efb<B: Backend> {
    pub backend: B,
    styler: Styler,
    table: SettingsTable,
    docs: DocsData,
    pub docs_state: DocsState,
    raw: Map<String, Value>,
    pub tab: String,
    category: usize,
    search: String,
    compact: bool,
    focus: Option<Field>,
    edit: TextEdit,
    kb: bool,
    kb_shift: bool,
    kb_sym: bool,
    dropdown: Option<Dropdown>,
    menu: Option<(String, Option<Rect>)>,
    toast: Option<(String, f64)>,
    sleep: bool,
    pub locked: bool,
    armed: Option<(String, f64)>,
    fp_user: String,
    fp_state: String,
    ofp: Option<Value>,
    fp_pending: Option<String>,
    /// FROM METAR: the side (`to`/`ldg`), the airport and the METAR url being fetched.
    metar_pending: Option<(String, String, String)>,
    pub perf_vars: HashMap<String, f64>,
    /// `ldg:oat` and so on.
    perf_sources: HashMap<String, PerfSource>,
    /// What SEND TO MFD sent of the weather that filled itself in.
    perf_sent: HashMap<String, f64>,
    /// The last weather asked for per side: the airport, when, and what came.
    perf_weather: HashMap<&'static str, (String, f64, Option<PerfWeather>)>,
    /// The Throttle page: the draft calibration and the levers as the plugin last read them.
    thr: Option<efb_pages::misc::ThrottleModel>,
    thr_at: f64,
    /// The Cargo page: special loads picked and what they last added to each hold's target.
    cargo: efb_pages::ops::CargoView,
    cargo_added: BTreeMap<String, f64>,
    /// The ATC page: the station list, the request in flight and the vars the host feeds it.
    atc: efb_pages::ops::AtcView,
    atc_rx: Option<std::sync::mpsc::Receiver<(u16, String)>>,
    pub atc_vars: HashMap<String, f64>,
    atc_tried_ms: f64,
    /// The Status page's update line and the GitHub release list being fetched.
    update: String,
    update_pending: Option<String>,
    /// The Diagnostics page as the plugin's capture last reported it.
    diag: efb_pages::misc::DiagStatus,
    diag_at: f64,
    saves: Option<Value>,
    saves_name: String,
    modal: Option<Modal>,
    pub scrolls: Scrolls,
    /// Scrollers already reported as stuck, so the line appears once each.
    scroll_zero_logged: std::collections::BTreeSet<String>,
    press: Option<Press>,
    boxes: Vec<Rect>,
    built: Option<Built>,
    last_body: Option<Node>,
    styling: Option<StyleWorker>,
    style_gen: u64,
    style_pending: bool,
    fail_built_top: f64,
    dirty: bool,
    now_ms: f64,
    last_poll: f64,
    status: StatusModel,
    landings: Vec<Landing>,
    maintenance: Option<Maintenance>,
    pub bg_url: String,
    pub zoom: String,
    pub clock: (String, String),
    chrono: (bool, f64, f64),
    fail_view: efb_pages::failures::FailuresView,
    pub(super) perf: efb_pages::perf::PerfView,
    cb_view: efb_pages::maint::ListView,
    /// MEL & Maintenance: the section and filter, the MEL chapters fetched so far and each defect's MEL search.
    maint_view: efb_pages::maint::ListView,
    mel_items: BTreeMap<String, Vec<Value>>,
    mel_search: BTreeMap<String, efb_pages::maint::DefectSearch>,
    /// Checklists the first officer is reading (challenge or response) and the ones he runs himself.
    fo_lists: HashMap<String, (std::collections::BTreeSet<usize>, Option<usize>)>,
    fo_solo: HashMap<String, f64>,
    /// The Charts page and the chart list being fetched off the flight loop.
    pub charts: efb_pages::misc::ChartsModel,
    charts_rx: Option<std::sync::mpsc::Receiver<Value>>,
    /// The chart sheet on show and the one being drawn, each by its key, and the viewer's page, zoom, pan and stage size.
    chart_sheet: Option<(String, Result<super::chart::Sheet, String>)>,
    chart_job: Option<(String, std::sync::mpsc::Receiver<Result<super::chart::Sheet, String>>)>,
    chart_page: usize,
    chart_zoom: f64,
    chart_pan: (f64, f64),
    chart_stage_seen: (f64, f64),
    comp_view: efb_pages::maint::ListView,
    study_view: efb_pages::study::StudyView,
    pub study_vars: efb_pages::jv::Vars,
    pb: efb_pages::pushback::PbView,
    pb_auto: Option<AutoPush>,
    pb_sent: String,
    gc: super::ground_eng::GroundEngineer,
    fap: efb_pages::fap::FapView,
    pub ground_vars: efb_pages::jv::Vars,
    gse: HashMap<String, f64>,
    lp_armed: u32,
    /// Which of the ground page's three tabs is showing.
    gs_view: String,
}

fn jstr(v: &Value) -> String {
    efb_pages::model::jstr(v)
}

/// The page background as a file path the efbx display resolves against
/// html_ui/Images/fbw-a380x and decodes once. A data: URL put ~3 MB of base64
/// in every document, copied and hashed on each scroll frame (~8 fps).
/// shortcut: assumes html_ui sits two folders above the plugin (an A380_HTML_UI override misses it), upgrade if that ever moves.
fn gate_bg_url() -> String {
    let fallback = efb_pages::bg::asset_path("gate");
    let Some(dir) = crate::js_bridge::plugin_dir() else { return fallback };
    let Some(name) = dir.file_name().and_then(|n| n.to_str()) else { return fallback };
    if !dir.join("bg").join("gate.png").is_file() {
        return fallback;
    }
    format!("../../../plugins/{name}/bg/gate.png")
}

impl<B: Backend> Efb<B> {
    pub fn new(mut backend: B) -> Self {
        let raw = backend.load_settings();
        let fp_user = raw.get("CONFIG_OVERRIDE_SIMBRIEF_USERID").map(jstr).unwrap_or_default();
        Efb {
            backend,
            styler: Styler::new(&[]),
            table: SettingsTable::bundled(),
            docs: DocsData::bundled(),
            docs_state: DocsState::default(),
            raw,
            tab: "home".into(),
            category: 0,
            search: String::new(),
            compact: false,
            focus: None,
            edit: TextEdit::default(),
            kb: false,
            kb_shift: false,
            kb_sym: false,
            dropdown: None,
            menu: None,
            toast: None,
            sleep: false,
            locked: true,
            armed: None,
            fp_user,
            fp_state: String::new(),
            ofp: None,
            fp_pending: None,
            metar_pending: None,
            perf_vars: HashMap::new(),
            perf_sources: HashMap::new(),
            perf_sent: HashMap::new(),
            perf_weather: HashMap::new(),
            thr: None,
            thr_at: f64::NEG_INFINITY,
            cargo: Default::default(),
            cargo_added: BTreeMap::new(),
            atc: Default::default(),
            atc_rx: None,
            atc_vars: HashMap::new(),
            atc_tried_ms: f64::NEG_INFINITY,
            update: String::new(),
            update_pending: None,
            diag: Default::default(),
            diag_at: f64::NEG_INFINITY,
            maint_view: Default::default(),
            mel_items: BTreeMap::new(),
            mel_search: BTreeMap::new(),
            fo_lists: HashMap::new(),
            fo_solo: HashMap::new(),
            charts: Default::default(),
            charts_rx: None,
            chart_sheet: None,
            chart_job: None,
            chart_page: 0,
            chart_zoom: 1.0,
            chart_pan: (0.0, 0.0),
            chart_stage_seen: (0.0, 0.0),
            saves: None,
            saves_name: String::new(),
            modal: None,
            scrolls: Scrolls::default(),
            scroll_zero_logged: Default::default(),
            press: None,
            boxes: Vec::new(),
            built: None,
            last_body: None,
            styling: if cfg!(test) { None } else { StyleWorker::spawn() },
            style_gen: 0,
            style_pending: false,
            fail_built_top: 0.0,
            dirty: true,
            now_ms: 0.0,
            last_poll: f64::NEG_INFINITY,
            status: StatusModel::default(),
            landings: Vec::new(),
            maintenance: None,
            bg_url: gate_bg_url(),
            zoom: "1".into(),
            clock: ("--:--Z".into(), "--:--".into()),
            chrono: (false, 0.0, 0.0),
            fail_view: Default::default(),
            perf: Default::default(),
            cb_view: Default::default(),
            comp_view: Default::default(),
            study_view: Default::default(),
            study_vars: Default::default(),
            pb: Default::default(),
            pb_auto: None,
            pb_sent: String::new(),
            gc: Default::default(),
            fap: Default::default(),
            ground_vars: Default::default(),
            gse: HashMap::new(),
            lp_armed: 0,
            gs_view: String::new(),
        }
    }

    // ---- model ----

    fn setting(&self, key: &str) -> String {
        self.raw.get(key).map(jstr).or_else(|| self.table.defaults.get(key).cloned()).unwrap_or_default()
    }

    pub(super) fn weight_unit(&self) -> WeightUnit {
        WeightUnit::of(&self.setting(efb_pages::units::WEIGHT_UNIT_KEY))
    }

    fn item(&self, key: &str) -> Option<&Item> {
        self.table.categories.iter().flat_map(|c| c.items.iter()).find(|i| i.key.as_deref() == Some(key))
    }

    pub fn model(&self) -> EfbModel {
        let settings: BTreeMap<String, String> = self.raw.iter().map(|(k, v)| (k.clone(), jstr(v))).collect();
        let livery_values = serde_json::from_str::<Map<String, Value>>(&self.setting("xphfbw.liveryValues")).unwrap_or_default().iter().map(|(k, v)| (k.clone(), jstr(v))).collect();
        let session_keys = serde_json::from_str(&self.setting("xphfbw.sessionKeys")).unwrap_or_default();
        let mut checklists = Vec::new();
        for (i, c) in self.docs.normal.iter().enumerate() {
            let items: Vec<usize> = c.i.iter().enumerate().filter(|(_, l)| !l.3.contains(['c', 'h', 'b'])).map(|(j, _)| j).collect();
            if items.is_empty() {
                continue;
            }
            let ticks = self.docs_state.ticks.get(&format!("n:{i}"));
            let done = items.iter().filter(|j| ticks.is_some_and(|t| t.contains(j))).count();
            checklists.push(ChecklistRow { title: c.t.clone(), done, total: items.len() });
        }
        let pins = self.docs_state.pins.iter().filter_map(|id| self.docs.normal.iter().find(|c| &c.id == id).map(|c| c.t.clone())).collect();
        EfbModel {
            settings,
            livery_values,
            session_keys,
            category: self.category,
            search: if self.focus == Some(Field::Search) { self.edit.display(self.caret_on()) } else { self.search.clone() },
            compact: self.compact,
            status: self.status.clone(),
            checklists,
            pins,
            ofp: self.ofp.clone(),
            landings: self.landings.clone(),
            maintenance: self.maintenance.clone(),
            offline: false,
        }
    }

    fn caret_on(&self) -> bool {
        (self.now_ms / text::BLINK_MS).floor() as i64 % 2 == 0
    }

    fn show(&mut self, text: &str) {
        let ms = (text.chars().count() as f64 * 60.0).max(2200.0);
        self.toast = Some((text.to_string(), self.now_ms + ms));
        self.dirty = true;
    }

    // ---- frame ----

    /// Advance to `now_ms`: flings, toasts, polls, the SimBrief fetch.
    /// True when the document or the scroll offsets need publishing again.
    pub fn tick(&mut self, now_ms: f64) -> bool {
        let dt = if self.now_ms > 0.0 { now_ms - self.now_ms } else { 0.0 };
        let blink_before = self.caret_on();
        self.now_ms = now_ms;
        let mut changed = self.scrolls.tick(dt);
        if self.tab == "failures" {
            let top = self.failures_scroll_top();
            if (top - self.fail_built_top).abs() > FAIL_WINDOW_PX / 5.0 {
                self.fail_built_top = top;
                self.dirty = true;
            }
        }
        if self.focus.is_some() && self.caret_on() != blink_before {
            self.dirty = true;
        }
        if self.toast.as_ref().is_some_and(|t| now_ms >= t.1) {
            self.toast = None;
            self.dirty = true;
        }
        if self.armed.as_ref().is_some_and(|a| now_ms >= a.1) {
            self.armed = None;
            self.dirty = true;
        }
        if now_ms - self.last_poll >= POLL_MS {
            self.last_poll = now_ms;
            self.poll();
        }
        if let Some(url) = self.fp_pending.clone() {
            if let Some((status, body)) = self.backend.fetch(&url) {
                self.fp_pending = None;
                self.fp_loaded(status, &body);
            }
        }
        if self.tab == "atc" {
            self.atc_tick();
        }
        self.fo_solo_tick(now_ms);
        if let Some(rx) = &self.charts_rx {
            if let Ok(v) = rx.try_recv() {
                self.charts_rx = None;
                self.charts_loaded(v);
            }
        }
        if self.tab == "charts" {
            self.chart_tick();
        }
        if self.tab == "diagnostics" && now_ms - self.diag_at >= 2000.0 {
            self.diag_at = now_ms;
            self.diag_refresh();
        }
        if let Some(url) = self.update_pending.clone() {
            if let Some((status, body)) = self.backend.fetch(&url) {
                self.update_pending = None;
                self.update_done(status, &body);
            }
        }
        if self.tab == "throttle" && now_ms - self.thr_at >= 200.0 {
            self.thr_at = now_ms;
            self.thr_poll();
        }
        if let Some((kind, icao, url)) = self.metar_pending.clone() {
            if let Some((status, body)) = self.backend.fetch(&url) {
                self.metar_pending = None;
                self.perf_metar_loaded(&kind, &icao, status, &body);
            }
        }
        if self.chrono.0 {
            self.dirty = true;
        }
        changed |= self.dirty || self.style_pending;
        changed
    }

    fn poll(&mut self) {
        if matches!(self.tab.as_str(), "study" | "failures" | "breakers" | "components" | "maintenance" | "wear" | "loadsheet") {
            self.dirty = true;
        }
        let status = self.backend.status();
        if status.xplane.text != self.status.xplane.text || status.systems.text != self.status.systems.text || status.displays.text != self.status.displays.text {
            self.status = status;
            self.dirty = true;
        }
        if self.tab == "home" {
            if let Some((200, body)) = self.backend.route("GET", "/efb/landings", "") {
                let l: Vec<Landing> = serde_json::from_str(&body).unwrap_or_default();
                if l.len() != self.landings.len() {
                    self.landings = l;
                    self.dirty = true;
                }
            }
            if let Some((200, body)) = self.backend.route("GET", "/study/maintenance", "") {
                let m = maintenance_of(&body);
                if m.as_ref().map(|m| (m.legal, m.defects, m.deferrals, m.tech_log)) != self.maintenance.as_ref().map(|m| (m.legal, m.defects, m.deferrals, m.tech_log)) {
                    self.maintenance = m;
                    self.dirty = true;
                }
            }
        }
        if self.tab == "saves" {
            self.load_saves();
        }
    }

    fn load_saves(&mut self) {
        let data = self.backend.route("GET", "/states/list", "").and_then(|(s, b)| if s == 200 { serde_json::from_str::<Value>(&b).ok() } else { None });
        if data != self.saves {
            self.saves = data;
            self.dirty = true;
        }
    }

    /// The document to publish when anything changed since the last call.
    pub fn document(&mut self) -> Option<&str> {
        if let Some(w) = &self.styling {
            let mut newest = None;
            while let Ok(done) = w.done.try_recv() {
                newest = Some(done);
            }
            if let Some((gen, built)) = newest {
                if gen == self.style_gen {
                    self.style_pending = false;
                    self.built = Some(built);
                    self.boxes.clear();
                    return self.built.as_ref().map(|b| b.html.as_str());
                }
            }
        }
        let have = self.built.is_some() || self.style_pending;
        if !self.dirty && have {
            return None;
        }
        self.dirty = false;
        let started = std::time::Instant::now();
        let body = self.tree();
        if have && self.last_body.as_ref() == Some(&body) {
            return None;
        }
        if let Some(w) = &self.styling {
            self.style_gen += 1;
            if w.work.send((self.style_gen, body.clone(), self.tab.clone())).is_ok() {
                self.style_pending = true;
                self.last_body = Some(body);
                return None;
            }
            self.styling = None;
        }
        let tree_ms = started.elapsed().as_secs_f64() * 1e3;
        let built = self.styler.build(&body, &self.tab);
        let total_ms = started.elapsed().as_secs_f64() * 1e3;
        if total_ms >= 15.0 {
            crate::log(&format!("efb: slow page build {total_ms:.1} ms ({tree_ms:.1} ms page, {:.1} ms styles), tab {}, {} elements", total_ms - tree_ms, self.tab, built.nodes.len()));
        }
        self.built = Some(built);
        self.last_body = Some(body);
        self.boxes.clear();
        self.built.as_ref().map(|b| b.html.as_str())
    }

    pub fn nodes(&self) -> &[NodeInfo] {
        self.built.as_ref().map(|b| b.nodes.as_slice()).unwrap_or(&[])
    }

    /// The display's laid-out boxes for the current document, element order.
    pub fn set_boxes(&mut self, boxes: Vec<Rect>) {
        self.boxes = boxes;
        if self.tab == "charts" {
            if let Some(r) = self.anchor_of("chart:pan") {
                if (r.w, r.h) != self.chart_stage_seen {
                    self.chart_stage_seen = (r.w, r.h);
                    self.chart_clamp();
                    self.dirty = true;
                }
            }
        }
        let nodes = self.nodes().to_vec();
        for (i, n) in nodes.iter().enumerate() {
            if let Some(id) = &n.scroller {
                let max = hit::max_scroll(&nodes, &self.boxes, i);
                self.scrolls.set_max(id, max);
                // A scroller stuck at max 0 is a list that will not move however
                // it is dragged or wheeled (#125). Say what it measured, once per
                // scroller per tab, so a report pins it without a debugger.
                if max <= 0.0 && !self.scroll_zero_logged.contains(id) {
                    let (counted, bottom) = hit::scroll_extent(&nodes, &self.boxes, i);
                    if counted > 0 {
                        self.scroll_zero_logged.insert(id.clone());
                        let own = self.boxes.get(i).copied().unwrap_or_default();
                        crate::log(&format!(
                            "efb: {} on tab {} cannot scroll: box {:.0}x{:.0} at y {:.0}, {counted} boxes inside reaching y {bottom:.0}",
                            id, self.tab, own.w, own.h, own.y
                        ));
                    }
                }
            }
        }
    }

    pub fn scroll_json(&self) -> String {
        self.scrolls.to_json()
    }

    // ---- input ----

    fn hit_at(&self, x: f64, y: f64) -> Option<hit::Hit> {
        let s = &self.scrolls;
        hit::hit(self.nodes(), &self.boxes, &|id| s.top(id), x, y)
    }

    fn rect_of(&self, idx: usize) -> Option<Rect> {
        let s = &self.scrolls;
        let p = hit::place(self.nodes(), &self.boxes, &|id| s.top(id));
        p.rect.get(idx).copied()
    }

    /// Pointer event in CSS pixels: kind 0 down, 1 drag, 2 up, 3 move,
    /// 4 wheel (`button` = clicks, positive away from the user).
    pub fn pointer(&mut self, x: f64, y: f64, kind: i32, button: i32) -> bool {
        match kind {
            0 => {
                let h = self.hit_at(x, y);
                let act = h.as_ref().and_then(|h| h.act.clone());
                let scroller = h.as_ref().and_then(|h| h.scroller.as_ref().map(|s| s.1.clone()));
                if let Some(s) = &scroller {
                    self.scrolls.stop(s);
                }
                let gesture = match &act {
                    Some((i, a)) if a.starts_with("range:") => Gesture::Range(a["range:".len()..].to_string(), *i),
                    Some((i, a)) if a == "pb:pad" => Gesture::Pad(*i),
                    Some((_, a)) if a == "chart:pan" => Gesture::Pan(x, y),
                    _ => Gesture::Press,
                };
                let mut track = Tracker::default();
                track.push(self.now_ms, y);
                self.press = Some(Press { x, y, last_y: y, act: act.map(|a| a.1), scroller, gesture, track });
                match self.press.clone() {
                    Some(Press { gesture: Gesture::Range(key, i), .. }) => self.range_to(&key, i, x, false),
                    Some(Press { gesture: Gesture::Pad(i), .. }) => self.pad_to(i, x, y),
                    _ => {}
                }
                true
            }
            1 | 3 => {
                let Some(mut p) = self.press.take() else { return false };
                p.track.push(self.now_ms, y);
                match p.gesture.clone() {
                    Gesture::Range(key, i) => self.range_to(&key, i, x, false),
                    Gesture::Pad(i) => self.pad_to(i, x, y),
                    Gesture::Pan(lx, ly) => {
                        self.chart_pan = (self.chart_pan.0 + x - lx, self.chart_pan.1 + y - ly);
                        self.chart_clamp();
                        self.dirty = true;
                        p.gesture = Gesture::Pan(x, y);
                    }
                    Gesture::Scroll(id) => {
                        if self.scrolls.by(&id, p.last_y - y) {
                            self.scrolled_away(&id);
                        }
                    }
                    Gesture::Press => {
                        if let Some(id) = &p.scroller {
                            if (x - p.x).hypot(y - p.y) > DEAD_ZONE_PX {
                                if self.scrolls.by(id, p.y - y) {
                                    self.scrolled_away(id);
                                }
                                p.gesture = Gesture::Scroll(id.clone());
                            }
                        }
                    }
                }
                p.last_y = y;
                self.press = Some(p);
                true
            }
            2 => {
                let Some(mut p) = self.press.take() else { return false };
                p.track.push(self.now_ms, y);
                match p.gesture {
                    Gesture::Range(key, i) => self.range_to(&key, i, x, true),
                    Gesture::Pad(_) => {
                        self.pb_send(0.0, 0.0);
                        self.dirty = true;
                    }
                    Gesture::Pan(..) => {}
                    Gesture::Scroll(id) => self.scrolls.fling(&id, p.track.velocity()),
                    Gesture::Press => match p.act {
                        Some(a) => self.activate(&a),
                        None if p.scroller.as_deref() == Some(DROPDOWN_ID) => {}
                        None => self.tap_nothing(),
                    },
                }
                true
            }
            4 if self.hit_at(x, y).and_then(|h| h.act).is_some_and(|a| a.1 == "chart:pan") => {
                self.chart_zoom_to(if button > 0 { self.chart_zoom * 1.1 } else { self.chart_zoom / 1.1 });
                true
            }
            4 => match self.hit_at(x, y).and_then(|h| h.scroller) {
                Some((_, id)) => {
                    if self.scrolls.wheel(&id, -(button as f64) * WHEEL_STEP_PX) {
                        self.scrolled_away(&id);
                    }
                    true
                }
                None => false,
            },
            _ => false,
        }
    }

    fn range_to(&mut self, key: &str, idx: usize, x: f64, commit: bool) {
        let Some(r) = self.rect_of(idx) else { return };
        if let Some((lo, hi, step)) = match key {
            "SOUND_LEVEL_CABIN" => Some((0.0, 100.0, 5.0)),
            "xphfbw.cabinBrightness" => Some((0.0, 1.0, 0.05)),
            _ => None,
        } {
            let f = ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
            let v = (lo + ((f * (hi - lo)) / step).round() * step).clamp(lo, hi);
            let text = if v.fract() == 0.0 { format!("{}", v as i64) } else { format!("{}", (v * 100.0).round() / 100.0) };
            if commit {
                self.commit_setting(key, Value::String(text));
            } else if self.setting(key) != text {
                self.raw.insert(key.to_string(), Value::String(text));
                self.dirty = true;
            }
            return;
        }
        if key.starts_with("refuel/") || key.starts_with("payload/") {
            let v = (((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0) * 100.0).round();
            if efb_value(key) != Some(v) {
                self.study_action(json!({ "kind": "efbSet", "name": key, "value": v }));
                self.dirty = true;
            }
            return;
        }
        let Some([lo, hi, step]) = self.item(key).and_then(|i| i.range) else { return };
        let f = ((x - r.x) / r.w.max(1.0)).clamp(0.0, 1.0);
        let mut v = lo + f * (hi - lo);
        if step > 0.0 {
            v = lo + ((v - lo) / step).round() * step;
        }
        let v = v.clamp(lo, hi);
        let text = if v.fract() == 0.0 { format!("{}", v as i64) } else { format!("{}", (v * 1e6).round() / 1e6) };
        if commit {
            self.commit_setting(key, Value::String(text));
        } else if self.setting(key) != text {
            self.raw.insert(key.to_string(), Value::String(text));
            self.dirty = true;
        }
    }

    fn pad_to(&mut self, idx: usize, x: f64, y: f64) {
        let Some(r) = self.rect_of(idx) else { return };
        let nx = (((x - r.x) / r.w.max(1.0) - 0.5) / 0.42).clamp(-1.0, 1.0);
        let ny = (-((y - r.y) / r.h.max(1.0) - 0.5) / 0.42).clamp(-1.0, 1.0);
        self.pb_auto = None;
        let speed = if ny.abs() < 0.06 { 0.0 } else { ny * 0.6 };
        let heading = if nx.abs() < 0.06 { 0.0 } else if speed < 0.0 { -nx } else { nx };
        self.pb_send(speed, heading);
        self.dirty = true;
    }

    fn pb_send(&mut self, speed: f64, heading: f64) {
        let (speed, heading) = (speed.clamp(-1.0, 1.0), heading.clamp(-1.0, 1.0));
        self.pb.speed = speed;
        self.pb.heading = heading;
        let key = format!("{speed:.2}|{heading:.2}");
        if key == self.pb_sent {
            return;
        }
        self.pb_sent = key;
        if !self.study_action(json!({ "kind": "pushback", "speed": speed, "heading": heading })) {
            self.pb_sent.clear();
        }
    }

    fn pb_var(&self, k: &str) -> f64 {
        self.pb.vars.get(k).and_then(Value::as_f64).unwrap_or(0.0)
    }

    pub fn fap_wants_vars(&self) -> bool {
        self.tab == "fap"
    }

    pub fn fap_update(&mut self, vars: efb_pages::jv::Vars) {
        if !self.fap.ok || self.fap.vars != vars {
            self.fap.vars = vars;
            self.fap.ok = true;
            self.dirty = true;
        }
    }

    fn fap_act(&mut self, arg: &str) {
        let (what, rest) = arg.split_once(':').unwrap_or((arg, ""));
        match what {
            "page" => self.fap.page = rest.to_string(),
            "temp" => {
                let delta: f64 = rest.parse().unwrap_or(0.0);
                let now = self.fap.vars.get("A32NX_COND_PURS_SEL_TEMPERATURE").and_then(Value::as_f64).unwrap_or(24.0);
                self.study_action(json!({ "kind": "fapSet", "item": "pursTemp", "value": (now + delta).clamp(18.0, 30.0) }));
            }
            _ => {}
        }
    }

    /// Whether the host should feed [`PB_VARS`] to [`Efb::pb_update`].
    pub fn pb_wants_vars(&self) -> bool {
        self.tab == "pushback" || self.pb_auto.is_some()
    }

    pub fn pb_update(&mut self, vars: efb_pages::jv::Vars) {
        self.pb.vars = vars;
        self.pb_auto_tick();
        self.pb.auto = self.pb_auto.as_ref().map(|a| (a.i, a.steps.len()));
        if self.tab == "pushback" {
            self.dirty = true;
        }
    }

    /// Once a second: the ground engineer with the variables
    /// ([`super::ground_eng::var_names`] and [`PB_VARS`]), `fbw/gse/*` and the
    /// interphone press counts, all without their prefixes.
    pub fn ground_tick(&mut self, now: f64, vars: HashMap<String, f64>, gse: HashMap<String, f64>, presses: HashMap<String, f64>) {
        use super::ground_eng::Event;
        let before = (self.gc.log.len(), self.gc.phase.clone(), self.gc.present, self.gc.coming());
        if self.tab == "ground" && gse != self.gse {
            self.dirty = true;
        }
        self.gse = gse.clone();
        for e in self.gc.tick(now, vars.clone(), gse, presses, self.pb_auto.is_some()) {
            match e {
                Event::Command(c) => {
                    self.study_action(json!({ "kind": "command", "command": c }));
                }
                Event::StartAuto => {
                    for k in PB_VARS {
                        if let Some(v) = vars.get(*k) {
                            self.pb.vars.insert(k.to_string(), json!(v));
                        }
                    }
                    self.pb_start_auto();
                }
                Event::StopAuto => {
                    self.pb_auto = None;
                    self.pb.auto = None;
                    self.pb_send(0.0, 0.0);
                }
                Event::Say(k) => {
                    crate::copilot::say(&k);
                    if let Some(l) = self.gc.log.last() {
                        let t = format!("Ground: {}", l.1);
                        self.show(&t);
                    }
                }
            }
        }
        if before != (self.gc.log.len(), self.gc.phase.clone(), self.gc.present, self.gc.coming()) && self.tab == "pushback" {
            self.dirty = true;
        }
    }

    pub fn touch(&mut self) {
        self.dirty = true;
    }

    /// Names the Ground Services page reads, for the host to fill `ground_vars`.
    pub fn ground_var_names(&self) -> Vec<String> {
        if self.tab != "ground" {
            return Vec::new();
        }
        let mut out: Vec<String> = ["A32NX_AIRCRAFT_PRESET_LOAD", "A32NX_AIRCRAFT_PRESET_LOAD_PROGRESS", "A32NX_AIRCRAFT_PRESET_LOAD_EXPEDITE", "A32NX_ELEC_AC_1_BUS_IS_POWERED", "PUSHBACK ATTACHED"]
            .iter()
            .map(|s| s.to_string())
            .collect();
        out.extend(efb_pages::ground::GM_CHOCKS.iter().map(|c| format!("A32NX_WALKAROUND_CHOCKS_{}", c.to_uppercase())));
        out.extend((1..=4).map(|e| format!("A32NX_ENGINE_COWL_OPEN_{e}")));
        for g in ground_groups() {
            out.extend(g.fields.into_iter().map(|f| f.name));
        }
        out
    }

    fn ground_act(&mut self, arg: &str) {
        let (what, rest) = arg.split_once(':').unwrap_or((arg, ""));
        let cmd = |me: &mut Self, c: &str| {
            me.study_action(json!({ "kind": "command", "command": c }));
        };
        let on = |me: &Self, k: &str| me.ground_vars.get(k).and_then(Value::as_f64).unwrap_or(0.0) > 0.5;
        match what {
            "preset" => {
                let id: u64 = rest.parse().unwrap_or(0);
                if self.study_action(json!({ "kind": "loadAircraftPreset", "id": id })) && id > 0 {
                    self.show("Loading the aircraft state");
                }
            }
            "chocks" => {
                let want = !efb_pages::ground::GM_CHOCKS.iter().all(|c| on(self, &format!("A32NX_WALKAROUND_CHOCKS_{}", c.to_uppercase())));
                for c in efb_pages::ground::GM_CHOCKS {
                    if on(self, &format!("A32NX_WALKAROUND_CHOCKS_{}", c.to_uppercase())) != want {
                        cmd(self, &format!("fbw/walkaround/chocks_{c}_toggle"));
                    }
                }
            }
            "view" => self.gs_view = rest.to_string(),
            // The command keeps the handle interlock: a passenger door still
            // needs the cabin depressurised, as the page's own hint says.
            "door" => cmd(self, &format!("fbw/door/{rest}/toggle")),
            "cowl" => cmd(self, &format!("fbw/engine/cowl_{rest}_toggle")),
            "svc" => match rest {
                "gpu" => cmd(self, "fbw/efb/ground/gpu"),
                "asu" | "pca" | "water" | "lav" | "clean" | "deice" => cmd(self, &format!("fbw/gse/{rest}/toggle")),
                key => {
                    let places: &[&str] = match key {
                        "cat_main" => &["cat_m2r"],
                        "cat_upper" => &["udcat_u1r"],
                        "hold_fwd" => &["ldcl_fwd", "uld_fwd"],
                        "hold_aft" => &["ldcl_aft", "uld_aft"],
                        "hold_bulk" => &["belt_bulk", "bag_tractor", "bulk_cart"],
                        "fuel_hydrant" => &["fuel_hydrant"],
                        "fuel_tanker" => &["fuel_tanker"],
                        "stairs_m1l" => &["stairs_m1l"],
                        "stairs_m2l" => &["stairs_m2l"],
                        "stairs_u1l" => &["stairs_u1l"],
                        _ => &[],
                    };
                    let present: Vec<&str> = places.iter().copied().filter(|p| matches!(self.gse.get(&format!("place/{p}/state")).copied().unwrap_or(0.0) as i64, 1 | 2)).collect();
                    for p in if present.is_empty() { places.to_vec() } else { present } {
                        cmd(self, &format!("fbw/gse/place/{p}/toggle"));
                    }
                }
            },
            "lpload" => {
                let id: u64 = rest.parse().unwrap_or(0);
                self.study_action(json!({ "kind": "lightingPreset", "op": "load", "id": id }));
            }
            "lpsave" => {
                let id: u32 = rest.parse().unwrap_or(0);
                if self.lp_armed == id {
                    self.lp_armed = 0;
                    if self.study_action(json!({ "kind": "lightingPreset", "op": "save", "id": id })) {
                        self.show("Lighting saved");
                    }
                } else {
                    self.lp_armed = id;
                }
            }
            "slides" => self.show("Slides are repacked by the maintenance crew between flights"),
            _ => {}
        }
    }

    fn pb_start_auto(&mut self) {
        let hdg = self.pb_var("PLANE HEADING DEGREES TRUE");
        let pos = (self.pb_var("PLANE LATITUDE"), self.pb_var("PLANE LONGITUDE"));
        let plan = self.pb.plan.clone();
        let pace = match plan.pace.as_str() {
            "SLOW" => 0.22,
            "FAST" => 0.45,
            _ => 0.32,
        };
        let straight = |dist: f64, speed: f64| PushStep { turn: false, dist, angle: 0.0, tail_left: false, speed };
        let mut steps = Vec::new();
        if plan.dir == "STRAIGHT" {
            steps.push(straight(plan.after.max(10.0), -pace));
        } else {
            steps.push(straight(12.0, -pace));
            steps.push(PushStep { turn: true, dist: 0.0, angle: plan.angle, tail_left: plan.dir == "LEFT", speed: -pace });
            if plan.after > 0.0 {
                steps.push(straight(plan.after, -pace));
            }
        }
        if plan.pull > 0.0 {
            steps.push(straight(plan.pull, pace * 0.8));
        }
        self.pb_auto = Some(AutoPush { steps, i: 0, hdg, pos });
        self.pb.auto = Some((0, self.pb_auto.as_ref().map_or(0, |a| a.steps.len())));
    }

    fn pb_auto_tick(&mut self) {
        let Some(mut a) = self.pb_auto.take() else { return };
        if self.pb_var("PUSHBACK ATTACHED") == 0.0 {
            self.pb_send(0.0, 0.0);
            return;
        }
        let hdg = self.pb_var("PLANE HEADING DEGREES TRUE");
        let pos = (self.pb_var("PLANE LATITUDE"), self.pb_var("PLANE LONGITUDE"));
        let Some(s) = a.steps.get(a.i).cloned() else {
            self.pb_send(0.0, 0.0);
            return;
        };
        let done = if s.turn {
            let left = s.angle - pb_turned(a.hdg, hdg).abs();
            let h = if s.tail_left { -1.0 } else { 1.0 } * (left / 25.0).clamp(0.25, 1.0);
            self.pb_send(s.speed * if left < 15.0 { 0.7 } else { 1.0 }, h);
            left <= 1.5
        } else {
            let drift = pb_turned(a.hdg, hdg);
            self.pb_send(s.speed, (drift * 0.08 * if s.speed < 0.0 { 1.0 } else { -1.0 }).clamp(-0.3, 0.3));
            pb_dist(a.pos, pos) >= s.dist
        };
        if done {
            a.i += 1;
            a.hdg = hdg;
            a.pos = pos;
            if a.i >= a.steps.len() {
                self.pb_send(0.0, 0.0);
                return;
            }
        }
        self.pb_auto = Some(a);
    }

    fn pb_act(&mut self, arg: &str) {
        match arg {
            "tug" => {
                self.study_action(json!({ "kind": "command", "command": "fbw/pushback/toggle" }));
            }
            "stop" => {
                self.pb_auto = None;
                self.pb.auto = None;
                self.pb_send(0.0, 0.0);
            }
            "go" => {
                if self.pb_var("PUSHBACK ATTACHED") != 0.0 && self.pb_var("A32NX_PARK_BRAKE_LEVER_POS") < 0.5 {
                    self.pb_start_auto();
                }
            }
            "pad" => {}
            _ => {
                let Some((key, v)) = arg.split_once(':') else { return };
                let plan = &mut self.pb.plan;
                match key {
                    "dir" => plan.dir = v.to_string(),
                    "pace" => plan.pace = v.to_string(),
                    "angle" => plan.angle = v.parse().unwrap_or(plan.angle),
                    "after" => plan.after = v.parse().unwrap_or(plan.after),
                    "pull" => plan.pull = v.parse().unwrap_or(plan.pull),
                    _ => {}
                }
            }
        }
    }

    /// A page scroll moves the anchor of an open menu, so the menu goes (the dropdown's own list scrolls in place).
    fn scrolled_away(&mut self, id: &str) {
        if id != DROPDOWN_ID && (self.dropdown.is_some() || self.menu.is_some()) {
            self.dropdown = None;
            self.menu = None;
            self.dirty = true;
        }
    }

    fn tap_nothing(&mut self) {
        if self.dropdown.take().is_some() || self.menu.take().is_some() {
            self.dirty = true;
        }
        self.blur();
    }

    /// One X-Plane key callback; true when the EFB used it.
    pub fn key(&mut self, ch: u32, vkey: u32, flags: u32) -> bool {
        if self.locked {
            if flags & text::vk::UP_FLAG == 0 {
                self.locked = false;
                self.dirty = true;
            }
            return true;
        }
        if self.focus.is_none() {
            let open = self.dropdown.is_some() || self.menu.is_some();
            if open && flags & text::vk::UP_FLAG == 0 && (vkey == text::vk::ESCAPE || ch == 27) {
                self.dropdown = None;
                self.menu = None;
                self.dirty = true;
                return true;
            }
            return false;
        }
        let clip =self.backend.clipboard_get();
        let Some(k) = text::key_of(ch, vkey, flags, &move || clip.clone()) else { return true };
        self.edit_key(k);
        true
    }

    fn edit_key(&mut self, k: Key) {
        match self.edit.apply(k) {
            Outcome::Edited => {
                if self.focus == Some(Field::Search) {
                    self.search = self.edit.text.clone();
                }
                if self.focus == Some(Field::AtcSearch) {
                    self.atc.search = self.edit.text.clone();
                }
                if self.focus == Some(Field::MaintFilter) {
                    self.maint_view.filter = self.edit.text.clone();
                }
                if self.focus == Some(Field::DocsQuery) {
                    self.docs_state.query = self.edit.text.clone();
                }
                self.dirty = true;
            }
            Outcome::Moved => self.dirty = true,
            Outcome::Commit | Outcome::Release => {
                if self.focus == Some(Field::Modal) {
                    self.activate("modal:ok");
                } else {
                    self.blur();
                }
            }
            Outcome::Copy(t) => {
                self.backend.clipboard_set(&t);
                self.dirty = true;
            }
            Outcome::Nothing => {}
        }
    }

    fn field_value(&self, f: &Field) -> String {
        match f {
            Field::Setting(k) => self.setting(k),
            Field::Search => self.search.clone(),
            Field::FpUser => self.fp_user.clone(),
            Field::SavesName => self.saves_name.clone(),
            Field::Modal => String::new(),
            Field::FailSearch => self.fail_view.query.clone(),
            Field::AtcSearch => self.atc.search.clone(),
            Field::DiagNote => self.diag.note.clone(),
            Field::FsPick => self.fail_view.schedule.pick.clone(),
            Field::FsValue => self.fail_view.schedule.value.clone(),
            Field::MaintFilter => self.maint_view.filter.clone(),
            Field::DocsQuery => self.docs_state.query.clone(),
            Field::ChartsIcao => self.charts.icao.clone(),
            Field::MelQuery(id) => self.mel_search.get(id).map(|d| d.query.clone()).unwrap_or_default(),
            Field::Throttle(k) => self.thr_detent(k).map(|v| format!("{}", (v * 1000.0).round() / 1000.0)).unwrap_or_default(),
            Field::Perf(k) => k.split_once(':').and_then(|(kind, key)| if kind == "to" { &self.perf.to } else { &self.perf.ldg }.get(key).map(|v| if efb_pages::perf::is_weight(key) { self.weight_unit().show_field(v) } else { v.clone() })).unwrap_or_default(),
            Field::Efb(k) => efb_value(k).filter(|v| v.is_finite()).map(|v| format!("{}", efb_shown(k, v, self.weight_unit()).round() as i64)).unwrap_or_default(),
        }
    }

    fn focus_on(&mut self, f: Field) {
        if self.focus.as_ref() == Some(&f) {
            self.kb = true;
            self.dirty = true;
            return;
        }
        self.blur();
        let numeric = matches!(&f, Field::Setting(k) if self.item(k).is_some_and(|i| i.num.is_some())) || matches!(f, Field::Efb(_));
        let max = if f == Field::SavesName { Some(64) } else { None };
        self.edit = TextEdit::new(&self.field_value(&f), numeric, max);
        self.focus = Some(f);
        self.kb = true;
        self.backend.keyboard_capture(true);
        self.dirty = true;
    }

    fn blur(&mut self) {
        let Some(f) = self.focus.take() else { return };
        self.kb = false;
        self.backend.keyboard_capture(false);
        self.dirty = true;
        let t = self.edit.text.clone();
        match f {
            Field::Setting(k) => {
                let t = match self.item(&k).filter(|i| i.num.is_some()) {
                    Some(i) => match i.normalize(&t) {
                        Some(n) => n,
                        None => return,
                    },
                    None => t,
                };
                if t != self.setting(&k) {
                    self.commit_setting(&k, Value::String(t));
                }
            }
            Field::Search => self.search = t,
            Field::FpUser => self.fp_user = t.trim().to_string(),
            Field::SavesName => self.saves_name = t,
            Field::Modal => {}
            Field::FailSearch => self.fail_view.query = t,
            Field::AtcSearch => self.atc.search = t,
            Field::DiagNote => self.diag.note = t,
            Field::FsPick => self.fail_view.schedule.pick = t,
            Field::FsValue => self.fail_view.schedule.value = t,
            Field::DocsQuery => self.docs_state.query = t,
            Field::ChartsIcao => {
                self.charts.icao = t.trim().to_ascii_uppercase();
                self.charts_load();
            }
            Field::MaintFilter => {
                self.maint_view.filter = t.clone();
                if !t.trim().is_empty() && !self.maint_view.section.starts_with("mel:") {
                    let found = parse_json(&crate::study::web::mel_search_json(&format!("q={}", t.trim().replace('&', " ").replace(' ', "+"))))["items"].as_array().cloned().unwrap_or_default();
                    self.mel_items.insert("search".into(), found);
                    self.maint_view.section = "mel-search".into();
                    self.maint_view.filter.clear();
                }
            }
            Field::MelQuery(id) => {
                let found = parse_json(&crate::study::web::mel_search_json(&format!("q={}", t.trim().replace('&', " ").replace(' ', "+"))))["items"].as_array().cloned().unwrap_or_default();
                let d = self.mel_search.entry(id).or_default();
                d.query = t;
                d.selected = found.first().and_then(|x| x["id"].as_str()).map(str::to_string);
                d.results = found;
            }
            Field::Throttle(k) => {
                if let Ok(v) = t.trim().parse::<f64>() {
                    self.thr_set_detent(&k, v);
                }
            }
            Field::Perf(k) => {
                let t = t.trim().to_uppercase();
                let weight = k.split_once(':').is_some_and(|(_, key)| efb_pages::perf::is_weight(key));
                // Leaving a field as it was is not typing in it.
                if t != self.field_value(&Field::Perf(k.clone())) {
                    self.perf_set(&k, if weight { self.weight_unit().metric_field(&t) } else { t });
                    self.perf_typed(&k);
                }
            }
            Field::Efb(k) => {
                if let Ok(v) = t.trim().parse::<f64>() {
                    let v = if efb_weight(&k) { self.weight_unit().metric(v) } else { v };
                    self.study_action(json!({ "kind": "efbSet", "name": k, "value": v }));
                }
            }
        }
    }

    // ---- actions ----

    /// Runs what tapping an element with `data-act` = `act` does.
    pub fn activate(&mut self, act: &str) {
        self.dirty = true;
        let (kind, arg) = act.split_once(':').unwrap_or((act, ""));
        let was_open = self.dropdown.as_ref().map(|d| d.target.clone());
        if !matches!(kind, "kb" | "opt" | "menu" | "modal") {
            self.dropdown = None;
            self.menu = None;
        }
        if !matches!(kind, "kb" | "focus" | "modal") {
            self.blur();
        }
        match kind {
            "unlock" => self.locked = false,
            "wake" => self.sleep = false,
            "dismiss" => {}
            "sec" => {
                if let Some(s) = SECTIONS.iter().find(|s| s.0 == arg) {
                    self.go(s.2[0].1);
                }
            }
            "tab" => self.go(arg),
            "pc" => self.perf_act(arg, was_open.as_deref()),
            "chrono" => {
                let (run, start, acc) = self.chrono;
                self.chrono = match (run, acc > 0.0) {
                    (false, false) => (true, self.now_ms, 0.0),
                    (true, _) => (false, 0.0, acc + self.now_ms - start),
                    (false, true) => (false, 0.0, 0.0),
                };
            }
            "st-cat" => {
                self.category = arg.parse().unwrap_or(0);
                self.search.clear();
                if let Some(id) = self.scroller_with_class("st-list") {
                    self.scrolls.reset(&id);
                }
            }
            "st-view" => self.compact = arg == "list",
            "st-clear" => self.search.clear(),
            "st-restart" => {
                self.category = 0;
                self.search.clear();
                self.compact = false;
                self.raw = self.backend.load_settings();
            }
            "st-sleep" => self.sleep = true,
            "toggle" => {
                let Some(it) = self.item(arg).cloned() else { return };
                let v = match &it.bool {
                    Some(b) => {
                        let (on, off) = b.split_once(',').unwrap_or((b, ""));
                        Value::String(if self.setting(arg) == on { off } else { on }.to_string())
                    }
                    None => Value::Bool(self.setting(arg) != "true"),
                };
                self.commit_setting(arg, v);
            }
            "set" => {
                if let Some((k, v)) = arg.split_once('=') {
                    self.commit_setting(k, Value::String(v.to_string()));
                }
            }
            "chip" => {
                let Some((k, bit)) = arg.rsplit_once(':') else { return };
                let bit: u32 = bit.parse().unwrap_or(0);
                let mut f = self.setting(k).parse::<u32>().unwrap_or(0) ^ bit;
                if f & 3 == 3 {
                    f &= if bit == 2 { !1 } else { !2 };
                }
                if f & ((1 << 4) | (1 << 6)) == 0 {
                    f |= if bit == 1 << 6 { 1 << 4 } else { 1 << 6 };
                }
                if f & (1 << 4) == 0 {
                    f &= !(1 << 5);
                }
                self.commit_setting(k, Value::String(f.to_string()));
            }
            "basic" => {
                let d = self.table.defaults.get(arg).cloned().unwrap_or_default();
                self.commit_setting(arg, Value::String(d));
            }
            "select" => {
                if was_open.as_deref() != Some(arg) {
                    self.open_dropdown(arg);
                }
            }
            "opt" => {
                let Some((target, v)) = arg.rsplit_once('=') else { return };
                self.dropdown = None;
                if target == "zoom" {
                    self.zoom = v.to_string();
                } else if let Some(k) = target.strip_prefix("set:") {
                    self.commit_setting(k, Value::String(v.to_string()));
                } else if let Some(f) = target.strip_prefix("saves:") {
                    self.saves_setting(f, json!(v.parse::<f64>().unwrap_or(0.0)));
                } else if let Some(k) = target.strip_prefix("pc:") {
                    self.perf_set(k, v.to_string());
                } else if target == "fs:when" {
                    let s = &mut self.fail_view.schedule;
                    s.when = v.to_string();
                    s.value = if v == "phase" { "Cruise".into() } else { String::new() };
                } else if target == "fs:value" {
                    self.fail_view.schedule.value = v.to_string();
                } else if target == "charts:source" {
                    self.charts.source = v.to_string();
                    self.charts_load();
                } else if let Some(id) = target.strip_prefix("mel:pick:") {
                    self.mel_search.entry(id.to_string()).or_default().selected = Some(v.to_string());
                }
            }
            "focus" => {
                if let Some(f) = Field::parse(arg) {
                    self.focus_on(f);
                }
            }
            "kebab" => {
                let anchor = self.anchor_of(act);
                self.menu = Some((arg.to_string(), anchor));
            }
            "menu" => {
                self.menu = None;
                if let Some(k) = arg.strip_prefix("reset:") {
                    if let Some(d) = self.table.defaults.get(k).cloned() {
                        let ok = self.save(&[(k.to_string(), Value::String(d))]);
                        if ok {
                            self.show("Reset to default");
                        }
                    } else {
                        self.show("No default for this setting");
                    }
                } else if let Some(k) = arg.strip_prefix("copy:") {
                    self.backend.clipboard_set(k);
                }
            }
            "app" | "action" => {
                if let Some(m) = self.backend.app_action(arg) {
                    self.show(&m);
                }
            }
            "plugin" if arg == "repairAirframe" => {
                if self.study_action(json!({ "kind": arg })) {
                    self.show("Wings, tail and engine pylons repaired");
                }
            }
            "plugin" => {
                if self.armed.as_ref().map(|a| a.0.as_str()) != Some(arg) {
                    self.armed = Some((arg.to_string(), self.now_ms + ARM_MS));
                    self.show(if arg == "resetAirframe" { "New airframe also clears wear, hours, the MEL and the tech log" } else { "Clears failures and damage and restarts the systems" });
                    return;
                }
                self.armed = None;
                let r = self.backend.route("POST", "/study/action", &json!({ "kind": arg }).to_string());
                let failed = r.as_ref().is_some_and(|(s, _)| *s != 200);
                self.show(if failed { "Could not reset" } else { "Resetting: the systems restart and the start state is applied again" });
            }
            "fp-fetch" => self.fp_fetch(),
            "saves" => self.saves_act(arg),
            "efb" => self.efb_act(arg),
            "pb" => self.pb_act(arg),
            "gc" => self.gc.request(arg),
            "gs" => self.ground_act(arg),
            "fap" => self.fap_act(arg),
            "fail" => self.fail_act(arg),
            "fs" => self.fs_act(arg, was_open.as_deref()),
            "maint" => self.maint_act(arg),
            "docs" => self.docs_act(arg),
            "charts" => self.charts_act(arg, was_open.as_deref()),
            "chart" => self.chart_act(arg),
            "mel" => self.mel_act(arg, was_open.as_deref()),
            "thr" => self.thr_act(arg),
            "cargo" => self.cargo_act(arg),
            "atc" => self.atc_act(arg),
            "update" => self.update_check(),
            "diag" => self.diag_act(arg),
            "cb" => self.cb_act(arg),
            "comp" => self.comp_act(arg),
            "study" => self.study_act(arg),
            "modal" => self.modal_act(arg),
            "kb" => self.kb_act(arg),
            _ => {}
        }
    }

    fn study_action(&mut self, body: Value) -> bool {
        let r = self.backend.route("POST", "/study/action", &body.to_string());
        super::data::poke();
        match r {
            Some((200, _)) => true,
            Some((_, b)) => {
                let msg = parse_json(&b)["message"].as_str().unwrap_or("Not done").to_string();
                self.show(&msg);
                false
            }
            None => {
                self.show("Not available");
                false
            }
        }
    }

    fn efb_act(&mut self, arg: &str) {
        match arg {
            "board" => {
                let on = efb_value("payload/boarding_started") == Some(1.0);
                self.study_action(json!({ "kind": "efbSet", "name": "payload/boarding_started", "value": if on { 0.0 } else { 1.0 } }));
            }
            "deboard" => {
                self.study_action(json!({ "kind": "efbPress", "name": "payload/deboard" }));
            }
            "refuel" => {
                self.study_action(json!({ "kind": "efbPress", "name": "refuel/start_stop" }));
            }
            "simbrief" => {
                self.simbrief_load();
            }
            // The flight plan page's own button: take the OFP figures and start loading with them (#122).
            "loadnow" => {
                if self.simbrief_load() {
                    self.study_action(json!({ "kind": "efbSet", "name": "payload/boarding_started", "value": 1.0 }));
                    if efb_value("refuel/started") != Some(1.0) {
                        self.study_action(json!({ "kind": "efbPress", "name": "refuel/start_stop" }));
                    }
                }
            }
            other => {
                if let Some((name, v)) = other.rsplit_once(':') {
                    if let Ok(v) = v.parse::<f64>() {
                        self.study_action(json!({ "kind": "efbSet", "name": name, "value": v }));
                    }
                }
            }
        }
    }

    fn simbrief_load(&mut self) -> bool {
        let Some(ofp) = self.ofp.clone() else {
            self.show("Fetch the OFP on the Flight Plan page first");
            return false;
        };
        let f = |v: &Value| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).unwrap_or(0.0);
        let to_kg = if ofp["params"]["units"].as_str() == Some("lbs") { 0.453_592_37 } else { 1.0 };
        let w = &ofp["weights"];
        let body = json!({
            "kind": "loadSimbrief",
            "pax": f(&w["pax_count"]),
            "bags": f(&w["bag_count"]),
            "paxWeightKg": f(&w["pax_weight"]) * to_kg,
            "bagWeightKg": f(&w["bag_weight"]) * to_kg,
            "freightKg": f(&w["freight_added"]) * to_kg,
            "blockFuelKg": f(&ofp["fuel"]["plan_ramp"]) * to_kg,
        });
        let sent = self.study_action(body);
        if sent {
            self.show("Loading the SimBrief payload and fuel");
        }
        sent
    }

    fn fail_act(&mut self, arg: &str) {
        use efb_pages::failures::FailSel;
        let v = &mut self.fail_view;
        let mut parts = arg.splitn(3, ':');
        let (what, k, rest) = (parts.next().unwrap_or(""), parts.next().unwrap_or("").to_string(), parts.next().unwrap_or("").to_string());
        match what {
            "armed" => v.armed_only = !v.armed_only,
            "clear" => {
                let ids: Vec<u64> = failures_model().families.iter().flat_map(|f| f.units().filter(|u| u.active).map(|u| u.id).collect::<Vec<_>>()).collect();
                for id in ids {
                    self.study_action(json!({ "kind": "toggleFailure", "id": id }));
                }
            }
            "open" => {
                if !v.open.remove(&k) {
                    v.open.insert(k);
                }
            }
            "chapter" => v.chapter = if v.chapter == k { String::new() } else { k },
            "off" => {
                if let Ok(id) = k.parse::<u64>() {
                    self.study_action(json!({ "kind": "toggleFailure", "id": id }));
                }
            }
            "mode" | "units" | "unit" | "sev" | "arm" | "disarm" => {
                let model = failures_model();
                let Some(fam) = model.families.iter().find(|f| f.key == k) else { return };
                let sel = v.sel.entry(k.clone()).or_insert_with(|| FailSel { mode: fam.modes[0].0.clone(), ..Default::default() });
                if !fam.modes.iter().any(|(m, _)| *m == sel.mode) {
                    sel.mode = fam.modes[0].0.clone();
                }
                let members: Vec<efb_pages::failures::FailUnit> = fam.modes.iter().find(|(m, _)| *m == sel.mode).map(|(_, us)| us.clone()).unwrap_or_default();
                match what {
                    "mode" => {
                        sel.mode = rest;
                        sel.units.clear();
                    }
                    "units" => {
                        if members.iter().all(|u| sel.units.contains(&u.unit)) {
                            sel.units.clear();
                        } else {
                            sel.units = members.iter().map(|u| u.unit.clone()).collect();
                        }
                    }
                    "unit" => {
                        if !sel.units.remove(&rest) {
                            sel.units.insert(rest);
                        }
                    }
                    "sev" => sel.sev = rest.parse().unwrap_or(1.0),
                    _ => {
                        let sev = sel.sev;
                        let chosen: Vec<_> = members.iter().filter(|u| members.len() == 1 || sel.units.contains(&u.unit)).cloned().collect();
                        let arm = what == "arm";
                        for u in chosen {
                            if arm {
                                if sev < 1.0 {
                                    self.study_action(json!({ "kind": "setFailureMagnitude", "id": u.id, "magnitude": sev }));
                                } else if !u.active {
                                    self.study_action(json!({ "kind": "toggleFailure", "id": u.id }));
                                }
                            } else if u.active {
                                self.study_action(json!({ "kind": "toggleFailure", "id": u.id }));
                            }
                        }
                    }
                }
            }
            _ => {}
        }
    }

    fn cb_act(&mut self, arg: &str) {
        let (what, key) = arg.split_once(':').unwrap_or((arg, ""));
        match what {
            "chapter" => self.cb_view.section = if self.cb_view.section == key { String::new() } else { key.to_string() },
            "info" => {
                if let Some(i) = self.cb_view.open.iter().position(|o| o == key) {
                    self.cb_view.open.remove(i);
                } else {
                    self.cb_view.open.push(key.to_string());
                }
            }
            "reset-all" => {
                if self.study_action(json!({ "kind": "resetAllBreakers" })) {
                    self.show("Resetting every breaker");
                }
            }
            "toggle" => {
                let (source, id) = key.split_once(':').unwrap_or(("", key));
                let list = cached(Source::Breakers);
                let closed = list["breakers"].as_array().and_then(|l| {
                    l.iter().find(|c| c["id"].as_str().map(str::to_string).unwrap_or_else(|| c["id"].to_string()) == id && c["source"].as_str().unwrap_or("") == source)
                })
                .map(|c| c["closed"].as_bool().unwrap_or(true));
                let kind = if closed.unwrap_or(true) { "pullBreaker" } else { "resetBreaker" };
                self.study_action(json!({ "kind": kind, "id": id }));
            }
            _ => {}
        }
    }

    fn comp_act(&mut self, arg: &str) {
        let (what, key) = arg.split_once(':').unwrap_or((arg, ""));
        let list = || cached(Source::Components)["components"].as_array().cloned().unwrap_or_default();
        let find = |key: &str| {
            let (comp, param) = key.split_once('|').unwrap_or((key, ""));
            list().into_iter().find(|c| c["component"].as_str() == Some(comp) && c["param"].as_str().map(str::to_string).unwrap_or_else(|| c["param"].to_string()) == param)
        };
        let set = |me: &mut Self, c: &Value, fr: f64| {
            let h = c["healthy"].as_f64().unwrap_or(0.0);
            let (mx, mn) = (c["max"].as_f64().unwrap_or(h), c["min"].as_f64().unwrap_or(h));
            let limit = if (mx - h).abs() >= (mn - h).abs() { mx } else { mn };
            me.study_action(json!({ "kind": "setComponentParam", "component": c["component"], "param": c["param"], "value": h + (limit - h) * fr }));
        };
        match what {
            "system" => self.comp_view.section = if self.comp_view.section == key { String::new() } else { key.to_string() },
            "info" => {
                if let Some(i) = self.comp_view.open.iter().position(|o| o == key) {
                    self.comp_view.open.remove(i);
                } else {
                    self.comp_view.open.push(key.to_string());
                }
            }
            "refresh" => {}
            "restore-all" => {
                for c in list() {
                    if efb_pages::maint::comp_degradation(&c) > 1e-6 {
                        set(self, &c, 0.0);
                    }
                }
            }
            "restore" | "fail" => {
                if let Some(c) = find(key) {
                    set(self, &c, if what == "fail" { 1.0 } else { 0.0 });
                }
            }
            "set" => {
                let (k, fr) = key.rsplit_once(':').unwrap_or((key, "0"));
                if let Some(c) = find(k) {
                    set(self, &c, fr.parse().unwrap_or(0.0));
                }
            }
            _ => {}
        }
    }

    fn study_act(&mut self, arg: &str) {
        let (what, rest) = arg.split_once(':').unwrap_or((arg, ""));
        match what {
            "page" => self.study_view.selected = rest.parse::<f64>().unwrap_or(0.0) as usize,
            "physics" => self.study_view.physics = !self.study_view.physics,
            "command" => {
                self.study_action(json!({ "kind": "command", "command": rest }));
            }
            "toggleFailure" => {
                if let Ok(id) = rest.parse::<u64>() {
                    self.study_action(json!({ "kind": "toggleFailure", "id": id }));
                }
            }
            "serviceOxygen" => {
                if self.study_action(json!({ "kind": "serviceOxygen" })) {
                    self.show("Oxygen serviced");
                }
            }
            "" => self.study_view.group = None,
            group => {
                self.study_view.group = Some(group.to_string());
                self.study_view.selected = 0;
            }
        }
    }

    /// Names the study pages read, for the host to fill `study_vars` from.
    pub fn study_var_names(&self) -> Vec<String> {
        if self.tab != "study" {
            return Vec::new();
        }
        let mut out = std::collections::BTreeSet::new();
        fn walk(v: &Value, out: &mut std::collections::BTreeSet<String>) {
            match v {
                Value::Object(m) => {
                    for (k, x) in m {
                        if matches!(k.as_str(), "name" | "a" | "b" | "var") {
                            if let Some(n) = x.as_str() {
                                if n.contains(':') || n.contains('_') {
                                    out.insert(n.to_string());
                                }
                            }
                        }
                        walk(x, out);
                    }
                }
                Value::Array(a) => a.iter().for_each(|x| walk(x, out)),
                _ => {}
            }
        }
        walk(&cached(Source::Pages), &mut out);
        out.into_iter().collect()
    }

    fn go(&mut self, tab: &str) {
        if self.tab == tab {
            return;
        }
        self.tab = tab.to_string();
        self.scroll_zero_logged.clear();
        self.last_poll = f64::NEG_INFINITY;
        if tab == "flightplan" && self.fp_user.is_empty() {
            self.fp_user = self.setting("CONFIG_OVERRIDE_SIMBRIEF_USERID");
        }
        if tab == "status" && self.update.is_empty() {
            self.update_check();
        }
        if tab == "throttle" {
            self.thr = None;
            self.thr_at = f64::NEG_INFINITY;
        }
        if tab == "performance" && self.perf.to.get("icao").is_none_or(|i| i.is_empty()) && self.ofp.is_some() {
            self.perf_from_ofp();
            // Not asked for: today's weather replaces it when there is some.
            self.perf_sources.values_mut().filter(|s| **s == PerfSource::Picked).for_each(|s| *s = PerfSource::Auto);
        }
    }

    /// How far the scroller holding the failures list is scrolled.
    fn failures_scroll_top(&self) -> f64 {
        let nodes = self.nodes();
        let mut at = nodes.iter().position(|n| n.id.as_deref() == Some("failures-content"));
        while let Some(i) = at {
            if let Some(id) = &nodes[i].scroller {
                return self.scrolls.top(id);
            }
            at = nodes[i].parent;
        }
        0.0
    }

    fn scroller_with_class(&self, _class: &str) -> Option<String> {
        self.nodes().iter().find(|n| n.tag == "div" && n.scroller.is_some() && n.id.is_none()).and_then(|n| n.scroller.clone())
    }

    fn anchor_of(&self, act: &str) -> Option<Rect> {
        hit::find_act(self.nodes(), act).and_then(|i| self.rect_of(i))
    }

    fn select_options(&self, key: &str) -> Vec<(String, String)> {
        let rating_gp = self.setting("xphfbw.engineType") == "GP7200";
        self.item(key).and_then(|i| i.sel.clone()).unwrap_or_default().into_iter().filter(|(v, _)| key != "xphfbw.engineRating" || v.starts_with("GP") == rating_gp).collect()
    }

    /// `pc:` acts on the Performance page: tabs, option buttons, dropdowns, CALCULATE.
    fn perf_act(&mut self, arg: &str, was_open: Option<&str>) {
        if let Some(t) = arg.strip_prefix("tab:") {
            self.perf.tab = t.to_string();
        } else if let Some(k) = arg.strip_prefix("calc:") {
            if k == "to" {
                self.perf_weather_apply("to");
                self.perf.calc_to = true;
            } else {
                self.perf_weather_apply("ldg");
                self.perf.calc_ldg = true;
            }
        } else if arg == "ofp" {
            if !self.perf_from_ofp() {
                self.show("Load a SimBrief flight plan first");
            }
        } else if let Some(kind) = arg.strip_prefix("mfd:") {
            let r = if kind == "to" { self.perf_takeoff_from_mfd() } else { self.perf_landing_from_mfd() };
            self.show(&r.unwrap_or_else(|e| e));
        } else if let Some(kind) = arg.strip_prefix("send:") {
            let r = if kind == "to" { self.perf_takeoff_to_mfd() } else { self.perf_landing_to_mfd() };
            self.show(&r.unwrap_or_else(|e| e));
        } else if let Some(kind) = arg.strip_prefix("aircraft:") {
            self.perf_from_aircraft(kind);
        } else if let Some(kind) = arg.strip_prefix("metar:") {
            self.perf_from_metar(kind);
        } else if let Some((k, v)) = arg.split_once('=') {
            self.perf_set(k, v.to_string());
        } else {
            let target = format!("pc:{arg}");
            if was_open != Some(target.as_str()) {
                self.open_dropdown(&target);
            }
        }
    }

    /// `pcFromOfp`: airports, planned runways, weights and the METARs of the loaded OFP.
    fn perf_from_ofp(&mut self) -> bool {
        let Some(o) = self.ofp.clone() else { return false };
        let kg = !o["params"]["units"].as_str().is_some_and(|u| u.eq_ignore_ascii_case("lbs"));
        let tonnes = |v: &Value| {
            let n = v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok()))?;
            Some(format!("{}", ((if kg { n } else { n * 0.453_592 }) / 100.0).round() / 10.0))
        };
        for (kind, side, rwy, weight, metar, wkey) in [("to", "origin", "plan_rwy", "est_tow", "orig_metar", "tow"), ("ldg", "destination", "plan_rwy", "est_ldw", "dest_metar", "lw")] {
            let icao = o[side]["icao_code"].as_str().unwrap_or("").to_string();
            if !icao.is_empty() {
                self.perf_set(&format!("{kind}:icao"), icao);
            }
            if let Some(r) = o[side][rwy].as_str().filter(|r| !r.is_empty()) {
                self.perf_set(&format!("{kind}:rwy"), r.to_string());
            }
            if let Some(t) = tonnes(&o["weights"][weight]) {
                self.perf_set(&format!("{kind}:{wkey}"), t);
            }
            let raw = match &o["weather"][metar] {
                Value::Array(a) => a.iter().filter_map(Value::as_str).collect::<Vec<_>>().join(" "),
                v => v.as_str().unwrap_or("").to_string(),
            };
            self.perf_set_metar(kind, &raw);
        }
        self.show("Filled from the SimBrief OFP");
        true
    }

    /// `pcFromAircraft`: gross weight, CG, OAT, QNH and wind as the aircraft has them now.
    fn perf_from_aircraft(&mut self, kind: &str) {
        let v = self.perf_vars.clone();
        let get = |k: &str| v.get(k).copied().filter(|x| x.is_finite());
        if let Some(gw) = get("A32NX_AIRFRAME_GW").filter(|g| *g > 1000.0) {
            self.perf_set(&format!("{kind}:{}", if kind == "to" { "tow" } else { "lw" }), format!("{}", (gw / 100.0).round() / 10.0));
        }
        if let Some(cg) = get("A32NX_AIRFRAME_GW_CG_PERCENT_MAC").filter(|c| *c > 0.0) {
            self.perf_set(&format!("{kind}:cg"), format!("{}", (cg * 10.0).round() / 10.0));
        }
        // The air around the aircraft is not the weather at the destination.
        if kind == "ldg" && self.perf_weather.get("ldg").is_some_and(|(_, _, w)| w.is_some()) {
            return;
        }
        if let Some(t) = get("AMBIENT TEMPERATURE") {
            self.perf_set(&format!("{kind}:oat"), format!("{}", t.round()));
        }
        if let Some(q) = get("SEA LEVEL PRESSURE").filter(|q| *q > 800.0) {
            self.perf_set(&format!("{kind}:qnh"), format!("{}", q.round()));
        }
        if let Some(w) = get("AMBIENT WIND VELOCITY") {
            self.perf_set(&format!("{kind}:wspd"), format!("{}", w.round()));
            let dir = self.perf_magnetic(kind, get("AMBIENT WIND DIRECTION").unwrap_or(0.0));
            self.perf_set(&format!("{kind}:wdir"), dir);
        }
        if v.is_empty() {
            self.show("Aircraft data not available yet");
        }
    }

    pub(super) fn perf_set_metar(&mut self, kind: &str, metar: &str) {
        for (k, v) in metar_fields(metar) {
            let v = match v.parse::<f64>() {
                Ok(dir) if k == "wdir" => self.perf_magnetic(kind, dir),
                _ => v,
            };
            self.perf_set(&format!("{kind}:{k}"), v);
        }
    }

    /// A true wind direction as the page and the MFD take it: magnetic at the chosen airport.
    fn perf_magnetic(&self, kind: &str, true_dir: f64) -> String {
        let airport = if kind == "to" { &self.perf.airport_to } else { &self.perf.airport_ldg };
        let variation = airport.as_ref().and_then(|a| a["mag_var"].as_f64()).unwrap_or(0.0);
        format!("{}", (true_dir - variation).round().rem_euclid(360.0))
    }

    fn fms(&mut self) -> Result<fms_host::Snapshot, String> {
        self.backend.fms_snapshot().ok_or_else(|| "The MFD is not running yet".into())
    }

    /// The runway of the MFD's plan and what the plan shortens it by. Says what it filled in.
    fn perf_mfd_runway(&mut self, kind: &str, airport: &str, runway: Option<&str>, shift_m: Option<f64>) -> String {
        self.perf_set(&format!("{kind}:icao"), airport.to_string());
        // An override belongs to the runway it was typed for.
        self.perf_set(&format!("{kind}:{}", if kind == "to" { "tora" } else { "lda" }), String::new());
        let Some(runway) = runway else { return format!("{airport} (pick the runway: the MFD has none yet)") };
        self.perf_set(&format!("{kind}:rwy"), runway.to_string());
        let ap = if kind == "to" { &self.perf.airport_to } else { &self.perf.airport_ldg };
        let length = ap.as_ref().and_then(|a| a["runways"].as_array()).and_then(|r| r.iter().find(|r| r["id"] == runway)).and_then(|r| r["tora_m"].as_f64());
        if let (Some(shift), Some(length)) = (shift_m, length) {
            self.perf_set(&format!("{kind}:tora"), format!("{}", (length - shift).max(1.0).round()));
            return format!("{airport} {runway} with the T.O SHIFT");
        }
        format!("{airport} {runway}")
    }

    fn perf_takeoff_from_mfd(&mut self) -> Result<String, String> {
        let i = efb_perf::takeoff_inputs(&self.fms()?)?;
        let mut got = vec![self.perf_mfd_runway("to", &i.airport, i.runway.as_deref(), i.shift_m)];
        if let Some(kg) = i.weight_kg {
            self.perf_set("to:tow", tenth(kg / 1000.0));
            got.push("TOW".into());
        }
        if let Some(cg) = i.cg_percent {
            self.perf_set("to:cg", tenth(cg));
            got.push("CG".into());
        }
        if let Some(p) = i.packs {
            self.perf_set("to:packs", if p == TakeoffPacks::On { "ON" } else { "OFF" }.into());
            got.push("packs".into());
        }
        if let Some((_, text)) = i.anti_ice.and_then(|a| ANTI_ICE.iter().find(|(x, _)| *x == a)) {
            self.perf_set("to:ai", text.to_string());
            got.push("anti-ice".into());
        }
        Ok(format!("From the MFD: {}", got.join(", ")))
    }

    fn perf_landing_from_mfd(&mut self) -> Result<String, String> {
        let i = efb_perf::landing_inputs(&self.fms()?)?;
        let mut got = vec![self.perf_mfd_runway("ldg", &i.airport, i.runway.as_deref(), None)];
        let mut missing = Vec::new();
        for (key, value, name) in [("lw", i.weight_kg.map(|kg| kg / 1000.0), "LW"), ("cg", i.cg_percent, "CG")] {
            let list = if value.is_some() { &mut got } else { &mut missing };
            list.push(name.into());
            if let Some(v) = value {
                self.perf_set(&format!("ldg:{key}"), tenth(v));
            }
        }
        // Weather this page filled in and sent earlier is not the pilot's: the page has it newer.
        // (An inHg entry comes back within a hundredth, under half a hectopascal.)
        let new = |k: &str, v: Option<f64>| v.filter(|v| self.perf_sent.get(k).is_none_or(|s| (s - v).abs() >= 0.5));
        let mut weather = [("wdir", new("wdir", i.wind_direction)), ("wspd", new("wspd", i.wind_speed_kt)), ("oat", new("oat", i.temperature_c)), ("qnh", new("qnh", i.qnh_hpa))];
        if weather[0].1.is_some() || weather[1].1.is_some() {
            (weather[0].1, weather[1].1) = (i.wind_direction, i.wind_speed_kt);
        }
        for ((key, value), (_, name)) in weather.into_iter().zip(PERF_WEATHER) {
            let Some(v) = value else { continue };
            if got.last().map(String::as_str) != Some(name) {
                got.push(name.into());
            }
            self.perf_set(&format!("ldg:{key}"), tenth(v));
        }
        self.perf_set("ldg:conf", if i.conf3 { "3" } else { "FULL" }.into());
        let missing = if missing.is_empty() { String::new() } else { format!(". Not in the MFD yet: {}", missing.join(", ")) };
        Ok(format!("From the MFD: {}{missing}", got.join(", ")))
    }

    fn perf_takeoff_to_mfd(&mut self) -> Result<String, String> {
        let v = self.perf_view();
        let (p, r) = efb_pages::perf::takeoff_result(&v)?;
        if p.rw.is_none() {
            return Err("Not sent: pick the runway first".into());
        }
        if !r.ok {
            return Err("Not sent: this takeoff is not permitted".into());
        }
        if p.derate_pct != 0.0 {
            return Err("Not sent: the MFD does not take a derated takeoff yet. Use FLEX or TOGA".into());
        }
        let get = |k: &str| v.to.get(k).map(String::as_str).unwrap_or_default();
        let result = efb_perf::TakeoffResult {
            airport: get("icao").to_string(),
            runway: get("rwy").to_string(),
            v1: r.v1,
            vr: r.vr,
            v2: r.v2,
            flaps: match r.conf.as_str() {
                "1+F" => 1,
                "2" => 2,
                _ => 3,
            },
            flex_c: r.flex,
            cg_percent: efb_pages::perf::pc_num(get("cg"), 33.0),
            packs: if get("packs") == "ON" { TakeoffPacks::On } else { TakeoffPacks::OffApu },
            anti_ice: ANTI_ICE.iter().find(|(_, t)| *t == get("ai")).map_or(TakeoffAntiIce::Off, |(a, _)| *a),
        };
        let commands = efb_perf::send_takeoff(&self.fms()?, &result)?;
        let thrust = r.flex.map_or("TOGA".to_string(), |f| format!("FLEX {f}"));
        Ok(self.perf_send(commands, format!("V1 {}, VR {}, V2 {}, CONF {}, {thrust}, THS FOR {}%", r.v1, r.vr, r.v2, r.conf, tenth(result.cg_percent))))
    }

    fn perf_landing_to_mfd(&mut self) -> Result<String, String> {
        let v = self.perf_view();
        let (p, r) = efb_pages::perf::landing_result(&v)?;
        let get = |k: &str| v.ldg.get(k).map(String::as_str).unwrap_or_default();
        // Only what was filled in: a default is not the weather.
        let known = |k: &str| self.perf.ldg.get(k).map(|t| efb_pages::perf::pc_num(t, f64::NAN)).filter(|v| v.is_finite());
        let Some(heading) = p.rw.as_ref().and_then(|r| r["heading"].as_f64()) else { return Err("Not sent: pick the runway first".into()) };
        let result = efb_perf::LandingResult {
            airport: get("icao").to_string(),
            runway: get("rwy").to_string(),
            // The calculation takes a wind without a direction along the runway.
            wind: known("wspd").map(|speed| (known("wdir").unwrap_or(heading), speed)),
            temperature_c: known("oat"),
            qnh_hpa: known("qnh"),
            conf3: p.conf == "3",
            vapp: r.vapp,
        };
        let commands = efb_perf::send_landing(&self.fms()?, &result)?;
        let values = [("wdir", result.wind.map(|w| w.0.round().rem_euclid(360.0))), ("wspd", result.wind.map(|w| w.1)), ("oat", result.temperature_c), ("qnh", result.qnh_hpa)];
        for (key, value) in values {
            match value.filter(|_| self.perf_sources.get(&format!("ldg:{key}")) == Some(&PerfSource::Auto)) {
                Some(v) => self.perf_sent.insert(key.into(), v),
                None => self.perf_sent.remove(key),
            };
        }
        let (mut sent, mut left) = (vec![format!("VAPP {}, CONF {}", r.vapp, p.conf)], Vec::new());
        for (name, has) in [("wind", result.wind.is_some()), ("OAT", result.temperature_c.is_some()), ("QNH", result.qnh_hpa.is_some())] {
            if has { sent.push(name.into()) } else { left.push(name) }
        }
        let done = self.perf_send(commands, sent.join(", "));
        Ok(if left.is_empty() { done } else { format!("{done}. Left out, not known: {}", left.join(", ")) })
    }

    fn perf_send(&mut self, commands: Vec<fms_host::HostCommand>, what: String) -> String {
        if commands.is_empty() {
            return "The MFD already has this result".into();
        }
        self.backend.fms_send(commands);
        format!("Sent to the MFD: {what}. Check its PERF page")
    }

    /// The Performance page's inputs over their defaults.
    pub(super) fn perf_view(&self) -> efb_pages::perf::PerfView {
        let mut v = self.perf.clone();
        v.unit = self.weight_unit();
        let mut to = efb_pages::perf::initial("to");
        to.extend(std::mem::take(&mut v.to));
        let mut ldg = efb_pages::perf::initial("ldg");
        ldg.extend(std::mem::take(&mut v.ldg));
        let mut applied = Default::default();
        efb_pages::perf::operator_defaults(&mut to, &mut ldg, &mut applied, &v.settings, &self.table.defaults);
        v.to = to;
        v.ldg = ldg;
        v.weather_to = self.perf_weather_note("to");
        v.weather_ldg = self.perf_weather_note("ldg");
        v
    }

    fn perf_side(&self, kind: &str) -> (&std::collections::BTreeMap<String, String>, Option<&Value>) {
        if kind == "to" { (&self.perf.to, self.perf.airport_to.as_ref()) } else { (&self.perf.ldg, self.perf.airport_ldg.as_ref()) }
    }

    /// The airports whose weather is missing or a minute old. The host answers with [`Self::perf_weather_in`].
    pub fn perf_weather_due(&mut self, now_ms: f64) -> Vec<(&'static str, PerfAirport)> {
        let mut out = Vec::new();
        for kind in ["to", "ldg"] {
            let (side, airport) = self.perf_side(kind);
            let icao = side.get("icao").cloned().unwrap_or_default();
            let Some((lat, lon)) = airport.and_then(|a| a["lat"].as_f64().zip(a["lon"].as_f64())) else { continue };
            let elevation_ft = airport.and_then(|a| a["elevation_ft"].as_f64()).unwrap_or(0.0);
            if self.perf_weather.get(kind).is_some_and(|(i, at, _)| *i == icao && now_ms - at < PERF_WEATHER_EVERY_MS) {
                continue;
            }
            // Until the answer, what came before for this airport stands.
            let before = self.perf_weather.remove(kind).filter(|(i, ..)| *i == icao).and_then(|(.., w)| w);
            self.perf_weather.insert(kind, (icao.clone(), now_ms, before));
            out.push((kind, PerfAirport { icao, lat, lon, elevation_ft }));
        }
        out
    }

    /// The weather for an airport, or `None` when X-Plane has none there. A shown result keeps
    /// the weather it was calculated with; the next CALCULATE takes this one.
    pub fn perf_weather_in(&mut self, kind: &'static str, icao: &str, weather: Option<PerfWeather>) {
        let Some(entry) = self.perf_weather.get_mut(kind).filter(|(i, ..)| i == icao) else { return };
        if weather.is_some() {
            entry.2 = weather;
        }
        if !(if kind == "to" { self.perf.calc_to } else { self.perf.calc_ldg }) {
            self.perf_weather_apply(kind);
        }
        self.dirty = true;
    }

    /// Fills in the weather inputs nobody chose a value for.
    fn perf_weather_apply(&mut self, kind: &'static str) {
        let icao = self.perf_side(kind).0.get("icao").cloned().unwrap_or_default();
        let Some(weather) = self.perf_weather.get(kind).filter(|(i, ..)| *i == icao).and_then(|(.., w)| w.clone()) else { return };
        let chosen = |k: &str| matches!(self.perf_sources.get(&format!("{kind}:{k}")), Some(PerfSource::Typed | PerfSource::Picked));
        let wind_chosen = chosen("wdir") || chosen("wspd");
        let free: Vec<_> = weather.fields.into_iter().filter(|(k, _)| if name_of(k) == "wind" { !wind_chosen } else { !chosen(k) }).collect();
        for (k, v) in free {
            let v = match v.parse::<f64>() {
                Ok(dir) if k == "wdir" => self.perf_magnetic(kind, dir),
                _ => v,
            };
            let key = format!("{kind}:{k}");
            if self.perf_side(kind).0.get(k) != Some(&v) {
                self.perf_set(&key, v);
            }
            self.perf_sources.insert(key, PerfSource::Auto);
        }
    }

    /// An input the pilot typed. An emptied weather field is handed back to the automatic weather.
    fn perf_typed(&mut self, k: &str) {
        let Some((kind, key)) = k.split_once(':').filter(|(_, key)| !name_of(key).is_empty()) else { return };
        let kind = if kind == "to" { "to" } else { "ldg" };
        if self.perf_side(kind).0.get(key).is_some_and(|v| !v.is_empty()) {
            self.perf_sources.insert(k.into(), PerfSource::Typed);
        } else {
            self.perf_forget(kind, key);
            self.perf_weather_apply(kind);
        }
    }

    fn perf_forget(&mut self, kind: &str, key: &str) {
        self.perf_sources.remove(&format!("{kind}:{key}"));
        if kind == "to" { &mut self.perf.to } else { &mut self.perf.ldg }.remove(key);
    }

    /// Under the page's weather: where it is from, or which of it is still a default.
    fn perf_weather_note(&self, kind: &str) -> String {
        let (side, airport) = self.perf_side(kind);
        let icao = side.get("icao").map(String::as_str).unwrap_or_default();
        if icao.is_empty() || airport.is_none_or(|a| a.get("error").is_some()) {
            return String::new();
        }
        let missing: Vec<&str> = PERF_WEATHER.iter().filter(|(k, _)| *k != "wdir" && side.get(*k).is_none_or(|v| v.is_empty())).map(|(_, name)| *name).collect();
        if !missing.is_empty() {
            return format!("No weather for {icao}: {} at default values, not sent to the MFD", missing.join(", "));
        }
        let auto = PERF_WEATHER.iter().any(|(k, _)| self.perf_sources.get(&format!("{kind}:{k}")) == Some(&PerfSource::Auto));
        self.perf_weather.get(kind).filter(|(i, ..)| auto && i == icao).and_then(|(.., w)| w.as_ref()).map(|w| w.source.clone()).unwrap_or_default()
    }

    /// `pcFromMetar`: asks VATSIM for the airport's METAR; [`Self::perf_metar_loaded`] fills it in.
    fn perf_from_metar(&mut self, kind: &str) {
        let side = if kind == "to" { &self.perf.to } else { &self.perf.ldg };
        let icao = side.get("icao").map(|s| s.trim().to_ascii_uppercase()).unwrap_or_default();
        if icao.len() != 4 {
            self.show("Enter the airport first");
            return;
        }
        self.show(&format!("Asking for the {icao} METAR\u{2026}"));
        self.metar_pending = Some((kind.to_string(), icao.clone(), format!("https://metar.vatsim.net/{icao}")));
    }

    fn perf_metar_loaded(&mut self, kind: &str, icao: &str, status: u16, body: &str) {
        self.dirty = true;
        let metar = body.lines().map(str::trim).find(|l| l.starts_with(icao)).unwrap_or("").to_string();
        if status != 200 || metar.is_empty() {
            self.show(&format!("No METAR for {icao}"));
            return;
        }
        self.perf_set_metar(kind, &metar);
        let wet = metar_wet(&metar);
        let cond = if kind == "to" { ("cond", "DRY", "WET") } else { ("cond", "6 DRY", "5 GOOD") };
        let side = if kind == "to" { &self.perf.to } else { &self.perf.ldg };
        if wet && side.get(cond.0).map(String::as_str) == Some(cond.1) {
            self.perf_set(&format!("{kind}:{}", cond.0), cond.2.to_string());
        }
        let words: Vec<&str> = metar.split_whitespace().skip(1).take(2).collect();
        self.show(&format!("{icao} {}: wind, OAT and QNH set{}", words.join(" "), if wet { ", runway wet" } else { "" }));
    }

    /// `loadCharts`: the AMDB Bridge's charts, the pilot's own files or the FAA's d-TPP, off the flight loop.
    fn charts_load(&mut self) {
        let icao = self.charts.icao.trim().to_ascii_uppercase();
        if icao.len() != 4 {
            self.charts.state = "Enter a four-letter ICAO code".into();
            return;
        }
        let source = self.charts.source.clone();
        self.charts.state = match source.as_str() {
            "faa" => format!("Loading FAA charts for {icao}\u{2026}"),
            "local" => format!("Reading Documents/Charts/{icao}\u{2026}"),
            _ => format!("Asking the AMDB Bridge for {icao}\u{2026}"),
        };
        let (tx, rx) = std::sync::mpsc::channel();
        let job = move || {
            let v = if source == "amdb" {
                let (status, body) = crate::oans::plugin::charts_index(&icao);
                let v: Value = serde_json::from_str(&body).unwrap_or(Value::Null);
                if status == 200 { v } else { json!({ "error": v["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("the plugin replied {status}")) }) }
            } else {
                let (_, body) = crate::oit_files::route("GET", "/oit/charts", &format!("source={source}&icao={icao}"), "").unwrap_or((404, "{}".into()));
                serde_json::from_str(&body).unwrap_or(Value::Null)
            };
            let _ = tx.send(json!({ "icao": icao, "data": v }));
        };
        if let Ok(handle) = std::thread::Builder::new().name("fbw-efb-charts".into()).spawn(job) {
            crate::shutdown::register(handle);
            self.charts_rx = Some(rx);
        }
    }

    /// The sheet the Charts page wants: its key, url, page and whether to darken it.
    fn chart_wanted(&self) -> Option<(String, String, usize, bool)> {
        let c = self.charts.current.and_then(|i| self.charts.list.get(i))?;
        let ne = |v: &Option<String>| v.clone().filter(|s| !s.is_empty());
        let night_url = if self.charts.night && ne(&c.url).is_none() { ne(&c.image_night_url) } else { None };
        let dark = self.charts.night && night_url.is_none();
        let url = ne(&c.url).or(night_url).or_else(|| ne(&c.image_day_url))?;
        Some((format!("{url}#{}#{dark}", self.chart_page), url, self.chart_page, dark))
    }

    /// Draws the wanted sheet off the flight loop and takes it in when it is done.
    fn chart_tick(&mut self) {
        if let Some((key, rx)) = &self.chart_job {
            if let Ok(r) = rx.try_recv() {
                self.chart_sheet = Some((key.clone(), r));
                self.chart_job = None;
                self.chart_clamp();
                self.dirty = true;
            }
        }
        let Some((key, url, page, dark)) = self.chart_wanted() else { return };
        if self.chart_sheet.as_ref().is_some_and(|s| s.0 == key) || self.chart_job.as_ref().is_some_and(|j| j.0 == key) {
            return;
        }
        let (tx, rx) = std::sync::mpsc::channel();
        let job = move || {
            let (dir, _) = super::chart::cache();
            let _ = tx.send(super::chart::fetch_cached(&url).and_then(|b| super::chart::sheet(&b, page, dark, &dir)));
        };
        if let Ok(handle) = std::thread::Builder::new().name("fbw-efb-chart".into()).spawn(job) {
            crate::shutdown::register(handle);
            self.chart_job = Some((key, rx));
            self.dirty = true;
        }
    }

    fn chart_shown(&self) -> Option<&super::chart::Sheet> {
        let key = self.chart_wanted()?.0;
        self.chart_sheet.as_ref().filter(|s| s.0 == key).and_then(|s| s.1.as_ref().ok())
    }

    fn chart_stage(&self) -> Rect {
        self.anchor_of("chart:pan").filter(|r| r.w > 0.0 && r.h > 0.0).unwrap_or(Rect { x: 0.0, y: 0.0, w: 1000.0, h: 700.0 })
    }

    /// Where the sheet sits on the stage: as wide as the stage at 100 %, centred when narrower, panned within its edges.
    fn chart_place(&self, stage: &Rect, s: &super::chart::Sheet) -> (f64, f64, f64, f64) {
        let w = stage.w * self.chart_zoom;
        let h = w * s.height as f64 / s.width.max(1) as f64;
        let x = if w <= stage.w { (stage.w - w) / 2.0 } else { self.chart_pan.0.clamp(stage.w - w, 0.0) };
        let y = if h <= stage.h { 0.0 } else { self.chart_pan.1.clamp(stage.h - h, 0.0) };
        (x, y, w, h)
    }

    fn chart_clamp(&mut self) {
        if let Some(s) = self.chart_shown().cloned() {
            let (x, y, _, _) = self.chart_place(&self.chart_stage(), &s);
            self.chart_pan = (x, y);
        }
    }

    /// Zooms about the middle of the stage.
    fn chart_zoom_to(&mut self, z: f64) {
        let z = z.clamp(0.5, 4.0);
        let st = self.chart_stage();
        let k = z / self.chart_zoom;
        let (cx, cy) = (st.w / 2.0, st.h / 2.0);
        self.chart_pan = (cx - (cx - self.chart_pan.0) * k, cy - (cy - self.chart_pan.1) * k);
        self.chart_zoom = z;
        self.chart_clamp();
        self.dirty = true;
    }

    /// The chart viewer: page and zoom tools over a stage the sheet is dragged around on.
    fn chart_view(&self, name: &str) -> Node {
        let wanted = self.chart_wanted().map(|w| w.0);
        let shown = self.chart_sheet.as_ref().filter(|s| Some(&s.0) == wanted.as_ref()).map(|s| &s.1);
        let btn = |t: &str, act: &str| Node::el("button", "small").attr("type", "button").act(act).text(t);
        let mut tools = Node::el("div", "row").style("gap:6px;align-items:center");
        if let Some(Ok(s)) = shown {
            if s.pages > 1 {
                tools = tools.child(btn("\u{2039}", "chart:prev")).child(Node::el("span", "label").text(&format!("{} / {}", s.page + 1, s.pages))).child(btn("\u{203a}", "chart:next"));
            }
        }
        tools = tools
            .child(btn("\u{2212}", "chart:zoom-out"))
            .child(Node::el("span", "label").style("min-width:52px;text-align:center").text(&format!("{}%", (self.chart_zoom * 100.0).round())))
            .child(btn("+", "chart:zoom-in"))
            .child(btn("Fit", "chart:fit"))
            .child(btn("Open", "chart:open"));
        let head = Node::el("div", "row")
            .style("justify-content:space-between;align-items:center;gap:8px;margin:0 0 8px")
            .child(Node::el("div", "label").style("flex:1;min-width:0;overflow:hidden;white-space:nowrap;text-overflow:ellipsis").text(name))
            .child(tools);
        let bg = if self.charts.night { "#111" } else { "#fff" };
        let mut stage = Node::new("div").style(&format!("position:relative;overflow:hidden;height:{CHART_STAGE_H}px;border-radius:6px;background:{bg}")).act("chart:pan");
        stage = match shown {
            Some(Ok(s)) => {
                let (x, y, w, h) = self.chart_place(&self.chart_stage(), s);
                let (_, prefix) = super::chart::cache();
                let file = s.file.file_name().and_then(|f| f.to_str()).unwrap_or_default();
                stage.child(Node::new("div").style(&format!("position:absolute;left:{x:.1}px;top:{y:.1}px;width:{w:.1}px;height:{h:.1}px;background-image:url(\"{prefix}{file}\");background-size:contain;background-repeat:no-repeat")))
            }
            Some(Err(e)) => stage.child(Node::el("div", "label").style("padding:20px;color:#e06060").text(e)),
            None => stage.child(Node::el("div", "label").style("padding:20px;color:#888").text("Drawing the chart\u{2026}")),
        };
        Node::new("div").id("charts-view").style("flex:1;min-width:0").child(head).child(stage)
    }

    fn charts_loaded(&mut self, v: Value) {
        self.dirty = true;
        let data = &v["data"];
        if let Some(e) = data["error"].as_str() {
            self.charts.state = e.to_string();
            self.charts.list.clear();
            self.charts.current = None;
            return;
        }
        let list = if data.is_array() { data.clone() } else { data["charts"].clone() };
        self.charts.list = serde_json::from_value(list).unwrap_or_default();
        self.charts.current = (!self.charts.list.is_empty()).then_some(0);
        self.charts.state = format!("{} charts for {}", self.charts.list.len(), v["icao"].as_str().unwrap_or(""));
    }

    fn charts_act(&mut self, arg: &str, was_open: Option<&str>) {
        self.dirty = true;
        match arg {
            "load" => self.charts_load(),
            "night" => self.charts.night = !self.charts.night,
            "source" => {
                if was_open != Some("charts:source") {
                    self.open_dropdown("charts:source");
                }
            }
            _ => {}
        }
    }

    /// A chart picked from the list, or opened beside X-Plane: a local file in its own viewer, a web chart in the browser.
    fn chart_act(&mut self, arg: &str) {
        self.dirty = true;
        if let Ok(i) = arg.parse::<usize>() {
            self.charts.current = Some(i).filter(|i| *i < self.charts.list.len());
            self.chart_page = 0;
            self.chart_zoom = 1.0;
            self.chart_pan = (0.0, 0.0);
            return;
        }
        match arg {
            "prev" | "next" => {
                let pages = self.chart_shown().map_or(1, |s| s.pages).max(1);
                let p = if arg == "prev" { self.chart_page.saturating_sub(1) } else { (self.chart_page + 1).min(pages - 1) };
                if p != self.chart_page {
                    self.chart_page = p;
                    self.chart_pan = (0.0, 0.0);
                }
                return;
            }
            "zoom-in" => return self.chart_zoom_to(self.chart_zoom * 1.25),
            "zoom-out" => return self.chart_zoom_to(self.chart_zoom / 1.25),
            "fit" => {
                self.chart_zoom = 1.0;
                self.chart_pan = (0.0, 0.0);
                return;
            }
            "open" => {}
            _ => return,
        }
        let Some(c) = self.charts.current.and_then(|i| self.charts.list.get(i)) else { return };
        let url = c.url.clone().or_else(|| if self.charts.night { c.image_night_url.clone() } else { None }).or_else(|| c.image_day_url.clone()).unwrap_or_default();
        let target = match url.strip_prefix("/oit/file?path=") {
            Some(rel) => crate::js_bridge::plugin_dir()
                .and_then(|p| Some(p.parent()?.parent()?.join("Documents").join(crate::oit_files::percent_decode(rel))))
                .map(|p| p.to_string_lossy().to_string())
                .unwrap_or_default(),
            None => url,
        };
        if target.is_empty() {
            self.show("This chart has no file to open");
            return;
        }
        let opener = if cfg!(windows) { "explorer" } else if cfg!(target_os = "macos") { "open" } else { "xdg-open" };
        match std::process::Command::new(opener).arg(&target).spawn() {
            Ok(_) => self.show("Opened beside X-Plane"),
            Err(e) => self.show(&format!("Could not open it: {e}")),
        }
    }

    /// The old Documents page: the tree, checklist ticks and folds, pins, search and zoom.
    fn docs_act(&mut self, arg: &str) {
        self.dirty = true;
        let (what, rest) = arg.split_once(':').unwrap_or((arg, ""));
        let st = &mut self.docs_state;
        let toggle = |set: &mut std::collections::BTreeSet<String>, k: &str| {
            if !set.remove(k) {
                set.insert(k.to_string());
            }
        };
        match what {
            "fold" => {
                if rest.starts_with("card:") || rest.contains('#') {
                    toggle(&mut st.folds, rest);
                } else {
                    toggle(&mut st.open, rest);
                }
            }
            "sel" => st.sel = rest.to_string(),
            "clear" => st.query.clear(),
            "pin" => match st.pins.iter().position(|p| p == rest) {
                Some(i) => {
                    st.pins.remove(i);
                }
                None => st.pins.push(rest.to_string()),
            },
            "zoom" => {
                let z = if rest == "in" { st.zoom + 0.1 } else { st.zoom - 0.1 };
                st.zoom = ((z * 10.0).round() / 10.0).clamp(0.7, 1.6);
            }
            "reset-all" => st.ticks.clear(),
            "reset-normal" => st.ticks.retain(|k, _| !k.starts_with("n:")),
            "tick" => {
                let Some((id, j)) = rest.rsplit_once(':') else { return };
                let Ok(j) = j.parse::<usize>() else { return };
                let t = st.ticks.entry(id.to_string()).or_default();
                if !t.remove(&j) {
                    t.insert(j);
                }
                self.fo_after(id);
            }
            "complete" => {
                let Some(lines) = self.doc_lines_of(rest) else { return };
                let all = efb_pages::docs::plain_lines(&lines).into_iter().map(|(j, _, _)| j).collect();
                self.docs_state.ticks.insert(rest.to_string(), all);
                self.docs_state.folds.remove(&format!("card:{rest}"));
                self.fo_after(rest);
            }
            "fo" => self.fo_start(rest),
            _ => {}
        }
    }

    fn doc_lines_of(&self, id: &str) -> Option<Vec<efb_pages::docs::DocLine>> {
        let (kind, i) = id.split_once(':')?;
        let i = i.parse::<usize>().ok()?;
        match kind {
            "n" => self.docs.normal.get(i).map(|c| c.i.clone()),
            "d" => self.docs.deferred.get(i).map(|c| c.i.clone()),
            _ => None,
        }
    }

    /// `foMode`: Co-Pilot Mode runs every checklist; otherwise the Checklist reading setting.
    fn fo_mode(&self) -> &'static str {
        if self.setting("xphfbw.copilotMode") == "true" {
            return "solo";
        }
        match self.setting("xphfbw.copilotChecklist").as_str() {
            "response" => "response",
            "off" => "off",
            "solo" => "solo",
            _ => "challenge",
        }
    }

    fn fo_say(&mut self, keys: Vec<String>, interrupt: bool) {
        if !keys.is_empty() {
            self.study_action(json!({ "kind": "copilotSay", "keys": keys, "interrupt": interrupt }));
        }
    }

    /// `foStart`: the first officer starts reading this checklist, or runs it himself.
    fn fo_start(&mut self, id: &str) {
        let Some(title) = id.strip_prefix("n:").and_then(|i| i.parse::<usize>().ok()).and_then(|i| self.docs.normal.get(i)).map(|c| c.t.clone()) else { return };
        let mode = self.fo_mode();
        if mode == "off" {
            return;
        }
        if mode == "solo" {
            self.fo_say(vec![format!("title_{}", fo_slug(&title))], true);
            self.fo_solo.insert(id.to_string(), self.now_ms + 1800.0);
            return;
        }
        let ticks = self.docs_state.ticks.get(id).cloned().unwrap_or_default();
        let lines = self.doc_lines_of(id).unwrap_or_default();
        let next = efb_pages::docs::plain_lines(&lines).into_iter().find(|(j, _, _)| !ticks.contains(j));
        let mut keys = vec![format!("title_{}", fo_slug(&title))];
        match &next {
            Some((j, name, _)) => {
                if mode == "challenge" {
                    keys.push(format!("c_{}", fo_slug(name)));
                }
                self.fo_lists.insert(id.to_string(), (ticks, Some(*j)));
            }
            None => keys.push("checklist_complete".into()),
        }
        self.fo_say(keys, true);
    }

    /// `foAfterLines`: after a tick the first officer answers or reads the next challenge.
    fn fo_after(&mut self, id: &str) {
        let mode = self.fo_mode();
        let Some((before, current)) = self.fo_lists.get(id).cloned() else { return };
        if mode == "off" || mode == "solo" {
            return;
        }
        let ticks = self.docs_state.ticks.get(id).cloned().unwrap_or_default();
        let plain = efb_pages::docs::plain_lines(&self.doc_lines_of(id).unwrap_or_default());
        let next = plain.iter().find(|(j, _, _)| !ticks.contains(j)).map(|p| p.0);
        let mut keys = Vec::new();
        if mode == "response" {
            for (j, _, value) in &plain {
                if ticks.contains(j) && !before.contains(j) {
                    keys.push(fo_response(value));
                }
            }
        } else if next.is_some() && next != current {
            if let Some((_, name, _)) = plain.iter().find(|p| Some(p.0) == next) {
                keys.push(format!("c_{}", fo_slug(name)));
            }
        }
        if !plain.is_empty() && next.is_none() {
            keys.push("checklist_complete".into());
            self.fo_lists.remove(id);
        } else {
            self.fo_lists.insert(id.to_string(), (ticks, next));
        }
        self.fo_say(keys, false);
    }

    /// `foSoloStep`: in Co-Pilot Mode the first officer reads, answers and ticks a line every 3.4 s.
    fn fo_solo_tick(&mut self, now_ms: f64) {
        let due: Vec<String> = self.fo_solo.iter().filter(|(_, at)| now_ms >= **at).map(|(id, _)| id.clone()).collect();
        for id in due {
            if self.fo_mode() != "solo" {
                self.fo_solo.remove(&id);
                continue;
            }
            let ticks = self.docs_state.ticks.get(&id).cloned().unwrap_or_default();
            let lines = self.doc_lines_of(&id).unwrap_or_default();
            match efb_pages::docs::plain_lines(&lines).into_iter().find(|(j, _, _)| !ticks.contains(j)) {
                Some((j, name, value)) => {
                    self.fo_say(vec![format!("c_{}", fo_slug(&name)), fo_response(&value)], false);
                    self.docs_state.ticks.entry(id.clone()).or_default().insert(j);
                    self.fo_solo.insert(id, now_ms + 3400.0);
                    self.dirty = true;
                }
                None => {
                    self.fo_solo.remove(&id);
                    self.fo_say(vec!["checklist_complete".into()], false);
                    let title = id.strip_prefix("n:").and_then(|i| i.parse::<usize>().ok()).and_then(|i| self.docs.normal.get(i)).map(|c| c.t.clone()).unwrap_or_default();
                    self.show(&format!("F/O: {title} checklist complete"));
                }
            }
        }
    }

    /// The MEL items a defect can be deferred under: its own search results, then the candidates the plugin found.
    fn mel_options(&self, id: &str) -> Vec<(String, String)> {
        let d = parse_json(&crate::study::web::maintenance_json());
        let fl = d["defects"].as_array().and_then(|l| l.iter().find(|x| x["id"].to_string().trim_matches('"') == id).cloned()).unwrap_or(Value::Null);
        let results = self.mel_search.get(id).map(|s| s.results.clone()).unwrap_or_default();
        results
            .iter()
            .chain(fl["candidates"].as_array().into_iter().flatten())
            .map(|o| {
                let oid = o["id"].as_str().unwrap_or("").to_string();
                (oid.clone(), format!("{oid} / {} / {}", o["title"].as_str().unwrap_or(""), o["category"].as_str().unwrap_or("?")))
            })
            .collect()
    }

    fn maint_action(&mut self, body: Value) {
        if self.study_action(body) {
            self.show("Done");
        }
    }

    /// The old MEL & Maintenance page: sections, deferral, repair, component replacement, MEL chapters.
    fn maint_act(&mut self, arg: &str) {
        self.dirty = true;
        let (what, rest) = arg.split_once(':').unwrap_or((arg, ""));
        match what {
            "section" => {
                self.maint_view.section = rest.to_string();
                if let Some(ata) = rest.strip_prefix("mel:") {
                    if !self.mel_items.contains_key(ata) {
                        let items = parse_json(&crate::study::web::mel_search_json(&format!("ata={ata}")))["items"].as_array().cloned().unwrap_or_default();
                        self.mel_items.insert(ata.to_string(), items);
                    }
                }
            }
            "refresh" => self.mel_items.clear(),
            "repair" => {
                if let Ok(id) = rest.parse::<u64>() {
                    self.maint_action(json!({ "kind": "repairFailure", "id": id }));
                }
            }
            "replace" => self.maint_action(json!({ "kind": "replaceComponent", "component": rest })),
            "defer" => {
                let Ok(id) = rest.parse::<u64>() else { return };
                let options = self.mel_options(rest);
                let chosen = self.mel_search.get(rest).and_then(|s| s.selected.clone()).filter(|x| options.iter().any(|(k, _)| k == x));
                let mel_ref = chosen.or_else(|| options.first().map(|o| o.0.clone())).filter(|x| !x.is_empty());
                let mut body = json!({ "kind": "deferFailure", "id": id });
                if let Some(r) = mel_ref {
                    body["melRef"] = json!(r);
                }
                self.maint_action(body);
            }
            _ => {}
        }
    }

    fn mel_act(&mut self, arg: &str, was_open: Option<&str>) {
        self.dirty = true;
        let (what, rest) = arg.split_once(':').unwrap_or((arg, ""));
        match what {
            "pick" => {
                let target = format!("mel:pick:{rest}");
                if was_open != Some(target.as_str()) {
                    self.open_dropdown(&target);
                }
            }
            "info" => {
                let open = &mut self.maint_view.open;
                match open.iter().position(|x| x == rest) {
                    Some(i) => {
                        open.remove(i);
                    }
                    None => open.push(rest.to_string()),
                }
            }
            "unit" => {
                let Some((item, fid)) = rest.rsplit_once(':') else { return };
                let Ok(fid) = fid.parse::<u64>() else { return };
                let d = parse_json(&crate::study::web::maintenance_json());
                let deferral = d["deferrals"].as_array().and_then(|l| l.iter().find(|x| x["id"].as_u64() == Some(fid)).cloned());
                match deferral {
                    Some(x) if x["melRef"].as_str() == Some(item) => self.maint_action(json!({ "kind": "repairFailure", "id": fid })),
                    Some(x) => self.show(&format!("Already deferred under {}", x["melRef"].as_str().unwrap_or("another item"))),
                    None => self.maint_action(json!({ "kind": "placardMelItem", "melRef": item, "failureId": fid })),
                }
            }
            _ => {}
        }
    }

    /// `fsSchedule`: one failure armed for a trigger; minutes from now become airframe hours.
    fn fs_schedule(&mut self, id: u64, when: &str, value: &str) -> bool {
        let (when, v) = match when {
            "phase" => ("phase", json!(value)),
            "minutes" => {
                let Ok(m) = value.trim().parse::<f64>() else {
                    self.show("Enter a number");
                    return false;
                };
                let hours = parse_json(&crate::study::web::maintenance_json())["airframeHours"].as_f64().unwrap_or(0.0);
                ("airframeHours", json!(hours + m / 60.0))
            }
            w => {
                let Ok(n) = value.trim().parse::<f64>() else {
                    self.show("Enter a number");
                    return false;
                };
                (w, json!(n))
            }
        };
        self.study_action(json!({ "kind": "scheduleFailure", "id": id, "when": when, "value": v }))
    }

    /// The Failures page's schedule panel and training scenarios.
    fn fs_act(&mut self, arg: &str, was_open: Option<&str>) {
        self.dirty = true;
        let (what, rest) = arg.split_once(':').unwrap_or((arg, ""));
        match what {
            "toggle" => self.fail_view.schedule.open = !self.fail_view.schedule.open,
            "cancel" => {
                if let Ok(id) = rest.parse::<u64>() {
                    self.study_action(json!({ "kind": "cancelScheduledFailure", "id": id }));
                }
            }
            "pick" => self.focus_on(Field::FsPick),
            "when" => {
                if was_open != Some("fs:when") {
                    self.open_dropdown("fs:when");
                }
            }
            "value" => {
                if self.fail_view.schedule.when == "phase" {
                    if was_open != Some("fs:value") {
                        self.open_dropdown("fs:value");
                    }
                } else {
                    self.focus_on(Field::FsValue);
                }
            }
            "go" => {
                let s = self.fail_view.schedule.clone();
                let fm = failures_model();
                let pick = s.pick.trim().to_lowercase();
                let by_tag = s.pick.trim().strip_suffix(']').and_then(|p| p.rsplit_once('[')).and_then(|(_, id)| id.trim().parse::<u64>().ok());
                let matches: Vec<&efb_pages::failures::Failure> =
                    if pick.is_empty() { Vec::new() } else { fm.list.iter().filter(|f| f.name.to_lowercase() == pick || f.name.to_lowercase().contains(&pick)).collect() };
                let exact = matches.iter().find(|f| f.name.to_lowercase() == pick).map(|f| f.id);
                let id = by_tag.or(exact).or_else(|| (matches.len() == 1).then(|| matches[0].id));
                let Some(id) = id else {
                    self.show(if matches.len() > 1 { "Several failures match: type more of the name" } else { "Pick a failure from the list" });
                    return;
                };
                if self.fs_schedule(id, &s.when, &s.value) {
                    self.show("Failure scheduled");
                    self.fail_view.schedule.pick.clear();
                }
            }
            "scenario" => {
                let Some((title, items)) = efb_pages::failures::FS_SCENARIOS.iter().find(|(t, _)| *t == rest) else { return };
                let fm = failures_model();
                let ids: Vec<Option<u64>> = items.iter().map(|(n, _, _)| fm.list.iter().find(|f| f.name == *n).map(|f| f.id)).collect();
                if ids.iter().any(Option::is_none) {
                    return;
                }
                for ((_, w, v), id) in items.iter().zip(ids) {
                    if !self.fs_schedule(id.unwrap_or_default(), w, v) {
                        return;
                    }
                }
                self.show(&format!("{title}: scheduled"));
            }
            _ => {}
        }
    }

    /// `diagShow(status)`: the capture's state from the plugin.
    fn diag_refresh(&mut self) {
        let v = parse_json(&crate::diag::status_json());
        let d = &mut self.diag;
        let before = (d.active, d.elapsed.round(), d.marks, d.enabled_next_launch, d.tour.clone());
        d.answered = true;
        d.active = v["active"].as_bool().unwrap_or(false);
        d.dir = v["dir"].as_str().unwrap_or("").to_string();
        d.elapsed = v["elapsed"].as_f64().unwrap_or(0.0);
        d.marks = v["marks"].as_f64().unwrap_or(0.0);
        d.tour = v["tour"].clone();
        d.enabled_next_launch = v["enabledNextLaunch"].as_bool().unwrap_or(false);
        if d.steps.is_empty() {
            d.steps = crate::diag::STEPS.iter().map(|(t, x)| (t.to_string(), x.to_string())).collect();
        }
        if before != (d.active, d.elapsed.round(), d.marks, d.enabled_next_launch, d.tour.clone()) {
            self.dirty = true;
        }
    }

    fn diag_act(&mut self, arg: &str) {
        self.dirty = true;
        match arg {
            "tour" => crate::diag::request_photo_tour(),
            "screens" => crate::diag::request_screens(),
            "save" => crate::diag::request_save(),
            "health" => self.diag.health = Some(crate::diag::health_text()),
            "mark" => {
                crate::diag::mark(self.diag.note.trim());
                self.diag.note.clear();
            }
            "enable" => {
                let on = !self.diag.enabled_next_launch;
                if let Err(e) = crate::diag::set_enabled_for_next_launch(on) {
                    self.show(&format!("Could not change it: {e}"));
                }
            }
            a => {
                let Some(i) = a.strip_prefix("step:").and_then(|i| i.parse::<usize>().ok()) else { return };
                let Some((title, _)) = crate::diag::STEPS.get(i) else { return };
                crate::diag::set_step(&format!("{}. {title}", i + 1));
                crate::diag::mark(self.diag.note.trim());
                self.diag.note.clear();
                if !self.diag.captured.contains(&i) {
                    self.diag.captured.push(i);
                }
                self.diag.current = Some(i);
            }
        }
        self.diag_refresh();
    }

    /// What the old app's `/api/status` reported, from the plugin itself.
    fn app_status(&self) -> efb_pages::misc::AppStatus {
        let variables = crate::snapshot().lock().map(|s| s.names.len()).unwrap_or(0) as f64;
        let ms = f64::from_bits(crate::perf::PLUGIN_MS_BITS.load(std::sync::atomic::Ordering::Relaxed));
        let screens = crate::display::NATIVE_SCREENS.load(std::sync::atomic::Ordering::Relaxed);
        efb_pages::misc::AppStatus {
            known: true,
            xplane: true,
            systems: (variables > 0.0).then_some(efb_pages::misc::SystemsStatus { variables, last_tick_micros: ms * 1000.0 }),
            displays: (screens > 0).then(|| efb_pages::misc::DisplaysStatus { screens: json!(screens), fps: json!(self.setting("xphfbw.displayFps")) }),
            update: if self.update_pending.is_some() { String::new() } else { self.update.clone() },
        }
    }

    fn installed_version(&self) -> Option<String> {
        let dir = crate::js_bridge::plugin_dir()?.parent()?.parent()?.to_path_buf();
        std::fs::read_to_string(dir.join("fbw_xp_installed_version.txt")).ok().map(|v| v.trim().to_string()).filter(|v| !v.is_empty())
    }

    /// The old Updates box: the newest GitHub release that carries a manifest against the installed version.
    fn update_check(&mut self) {
        self.dirty = true;
        self.update_pending = Some("https://api.github.com/repos/Vihaan2012-cmyk/A380-For-X-Plane-12-Based-on-The-FBW-A380/releases?per_page=30".into());
    }

    fn update_done(&mut self, status: u16, body: &str) {
        self.dirty = true;
        let latest = (status == 200)
            .then(|| parse_json(body))
            .and_then(|v| {
                v.as_array()?
                    .iter()
                    .find(|r| r["draft"] != Value::Bool(true) && r["assets"].as_array().is_some_and(|a| a.iter().any(|x| x["name"] == "manifest.json")))
                    .and_then(|r| r["tag_name"].as_str().map(|t| t.trim_start_matches('v').to_string()))
            });
        self.update = efb_pages::misc::update_text(false, self.installed_version().as_deref(), latest.as_deref());
    }

    fn atc_network(&self) -> &'static str {
        if self.setting("xphfbw.atcNetwork") == "IVAO" {
            "IVAO"
        } else {
            "VATSIM"
        }
    }

    /// `atcPollRadio` and `atcLoad`: COM 1 from the host's vars, the list from the online ATC service off the flight loop.
    fn atc_tick(&mut self) {
        let bcd = |k: &str| self.atc_vars.get(k).map(|v| efb_pages::ops::atc_bcd(*v)).unwrap_or_default();
        let (active, standby) = (bcd("COM ACTIVE FREQUENCY:1"), bcd("COM STANDBY FREQUENCY:1"));
        if active != self.atc.active || standby != self.atc.standby {
            self.atc.active = active;
            self.atc.standby = standby;
            self.dirty = true;
        }
        if let Some(rx) = &self.atc_rx {
            if let Ok((status, body)) = rx.try_recv() {
                self.atc_rx = None;
                let j = parse_json(&body);
                if status == 200 {
                    self.atc.list = Some(j["stations"].as_array().cloned().unwrap_or_default());
                    self.atc.error.clear();
                    self.atc.loaded_at_ms = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0);
                } else {
                    self.atc.error = j["error"].as_str().map(str::to_string).unwrap_or_else(|| format!("ATC list unavailable ({status})"));
                }
                self.dirty = true;
            }
            return;
        }
        let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_millis() as f64).unwrap_or(0.0);
        let wait = if self.atc.list.is_some() { 60_000.0 } else { 10_000.0 };
        if now - self.atc_tried_ms < wait {
            return;
        }
        self.atc_tried_ms = now;
        self.atc_load();
    }

    fn atc_load(&mut self) {
        if self.atc_rx.is_some() {
            return;
        }
        let (Some(lat), Some(lon)) = (self.atc_vars.get("PLANE LATITUDE").copied(), self.atc_vars.get("PLANE LONGITUDE").copied()) else {
            self.atc.error = "Aircraft position not available yet.".into();
            return;
        };
        let query = format!("lat={lat}&lon={lon}&source={}", self.atc_network().to_ascii_lowercase());
        let (tx, rx) = std::sync::mpsc::channel();
        if let Ok(handle) = std::thread::Builder::new().name("fbw-efb-atc".into()).spawn(move || drop(tx.send(crate::atc_online::answer(&query)))) {
            crate::shutdown::register(handle);
            self.atc_rx = Some(rx);
            self.dirty = true;
        }
    }

    fn atc_act(&mut self, arg: &str) {
        self.dirty = true;
        let (what, rest) = arg.split_once(':').unwrap_or((arg, ""));
        match what {
            "net" => {
                if rest != self.atc_network() && self.save(&[("xphfbw.atcNetwork".into(), Value::String(rest.to_string()))]) {
                    self.atc.list = None;
                    self.atc.selected.clear();
                    self.atc.error.clear();
                    self.atc_load();
                }
            }
            "refresh" => {
                self.atc.error.clear();
                self.atc_load();
            }
            "filter" => self.atc.filter = rest.to_string(),
            "select" => self.atc.selected = rest.to_string(),
            "tune" => {
                let Some((which, freq)) = rest.split_once(':') else { return };
                let Ok(mhz) = freq.parse::<f64>() else { return };
                if self.study_action(json!({ "kind": "tuneCom", "which": which, "hz": (mhz * 1e6).round() })) {
                    self.show(&format!("COM 1 {which} {freq}"));
                }
            }
            _ => {}
        }
    }

    /// The old flyPad Cargo page: special loads on top of the hold targets, SimBrief freight, the NOTOC.
    fn cargo_act(&mut self, arg: &str) {
        self.dirty = true;
        if let Some(id) = arg.strip_prefix("plus:").filter(|id| efb_pages::ops::cargo_item_exists(id)) {
            *self.cargo.qty.entry(id.to_string()).or_insert(0.0) += 1.0;
            self.cargo.msg.clear();
            return;
        }
        if let Some(id) = arg.strip_prefix("minus:") {
            if let Some(q) = self.cargo.qty.get_mut(id) {
                *q = (*q - 1.0).max(0.0);
            }
            self.cargo.msg.clear();
            return;
        }
        match arg {
            "apply" => self.cargo_apply(false),
            "remove" => self.cargo_apply(true),
            "simbrief" => {
                let Some(ofp) = self.ofp.clone() else {
                    self.cargo.msg = "Load your SimBrief flight plan on the Flight Plan page first.".into();
                    return;
                };
                let f = |v: &Value| v.as_f64().or_else(|| v.as_str().and_then(|s| s.trim().parse().ok())).unwrap_or(0.0);
                let to_kg = if ofp["params"]["units"].as_str() == Some("lbs") { 0.453_592_37 } else { 1.0 };
                let freight = (f(&ofp["weights"]["freight_added"]) * to_kg).round();
                if !self.study_action(json!({ "kind": "efbSet", "name": "payload/cargo_target_kg", "value": freight })) {
                    self.cargo.msg = "Not accepted".into();
                    return;
                }
                self.cargo_added.clear();
                let special = self.cargo.qty.values().any(|q| *q > 0.0);
                if special {
                    self.cargo_apply(false);
                }
                self.cargo.msg = format!(
                    "SimBrief freight {} {} set as the cargo target{}. Press Board on Payload & Fuel to load it.",
                    efb_pages::js::locale_int(self.weight_unit().show(freight).round()),
                    self.weight_unit().name(),
                    if special { ", special loads on top" } else { "" }
                );
            }
            "notoc" => {
                let plan = efb_pages::ops::cargo_plan(&self.cargo.qty);
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
                let issued: String = utc_date(now).replace('T', " ").chars().take(16).collect();
                let text = efb_pages::ops::cargo_notoc(&plan, &issued);
                let ok = self.backend.route("POST", "/oit/export", &json!({ "name": "NOTOC", "text": text }).to_string()).is_some_and(|(s, _)| s == 200);
                self.cargo.msg = if ok { "NOTOC saved to Documents/Exports.".into() } else { "Could not save the NOTOC.".into() };
            }
            _ => {}
        }
    }

    fn cargo_apply(&mut self, remove: bool) {
        let plan = efb_pages::ops::cargo_plan(&self.cargo.qty);
        if !plan.error.is_empty() && !remove {
            self.cargo.msg = plan.error;
            return;
        }
        for (key, name, max_kg) in efb_pages::ops::cargo_holds() {
            let Some(now) = efb_value(&format!("payload/cargo/{key}/kg_desired")) else {
                self.cargo.msg = "The aircraft is not connected.".into();
                return;
            };
            let base = (now - self.cargo_added.get(key).copied().unwrap_or(0.0)).max(0.0);
            let add = if remove { 0.0 } else { plan.load.get(key).copied().unwrap_or(0.0) };
            if base + add > max_kg {
                self.cargo.msg = {
                    let unit = self.weight_unit();
                    format!("{name}: {} {u} is over its {} {u} limit.", unit.show(base + add).round(), unit.show(max_kg).round(), u = unit.name())
                };
                return;
            }
            if !self.study_action(json!({ "kind": "efbSet", "name": format!("payload/cargo/{key}/kg_desired"), "value": base + add })) {
                self.cargo.msg = "Not accepted".into();
                return;
            }
            self.cargo_added.insert(key.to_string(), add);
        }
        self.cargo.msg = if remove { "Special cargo removed from the holds.".into() } else { "Special cargo added to the hold targets. Press Board on Payload & Fuel to load it.".into() };
    }

    /// The plugin's throttle state: the levers every poll, the draft calibration the first time.
    fn thr_poll(&mut self) {
        let Ok(state) = serde_json::from_str::<Value>(&crate::throttle::state_json()) else { return };
        let raw: Option<Vec<Option<f64>>> = serde_json::from_value(state["raw"].clone()).ok();
        let angle: Vec<f64> = serde_json::from_value(state["angle"].clone()).unwrap_or_default();
        match self.thr.as_mut() {
            Some(m) => {
                if m.raw != raw || m.angle != angle {
                    m.raw = raw;
                    m.angle = angle;
                    self.dirty = true;
                }
            }
            None => {
                self.thr = Some(efb_pages::misc::ThrottleModel {
                    answered: true,
                    names: serde_json::from_value(state["names"].clone()).unwrap_or_default(),
                    draft: serde_json::from_value(state["calibration"].clone()).unwrap_or_default(),
                    raw,
                    angle,
                    said: String::new(),
                });
                self.dirty = true;
            }
        }
    }

    fn thr_detent(&self, k: &str) -> Option<f64> {
        let (what, i) = k.split_once(':')?;
        let d = self.thr.as_ref()?.draft.detents.get(i.parse::<usize>().ok()?)?;
        Some(if what == "band" { d.band } else { d.center })
    }

    fn thr_set_detent(&mut self, k: &str, v: f64) {
        let Some((what, i)) = k.split_once(':') else { return };
        let Some(d) = i.parse::<usize>().ok().and_then(|i| self.thr.as_mut()?.draft.detents.get_mut(i)) else { return };
        if what == "band" {
            d.band = v;
        } else {
            d.center = v;
        }
        self.dirty = true;
    }

    /// The old flyPad page's buttons: toggles, Set from throttle, Save and apply, Reset to defaults.
    fn thr_act(&mut self, arg: &str) {
        if self.thr.is_none() {
            self.thr_poll();
        }
        let Some(m) = self.thr.as_mut() else { return };
        self.dirty = true;
        match arg {
            "enabled" => m.draft.enabled = !m.draft.enabled,
            "reverse" => m.draft.reverse_on_axis = !m.draft.reverse_on_axis,
            "save" => {
                let d = &m.draft;
                let v = json!({
                    "enabled": d.enabled,
                    "reverseOnAxis": d.reverse_on_axis,
                    "detents": d.detents.iter().map(|x| json!({ "center": x.center, "band": x.band })).collect::<Vec<_>>(),
                });
                m.said = match crate::throttle::save_calibration(&v) {
                    Ok(()) => "Saved. The levers now follow this calibration.".into(),
                    Err(e) => format!("Not saved: {e}"),
                };
            }
            "defaults" => {
                let state: Value = serde_json::from_str(&crate::throttle::state_json()).unwrap_or(Value::Null);
                let enabled = m.draft.enabled;
                m.draft = serde_json::from_value(state["defaults"].clone()).unwrap_or_default();
                m.draft.enabled = enabled;
                m.said = "Defaults loaded. Save to use them.".into();
            }
            a => {
                let Some(i) = a.strip_prefix("set:").and_then(|i| i.parse::<usize>().ok()) else { return };
                let axis = m.raw.as_ref().and_then(|r| r.iter().flatten().next().map(|r| r * 2.0 - 1.0));
                let name = m.names.get(i).cloned().unwrap_or_default();
                match (axis, m.draft.detents.get_mut(i)) {
                    (None, _) => m.said = "No throttle axis is assigned in X-Plane.".into(),
                    (Some(a), Some(d)) => {
                        d.center = a;
                        m.said = format!("{name} set to {a:.3}. Save to use it.");
                    }
                    _ => {}
                }
            }
        }
    }

    /// One Performance input (`to:oat`); a change drops that side's last result.
    fn perf_set(&mut self, k: &str, v: String) {
        let Some((kind, key)) = k.split_once(':') else { return };
        if !name_of(key).is_empty() {
            self.perf_sources.insert(k.to_string(), PerfSource::Picked);
        }
        if key == "icao" {
            // Another airport's weather goes with it; typed values stay.
            if self.perf_side(kind).0.get("icao").is_some_and(|old| *old != v) {
                for (key, _) in PERF_WEATHER {
                    if self.perf_sources.get(&format!("{kind}:{key}")) != Some(&PerfSource::Typed) {
                        self.perf_forget(kind, key);
                    }
                }
            }
            let ap = self.backend.navdb().map(|db| perf_airport(&*db, &v)).unwrap_or_else(|| json!({ "error": "Navigation data still loading" }));
            let side = if kind == "to" { &mut self.perf.to } else { &mut self.perf.ldg };
            let ids: Vec<String> = ap["runways"].as_array().map(|r| r.iter().filter_map(|x| x["id"].as_str().map(str::to_string)).collect()).unwrap_or_default();
            if !ids.is_empty() && !side.get("rwy").is_some_and(|r| ids.contains(r)) {
                side.insert("rwy".into(), ids[0].clone());
            }
            if kind == "to" {
                self.perf.airport_to = Some(ap);
            } else {
                self.perf.airport_ldg = Some(ap);
            }
        }
        if kind == "to" {
            self.perf.to.insert(key.to_string(), v);
            self.perf.calc_to = false;
        } else {
            self.perf.ldg.insert(key.to_string(), v);
            self.perf.calc_ldg = false;
        }
    }

    fn open_dropdown(&mut self, target: &str) {
        let options: Vec<(String, String)> = match target {
            "zoom" => ZOOMS.iter().map(|(v, t)| (v.to_string(), t.to_string())).collect(),
            "saves:interval_min" => INTERVALS.iter().map(|(v, t)| (v.to_string(), t.to_string())).collect(),
            "saves:rolling_slots" => (1..=10).map(|i| (i.to_string(), i.to_string())).collect(),
            t if t.starts_with("mel:pick:") => self.mel_options(&t[9..]),
            "charts:source" => vec![("amdb".into(), "AMDB Bridge".into()), ("local".into(), "My Charts (Documents/Charts)".into()), ("faa".into(), "FAA d-TPP (US)".into())],
            "fs:when" => efb_pages::failures::FS_WHEN.iter().map(|(v, t)| (v.to_string(), t.to_string())).collect(),
            "fs:value" => efb_pages::failures::FS_PHASES.iter().map(|(v, t)| (v.to_string(), t.to_string())).collect(),
            t if t.starts_with("pc:") => {
                let mut parts = t[3..].splitn(2, ':');
                let (kind, key) = (parts.next().unwrap_or(""), parts.next().unwrap_or(""));
                efb_pages::perf::select_list(&self.perf, kind, key).into_iter().map(|o| (o.clone(), o)).collect()
            }
            t => {
                let Some(k) = t.strip_prefix("set:") else { return };
                self.select_options(k)
            }
        };
        let anchor = self.anchor_of(&if target.starts_with("pc:") || target.starts_with("fs:") || target.starts_with("mel:") || target.starts_with("charts:") { target.to_string() } else { format!("select:{target}") });
        self.scrolls.reset(DROPDOWN_ID);
        self.dropdown = Some(Dropdown { target: target.to_string(), options, anchor });
    }

    fn save(&mut self, values: &[(String, Value)]) -> bool {
        let map: Map<String, Value> = values.iter().cloned().collect();
        match self.backend.save_settings(&map) {
            Ok(()) => {
                for (k, v) in values {
                    self.raw.insert(k.clone(), v.clone());
                }
                self.dirty = true;
                true
            }
            Err(m) => {
                self.show(if m.is_empty() { "Could not save" } else { &m });
                false
            }
        }
    }

    /// What the page's `change` handler does for a `[data-key]` control.
    pub fn commit_setting(&mut self, key: &str, value: Value) {
        let mut values = vec![(key.to_string(), value.clone())];
        if key == "xphfbw.cabinVisible" {
            if self.save(&values) {
                self.show(if value == Value::Bool(true) { "Cabin shown" } else { "Cabin hidden" });
            }
            return;
        }
        if key == "xphfbw.engineType" {
            let gp = jstr(&value) == "GP7200";
            let rating = self.setting("xphfbw.engineRating");
            if rating.starts_with("GP") != gp {
                values.push(("xphfbw.engineRating".into(), Value::String(if gp { "GP7270" } else { "972B" }.into())));
            }
        }
        let mut mine: Vec<String> = serde_json::from_str(&self.setting("xphfbw.userKeys")).unwrap_or_default();
        let before = mine.len();
        for (k, _) in &values {
            if !mine.contains(k) {
                mine.push(k.clone());
            }
        }
        if mine.len() != before {
            values.push(("xphfbw.userKeys".into(), Value::String(serde_json::to_string(&mine).unwrap_or_default())));
        }
        if self.save(&values) {
            self.show("Saved");
        }
    }

    fn fp_fetch(&mut self) {
        let id = self.fp_user.trim().to_string();
        if id.is_empty() {
            self.fp_state = "Enter a SimBrief user ID first".into();
            return;
        }
        self.fp_state = "Fetching\u{2026}".into();
        self.fp_pending = Some(format!("https://www.simbrief.com/api/xml.fetcher.php?userid={}&json=v2", urlencode(&id)));
    }

    fn fp_loaded(&mut self, status: u16, body: &str) {
        self.dirty = true;
        let ofp: Option<Value> = serde_json::from_str(body).ok();
        let fetch_status = ofp.as_ref().map(|o| efb_pages::model::path_str(o, &["fetch", "status"])).unwrap_or_default();
        match ofp {
            Some(o) if status == 200 && (fetch_status.is_empty() || fetch_status == "Success") => {
                let generated = efb_pages::model::path_f64(&o, &["params", "time_generated"]);
                self.fp_state = format!("Generated {}", generated.map(utc_date).unwrap_or_default());
                self.ofp = Some(o);
                let id = self.fp_user.trim().to_string();
                if id != self.setting("CONFIG_OVERRIDE_SIMBRIEF_USERID") {
                    let mut values = vec![("CONFIG_OVERRIDE_SIMBRIEF_USERID".to_string(), Value::String(id))];
                    let mut mine: Vec<String> = serde_json::from_str(&self.setting("xphfbw.userKeys")).unwrap_or_default();
                    if !mine.iter().any(|k| k == "CONFIG_OVERRIDE_SIMBRIEF_USERID") {
                        mine.push("CONFIG_OVERRIDE_SIMBRIEF_USERID".into());
                        values.push(("xphfbw.userKeys".into(), Value::String(serde_json::to_string(&mine).unwrap_or_default())));
                    }
                    self.save(&values);
                }
            }
            _ => self.fp_state = format!("SimBrief: {}", if fetch_status.is_empty() { "could not fetch".to_string() } else { fetch_status }),
        }
    }

    fn saves_post(&mut self, path: &str, body: Value) -> bool {
        match self.backend.route("POST", path, &body.to_string()) {
            Some((_, text)) => {
                let j: Value = serde_json::from_str(&text).unwrap_or(Value::Null);
                if j.get("ok") == Some(&Value::Bool(false)) {
                    let m = j.get("message").and_then(Value::as_str).unwrap_or("Not done").to_string();
                    self.show(&m);
                    return false;
                }
                true
            }
            None => {
                self.show("Start X-Plane with the A380X to use saved flights");
                false
            }
        }
    }

    fn saves_setting(&mut self, field: &str, v: Value) {
        let st = self.saves.as_ref().and_then(|s| s.get("settings")).cloned().unwrap_or(json!({}));
        let mut body = json!({
            "interval_min": st.get("interval_min").cloned().unwrap_or(json!(5)),
            "rolling_slots": st.get("rolling_slots").cloned().unwrap_or(json!(3)),
            "phase_saves": st.get("phase_saves").cloned().unwrap_or(json!(true)),
            "quit_save": st.get("quit_save").cloned().unwrap_or(json!(true)),
        });
        body[field] = v;
        self.saves_post("/states/settings", body);
        self.load_saves();
    }

    fn saves_act(&mut self, arg: &str) {
        let (what, id) = arg.split_once(':').unwrap_or((arg, ""));
        let name = |s: &Self| s.save_entry(id).and_then(|e| e.get("name").and_then(Value::as_str).map(str::to_string)).unwrap_or_else(|| id.to_string());
        match what {
            "save" => {
                let n = self.saves_name.clone();
                if self.saves_post("/states/save", json!({ "name": n })) {
                    self.show("Saving\u{2026}");
                    self.saves_name.clear();
                }
            }
            "load" => self.modal = Some(Modal { title: format!("Load \"{}\"? The current flight will be replaced.", name(self)), prompt: false, ok: format!("saves:do-load:{id}") }),
            "delete" => self.modal = Some(Modal { title: format!("Delete \"{}\"?", name(self)), prompt: false, ok: format!("saves:do-delete:{id}") }),
            "rename" => {
                self.modal = Some(Modal { title: "New name".into(), prompt: true, ok: format!("saves:do-rename:{id}") });
                let n = name(self);
                self.focus_on(Field::Modal);
                self.edit = TextEdit::new(&n, false, Some(64));
            }
            "do-load" => {
                if self.saves_post("/states/load", json!({ "id": id })) {
                    self.show("Loading\u{2026} settling systems");
                }
            }
            "do-delete" => {
                self.saves_post("/states/delete", json!({ "id": id }));
                self.load_saves();
            }
            "do-rename" => {
                let n = self.edit.text.trim().to_string();
                if !n.is_empty() && self.saves_post("/states/rename", json!({ "id": id, "name": n })) {
                    self.load_saves();
                }
            }
            "phase_saves" | "quit_save" => {
                let cur = self.saves.as_ref().and_then(|s| s.pointer(&format!("/settings/{what}"))).and_then(Value::as_bool).unwrap_or(true);
                self.saves_setting(what, Value::Bool(!cur));
            }
            _ => {}
        }
    }

    fn save_entry(&self, id: &str) -> Option<&Value> {
        self.saves.as_ref()?.get("states")?.as_array()?.iter().find(|s| s.get("id").and_then(Value::as_str) == Some(id))
    }

    fn modal_act(&mut self, arg: &str) {
        let Some(m) = self.modal.take() else { return };
        if arg == "ok" {
            self.activate(&m.ok);
        }
        if self.focus == Some(Field::Modal) {
            self.focus = None;
            self.kb = false;
            self.backend.keyboard_capture(false);
        }
    }

    fn kb_act(&mut self, arg: &str) {
        match arg {
            "shift" => self.kb_shift = !self.kb_shift,
            "sym" => self.kb_sym = true,
            "abc" => self.kb_sym = false,
            "hide" => self.blur(),
            "bksp" => self.edit_key(Key::Backspace),
            "enter" => self.edit_key(Key::Enter),
            _ => {
                if let Some(c) = arg.strip_prefix("char:").and_then(|c| c.parse::<u32>().ok()).and_then(char::from_u32) {
                    self.edit_key(Key::Char(c));
                    if self.kb_shift {
                        self.kb_shift = false;
                    }
                }
            }
        }
    }

    // ---- trees ----

    fn tree(&self) -> Node {
        let m = self.model();
        let mut body = Node::new("body").style(&format!("zoom: {};", self.zoom));
        body = body.child(Node::el("div", "efb-bg").style(&format!("background-image: url(\"{}\");", self.bg_url))).child(Node::el("div", "efb-scrim"));
        let mut tabs = Node::el("div", "tabs").id("tabs");
        for (t, label) in TABS {
            tabs = tabs.child(Node::el("button", "tab-btn").class_if("active", *t == self.tab).attr("type", "button").act(&format!("tab:{t}")).text(label));
        }
        body = body.child(tabs);
        let mut toast = Node::el("div", "toast").id("toast");
        if let Some((t, _)) = &self.toast {
            toast = toast.class_if("show", true).text(t);
        }
        body = body.child(toast);
        body = body.child(Node::el("div", "efb-screen").child(self.rail()).child(Node::el("div", "efb-maincol").child(self.topbar()).child(Node::new("main").child(self.panel(&m)))));
        if let Some((key, anchor)) = &self.menu {
            let (top, left) = anchor.map_or((300.0, 600.0), |r| {
                let top = if r.bottom() + 4.0 + MENU_H > super::doc::VIEW_H { r.y - 4.0 - MENU_H } else { r.bottom() + 4.0 };
                (top.max(0.0), (r.right() - MENU_W).clamp(0.0, super::doc::VIEW_W - MENU_W))
            });
            body = body.child(
                Node::el("div", "st-menu")
                    .style(&format!("top: {top}px; left: {left}px;"))
                    .child(Node::new("button").attr("type", "button").act(&format!("menu:reset:{key}")).text("Reset to default"))
                    .child(Node::new("button").attr("type", "button").act(&format!("menu:copy:{key}")).text("Copy setting name")),
            );
        }
        if let Some(d) = &self.dropdown {
            let current = match d.target.as_str() {
                "zoom" => self.zoom.clone(),
                t => t.strip_prefix("set:").map(|k| self.setting(k)).unwrap_or_default(),
            };
            let mut list = Node::el("div", "select-list no-drag-scroll").id(DROPDOWN_ID).style(&select_list_style(d.anchor, d.options.len()));
            for (v, t) in &d.options {
                list = list.child(Node::el("div", "select-item").class_if("on", *v == current).act(&format!("opt:{}={v}", d.target)).text(t));
            }
            body = body.child(list);
        }
        if let Some(md) = &self.modal {
            let mut b = Node::el("div", "efbn-modal").child(Node::el("div", "efbn-modal-t").text(&md.title));
            if md.prompt {
                b = b.child(Node::el("input", "efbn-modal-in").attr("type", "text").act("focus:modal").value(&self.edit.display(self.focus == Some(Field::Modal) && self.caret_on())));
            }
            b = b.child(
                Node::el("div", "efbn-modal-b")
                    .child(Node::el("button", "small grey").attr("type", "button").act("modal:cancel").text("Cancel"))
                    .child(Node::el("button", "small").attr("type", "button").act("modal:ok").text("OK")),
            );
            body = body.child(Node::el("div", "efbn-back dim").act("modal:cancel")).child(b);
        }
        if self.kb {
            let numeric = self.edit.numeric;
            body = body.child(text::keyboard(self.kb_shift, self.kb_sym, numeric));
        }
        if self.sleep {
            body = body.child(Node::el("div", "st-sleep").act("wake"));
        }
        if self.locked {
            body = body.child(self.lock());
        }
        body
    }

    fn rail(&self) -> Node {
        let sec = SECTIONS.iter().find(|s| s.2.iter().any(|t| t.1 == self.tab)).map_or("home", |s| s.0);
        let mut rail = Node::el("nav", "efb-rail").child(Node::el("div", "logo").text("A380"));
        for (key, label, _) in SECTIONS {
            rail = rail.child(Node::new("a").class_if("on", *key == sec).act(&format!("sec:{key}")).child(icon(key)).child(Node::new("span").text(label)));
        }
        rail.child(Node::el("div", "spacer"))
    }

    fn topbar(&self) -> Node {
        let s = SECTIONS.iter().find(|s| s.2.iter().any(|t| t.1 == self.tab)).unwrap_or(&SECTIONS[0]);
        let mut title = s.1.to_string();
        let mut subs = Node::el("div", "subs");
        if s.2.len() > 1 {
            for (label, tab) in s.2 {
                let on = *tab == self.tab;
                if on {
                    title = label.to_string();
                }
                subs = subs.child(Node::new("a").class_if("on", on).act(&format!("tab:{tab}")).text(label));
            }
        }
        let chrono_ms = if self.chrono.0 { self.chrono.2 + self.now_ms - self.chrono.1 } else { self.chrono.2 };
        let secs = (chrono_ms / 1000.0) as u64;
        let clock = Node::el("div", "efb-clock")
            .child(Node::new("span").id("clock-utc").text(&self.clock.0))
            .child(Node::new("span").id("clock-local").text(&self.clock.1))
            .child(Node::el("button", "chrono").id("chrono").attr("type", "button").act("chrono").text(&format!("CHR {:02}:{:02}", secs / 60, secs % 60)));
        let st = Node::el("div", "st").child(Node::el("div", "sb-prog").attr("hidden", "")).child(clock);
        Node::el("div", "efb-topbar").child(Node::new("h1").text(&title)).child(subs).child(st)
    }

    fn lock(&self) -> Node {
        Node::new("div").id("efb-lock").act("unlock")
            .child(Node::el("div", "lock-bg").style(&format!("background-image: url(\"{}\");", self.bg_url)))
            .child(Node::el("div", "lock-scrim"))
            .child(
                Node::el("div", "lock-inner")
                    .child(Node::el("div", "lock-top").child(Node::el("span", "mono").text("A380 / EFB 1")).child(Node::el("span", "mono").id("lock-pct").text("100%")))
                    .child(
                        Node::el("div", "lock-mid")
                            .child(Node::el("div", "mono lock-date").id("lock-date"))
                            .child(Node::el("div", "lock-clock").id("lock-clock").text(self.clock.1.trim_end_matches(" LT")))
                            .child(Node::el("div", "mono lock-sub").child(Node::new("span").text("UTC ").child(Node::new("b").id("lock-utc").text(self.clock.0.trim_end_matches('Z'))))),
                    )
                    .child(Node::el("div", "lock-foot").child(Node::el("span", "mono").text(&self.lock_route())).child(Node::el("span", "lock-hint").text("Tap to unlock"))),
            )
    }

    fn lock_route(&self) -> String {
        match &self.ofp {
            Some(o) => format!("{} -> {} / A380-842", efb_pages::model::path_str(o, &["origin", "icao_code"]), efb_pages::model::path_str(o, &["destination", "icao_code"])),
            None => "A380-842".into(),
        }
    }

    fn panel(&self, m: &EfbModel) -> Node {
        let panel = Node::el("div", "tab-panel active").id(&format!("tab-{}", self.tab));
        match self.tab.as_str() {
            "home" => panel.child(decorate_home(home_page(m))),
            "settings" => panel.child(self.decorate_settings(settings_page(&self.table, m))),
            "flightplan" => {
                let user = if self.focus == Some(Field::FpUser) { self.edit.display(self.caret_on()) } else { self.fp_user.clone() };
                let bar = Node::el("div", "study-toolbar")
                    .child(Node::el("span", "label").text("SimBrief user ID"))
                    .child(Node::new("input").id("fp-user").attr("type", "text").style("width:220px").act("focus:fp-user").value(&user))
                    .child(Node::el("button", "small").id("fp-fetch").attr("type", "button").act("fp-fetch").text("Fetch latest OFP"))
                    .child(Node::el("span", "label dim").id("fp-state").text(&self.fp_state));
                panel.child(Node::el("div", "page-main").child(bar).child(flight_plan_content(m, &FlightPlanView::default())))
            }
            "saves" => panel.child(self.saves_page()),
            other => match self.live_page(other, m) {
                Some(mut page) if page.cls.iter().any(|c| c == "tab-panel") => {
                    if !page.cls.iter().any(|c| c == "active") {
                        page.cls.push("active".into());
                    }
                    page
                }
                Some(page) => panel.child(frame(other, page)),
                None => panel.child(Node::el("div", "page-main").child(Node::el("div", "box").child(Node::el("span", "label dim").text(&format!("{} is not drawn natively yet.", tab_label(other)))))),
            },
        }
    }

    fn live_page(&self, tab: &str, m: &EfbModel) -> Option<Node> {
        use crate::study::web;
        use efb_pages::{maint, study};
        let table = efb_pages::settings::SettingsTable::bundled();
        Some(match tab {
            "study" => {
                let pages = study_pages();
                study::study_tab(&pages, &self.study_vars, &self.study_view, true)
            }
            "failures" => {
                let fm = failures_model();
                let search = if self.focus == Some(Field::FailSearch) { self.edit.display(self.caret_on()) } else { self.fail_view.query.clone() };
                let mut armed = Node::new("input").attr("type", "checkbox").id("failures-armed");
                if self.fail_view.armed_only {
                    armed = armed.attr("checked", "");
                }
                let toolbar = Node::el("div", "study-toolbar")
                    .id("failures-toolbar")
                    .child(Node::new("input").attr("type", "text").id("failures-search").attr("placeholder", "Search by ATA number or name\u{2026}").act("focus:fail-search").value(&search))
                    .child(Node::el("label", "row").style("margin:0").act("fail:armed").child(armed).child(Node::el("span", "label").text("Armed only")))
                    .child(Node::el("button", "small grey").attr("type", "button").id("failures-clear").act("fail:clear").text("Disarm all"));
                let node = Node::el("div", "study-layout").child(efb_pages::failures::failures_nav(&fm, &self.fail_view)).child(
                    Node::el("div", "study-main").child(toolbar).child(Node::new("div").id("failures-content").child(efb_pages::failures::failures_content_with(
                        &fm,
                        &{
                            let mut v = self.fail_view.clone();
                            v.viewport = Some(FAIL_WINDOW_PX);
                            v.scroll_top = (self.failures_scroll_top() - FAIL_WINDOW_PX / 4.0).max(0.0);
                            v
                        },
                        &efb_pages::diagrams::fail_diagram,
                    ))),
                );
                let mut node = node;
                let (pick, value) = (self.fail_view.schedule.pick.clone(), self.fail_view.schedule.value.clone());
                let typing = self.edit.display(self.caret_on());
                let focus = self.focus.clone();
                visit(&mut node, &mut |n| match n.data.get("act").map(String::as_str) {
                    Some("fs:pick") => n.value = Some(if focus == Some(Field::FsPick) { typing.clone() } else { pick.clone() }),
                    Some("fs:value") if n.tag == "input" => n.value = Some(if focus == Some(Field::FsValue) { typing.clone() } else { value.clone() }),
                    _ => {}
                });
                node
            }
            "breakers" => {
                let v = cached(Source::Breakers);
                let list = v["breakers"].as_array().map(|l| maint::breaker_list(l));
                let mut view = self.cb_view.clone();
                if view.section.is_empty() {
                    view.section = v["breakers"].as_array().and_then(|l| l.iter().filter_map(|c| c["chapter"].as_str()).min_by(|a, b| a.encode_utf16().cmp(b.encode_utf16()))).unwrap_or("").to_string();
                }
                maint::breakers_tab(list.as_deref(), &view, true)
            }
            "components" => {
                let v = cached(Source::Components);
                let mut view = self.comp_view.clone();
                if view.section.is_empty() {
                    view.section = v["components"].as_array().and_then(|l| l.first()).map(maint::comp_system).unwrap_or_default();
                }
                maint::components_tab(v["components"].as_array().map(Vec::as_slice), &view, true)
            }
            "maintenance" => {
                let v = parse_json(&web::maintenance_json());
                let mut search = self.mel_search.clone();
                let mut view = self.maint_view.clone();
                let typing = self.edit.display(self.caret_on());
                match &self.focus {
                    Some(Field::MaintFilter) => view.filter = typing.clone(),
                    Some(Field::MelQuery(id)) => search.entry(id.clone()).or_default().query = typing.clone(),
                    _ => {}
                }
                maint::maintenance_tab(Some(&v), &self.mel_items, &search, &view, true)
            }
            "wear" => {
                let v = efb_pages::jv::parse_ordered(&web::wear_json());
                maint::wear_tab(Some(&v), true)
            }
            "ground" => {
            let m = efb_pages::ground::GroundModel {
                vars: self.ground_vars.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
                gse: self.gse.iter().map(|(k, v)| (k.clone(), json!(v))).collect(),
                groups: ground_groups(),
                settings: self.raw.iter().map(|(k, v)| (k.clone(), jstr(v))).collect(),
                lp_editing: 0,
                lp_armed: self.lp_armed,
                view: self.gs_view.clone(),
                preview: false,
                ..Default::default()
            };
            efb_pages::ground::ground_content(&m)
        }
            "pushback" => {
                let mut v = self.pb.clone();
                v.gc_present = self.gc.present;
                v.gc_coming = self.gc.coming();
                v.gc_phase = self.gc.phase.clone();
                v.gc_log = self.gc.log.iter().map(|(who, text)| efb_pages::pushback::GcLine { who: who.clone(), text: text.clone() }).collect();
                efb_pages::pushback::pushback_content(&v)
            }
            "fap" => {
                let mut v = self.fap.clone();
                v.utc = self.clock.0.trim_end_matches('Z').to_string() + " UTC";
                efb_pages::fap::fap_content(&v, m, &table)
            }
            "atc" => {
                let mut v = self.atc.clone();
                v.network = self.atc_network().into();
                v.busy = self.atc_rx.is_some();
                if self.focus == Some(Field::AtcSearch) {
                    v.search = self.edit.display(self.caret_on());
                }
                efb_pages::ops::atc_content(&v)
            }
            "cargo" => {
                let mut v = self.cargo.clone();
                let now = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map(|d| d.as_secs_f64()).unwrap_or(0.0);
                v.issued = utc_date(now).replace('T', " ").chars().take(16).collect();
                v.unit = self.weight_unit();
                efb_pages::ops::cargo_content(&v)
            }
            "performance" => {
                let mut node = efb_pages::perf::perf_content(&self.perf_view());
                if let Some(Field::Perf(k)) = &self.focus {
                    let text = self.edit.display(self.caret_on());
                    let act = format!("focus:pc:{k}");
                    visit(&mut node, &mut |n| {
                        if n.data.get("act") == Some(&act) {
                            n.value = Some(text.clone());
                        }
                    });
                }
                node
            }
            "loadsheet" => {
                let page = cached(Source::Pages)["pages"].as_array().and_then(|p| p.iter().find(|x| x.get("zones").is_some()).cloned()).unwrap_or(Value::Null);
                let state: Map<String, Value> = crate::published::numbers_named("fbw/efb/").into_iter().map(|(k, v, _)| (k["fbw/efb/".len()..].to_string(), json!(v))).collect();
                let mut node = efb_pages::payload::loadsheet_page(&page, None, &state, "", self.weight_unit());
                if let Some(Field::Efb(k)) = &self.focus {
                    let text = self.edit.display(self.caret_on());
                    let act = format!("focus:{k}");
                    visit(&mut node, &mut |n| {
                        if n.data.get("act") == Some(&act) {
                            n.value = Some(text.clone());
                        }
                    });
                }
                node
            }
            "checklists" => {
                let mut st = self.docs_state.clone();
                if self.focus == Some(Field::DocsQuery) {
                    st.query = self.edit.display(self.caret_on());
                }
                efb_pages::docs::docs_page(&self.docs, m, &st)
            }
            "charts" => {
                let mut c = self.charts.clone();
                if self.focus == Some(Field::ChartsIcao) {
                    c.icao = self.edit.display(self.caret_on());
                }
                let mut node = efb_pages::misc::charts_tab(&c, true);
                if let Some(chart) = c.current.and_then(|i| c.list.get(i)) {
                    let view = self.chart_view(chart.name.as_deref().filter(|n| !n.is_empty()).unwrap_or(&chart.id));
                    visit(&mut node, &mut |n| {
                        if n.id.as_deref() == Some("charts-view") {
                            *n = view.clone();
                        }
                    });
                }
                node
            }
            "throttle" => {
                let mut node = efb_pages::misc::throttle_content(&self.thr.clone().unwrap_or_default());
                if let Some(Field::Throttle(k)) = &self.focus {
                    let text = self.edit.display(self.caret_on());
                    let act = format!("focus:thr:{k}");
                    visit(&mut node, &mut |n| {
                        if n.data.get("act") == Some(&act) {
                            n.value = Some(text.clone());
                        }
                    });
                }
                node
            }
            "status" => efb_pages::misc::status_tab(&self.app_status(), true),
            "diagnostics" => {
                let mut d = self.diag.clone();
                if self.focus == Some(Field::DiagNote) {
                    d.note = self.edit.display(self.caret_on());
                }
                efb_pages::misc::diagnostics_tab(&d, true)
            }
            "support" => efb_pages::misc::support_tab(true),
            _ => return None,
        })
    }

    fn input_value(&self, key: &str, base: &str) -> String {
        if self.focus == Some(Field::Setting(key.to_string())) {
            self.edit.display(self.caret_on())
        } else {
            base.to_string()
        }
    }

    fn decorate_settings(&self, mut page: Node) -> Node {
        let items: Vec<Item> = self.table.categories.iter().flat_map(|c| c.items.iter().cloned()).collect();
        let streamer = self.setting("xphfbw.streamerMode") == "true";
        visit(&mut page, &mut |n| {
            if has(n, "st-cats") {
                for (ci, b) in nodes_mut(n).enumerate() {
                    *b = std::mem::take(b).act(&format!("st-cat:{ci}"));
                }
            } else if has(n, "st-list") {
                for (r, it) in nodes_mut(n).zip(items.iter()) {
                    self.decorate_row(r, it, streamer);
                }
            } else if has(n, "st-searchbox") {
                for k in nodes_mut(n) {
                    if has(k, "st-search") {
                        k.attrs.insert("type".into(), "text".into());
                        k.data.insert("act".into(), "focus:search".into());
                        k.value = Some(if self.focus == Some(Field::Search) { self.edit.display(self.caret_on()) } else { self.search.clone() });
                    } else if has(k, "st-clear") {
                        k.data.insert("act".into(), "st-clear".into());
                    }
                }
            } else if has(n, "st-views") {
                for (i, k) in nodes_mut(n).enumerate() {
                    k.data.insert("act".into(), if i == 0 { "st-view:cards" } else { "st-view:list" }.into());
                    set_icon(k, if i == 0 { &["M3.5 5h13v10h-13z", "M7.5 19h13V9"] } else { &["M9 6h11M9 12h11M9 18h11"] });
                }
            } else if has(n, "st-side") {
                let mut i = 0;
                for k in nodes_mut(n) {
                    if has(k, "st-sidebtn") {
                        k.data.insert("act".into(), if i == 0 { "st-restart" } else { "st-sleep" }.into());
                        i += 1;
                    }
                }
            }
        });
        page
    }

    fn decorate_row(&self, row: &mut Node, it: &Item, streamer: bool) {
        let Some(key) = it.key.clone() else {
            if let Some(ctl) = find_cls(row, "st-ctl") {
                if let Some(first) = nodes_mut(ctl).next() {
                    self.decorate_actions(first, it);
                }
            }
            return;
        };
        let Some(ctl) = find_cls(row, "st-ctl") else { return };
        let mut kids = nodes_mut(ctl);
        let (Some(control), Some(kebab)) = (kids.next(), kids.next()) else { return };
        kebab.data.insert("act".into(), format!("kebab:{key}"));
        if it.zoom {
            to_dropdown(control, "zoom", ZOOMS.iter().find(|z| z.0 == self.zoom).map_or("Normal", |z| z.1), ZOOMS.iter().map(|z| z.1));
        } else if it.callouts {
            for c in nodes_mut(control) {
                if has(c, "st-chips") {
                    for (b, (_, bit)) in nodes_mut(c).zip(CALLOUTS.iter()) {
                        b.data.insert("act".into(), format!("chip:{key}:{bit}"));
                    }
                } else if c.tag == "button" {
                    c.data.insert("act".into(), format!("basic:{key}"));
                }
            }
        } else if it.seg.is_some() || it.sel.as_ref().is_some_and(|s| s.len() <= 3) {
            let opts = it.seg.clone().or_else(|| it.sel.clone()).unwrap_or_default();
            for c in nodes_mut(control) {
                if has(c, "st-seg") {
                    for (b, (v, _)) in nodes_mut(c).zip(opts.iter()) {
                        b.data.insert("act".into(), format!("set:{key}={v}"));
                    }
                }
            }
        } else if it.sel.is_some() {
            let cur = self.setting(&key);
            let shown = self.select_options(&key);
            let label = shown.iter().find(|o| o.0 == cur).map_or(String::new(), |o| o.1.clone());
            to_dropdown(control, &format!("set:{key}"), &label, shown.iter().map(|o| o.1.as_str()));
        } else if let Some([lo, hi, _]) = it.range {
            for c in nodes_mut(control) {
                if c.tag == "input" {
                    c.attrs.insert("type".into(), "range".into());
                    c.attrs.insert("min".into(), lo.to_string());
                    c.attrs.insert("max".into(), hi.to_string());
                    c.data.insert("act".into(), format!("range:{key}"));
                }
            }
        } else if it.num.is_some() {
            for c in nodes_mut(control) {
                if c.tag == "input" {
                    c.attrs.insert("type".into(), "number".into());
                    c.data.insert("act".into(), format!("focus:set:{key}"));
                    let v = self.input_value(&key, c.value.as_deref().unwrap_or(""));
                    c.value = Some(v);
                }
            }
        } else if it.text.is_some() {
            control.attrs.insert("type".into(), "text".into());
            control.data.insert("act".into(), format!("focus:set:{key}"));
            let mut v = self.input_value(&key, control.value.as_deref().unwrap_or(""));
            if it.secret && streamer && self.focus != Some(Field::Setting(key.clone())) {
                v = "\u{2022}".repeat(v.chars().count());
            }
            if v.is_empty() {
                if let Some(ph) = &it.text {
                    control.attrs.insert("placeholder".into(), ph.clone());
                }
            }
            control.value = Some(v);
        } else if control.tag == "label" {
            control.data.insert("act".into(), format!("toggle:{key}"));
            let on = match &it.bool {
                Some(b) => self.setting(&key) == b.split(',').next().unwrap_or(""),
                None => self.setting(&key) == "true",
            };
            if let Some(input) = nodes_mut(control).next() {
                input.attrs.insert("type".into(), "checkbox".into());
                if on {
                    input.attrs.insert("checked".into(), String::new());
                }
            }
        }
    }

    fn decorate_actions(&self, control: &mut Node, it: &Item) {
        let armed = self.armed.as_ref().map(|a| a.0.clone());
        if let Some(action) = &it.action {
            for c in nodes_mut(control) {
                if c.tag == "button" {
                    c.data.insert("act".into(), format!("app:{action}"));
                }
            }
        } else if it.reset {
            for (c, kind) in nodes_mut(control).zip(["repairAirframe", "resetAircraftState", "resetAirframe"]) {
                c.data.insert("act".into(), format!("plugin:{kind}"));
                if armed.as_deref() == Some(kind) {
                    c.kids = vec![Kid::Text { text: "Press again to confirm".into() }];
                }
            }
        }
    }

    fn saves_page(&self) -> Node {
        let content = Node::el("div", "page-main").id("saves-content");
        let Some(data) = self.saves.as_ref().filter(|d| d.get("states").is_some()) else {
            return content.child(Node::el("div", "box").text("Start X-Plane with the A380X to save and load flights."));
        };
        let name = if self.focus == Some(Field::SavesName) { self.edit.display(self.caret_on()) } else { self.saves_name.clone() };
        let mut name_in = Node::new("input").attr("type", "text").attr("maxlength", "64").style("width:280px").act("focus:saves-name").value(&name);
        if name.is_empty() {
            name_in = name_in.attr("placeholder", "Name this save");
        }
        let toolbar = Node::el("div", "study-toolbar")
            .child(name_in)
            .child(Node::el("button", "small primary").attr("type", "button").act("saves:save").text("Save now"))
            .child(Node::el("span", "label dim").text(data.get("status").and_then(Value::as_str).unwrap_or("")));
        let states = data["states"].as_array().cloned().unwrap_or_default();
        let list = if states.is_empty() {
            Node::el("div", "label dim").text("No saved flights yet.")
        } else {
            let th = |t: &str| Node::new("th").text(t);
            let mut table = Node::new("table").style("width:100%").child(Node::new("tr").child(th("Name")).child(th("Kind")).child(th("Saved")).child(th("Size")).child(Node::new("th")));
            for s in &states {
                let id = s.get("id").and_then(Value::as_str).unwrap_or("");
                let err = s.get("error").and_then(Value::as_str);
                let mut actions = Node::new("td").style("white-space:nowrap;text-align:right");
                let btn = |cls: &str, act: &str, t: &str| Node::el("button", cls).attr("type", "button").act(act).text(t);
                if err.is_none() {
                    actions = actions.child(btn("small", &format!("saves:load:{id}"), "Load")).text(" ").child(btn("small grey", &format!("saves:rename:{id}"), "Rename")).text(" ");
                }
                actions = actions.child(btn("small grey", &format!("saves:delete:{id}"), "Delete"));
                let sub = match err {
                    Some(e) => format!("Unreadable: {e}"),
                    None => saves_summary(s),
                };
                let bytes = s.get("bytes").and_then(Value::as_f64).unwrap_or(0.0);
                let size = if bytes > 0.0 { format!("{} kB", ((bytes / 1024.0).round() as i64).max(1)) } else { String::new() };
                let when = s.get("created_unix").and_then(Value::as_f64).map(utc_date).unwrap_or_default();
                let name = s.get("name").and_then(Value::as_str).filter(|n| !n.is_empty()).unwrap_or(id);
                table = table.child(
                    Node::new("tr")
                        .child(Node::new("td").child(Node::new("div").text(name)).child(Node::el("div", "label dim").text(&sub)))
                        .child(Node::new("td").text(&saves_kind(s)))
                        .child(Node::new("td").text(&when))
                        .child(Node::new("td").text(&size))
                        .child(actions),
                );
            }
            table
        };
        let st = data.get("settings").cloned().unwrap_or(json!({}));
        let num = |k: &str, d: f64| st.get(k).and_then(Value::as_f64).unwrap_or(d);
        let flag = |k: &str| st.get(k).and_then(Value::as_bool).unwrap_or(true);
        let interval = num("interval_min", 5.0).to_string();
        let interval_label = INTERVALS.iter().find(|i| i.0 == interval).map_or(interval.clone(), |i| i.1.to_string());
        let row = |label: &str, control: Node| Node::el("div", "row").style("gap:12px;align-items:center;margin:8px 0").child(Node::el("span", "label").style("width:260px").text(label)).child(control);
        let dropdown = |target: &str, label: &str, options: &[String]| {
            let mut n = Node::new("select");
            to_dropdown(&mut n, &format!("saves:{target}"), label, options.iter().map(String::as_str));
            n
        };
        let intervals: Vec<String> = INTERVALS.iter().map(|i| i.1.to_string()).collect();
        let slots: Vec<String> = (1..=10).map(|i: i32| i.to_string()).collect();
        let switch = |field: &str| {
            let mut input = Node::new("input").attr("type", "checkbox");
            if flag(field) {
                input = input.attr("checked", "");
            }
            Node::el("label", "st-switch").act(&format!("saves:{field}")).child(input).child(Node::new("span"))
        };
        let settings_box = Node::el("div", "box")
            .child(Node::new("h3").text("Autosave"))
            .child(row("Autosave interval", dropdown("interval_min", &interval_label, &intervals)))
            .child(row("Rolling autosave slots", dropdown("rolling_slots", &num("rolling_slots", 3.0).to_string(), &slots)))
            .child(row("Save at pushback, take-off, top of descent, landing and the gate", switch("phase_saves")))
            .child(row("Save when X-Plane quits", switch("quit_save")));
        content.child(toolbar).child(Node::el("div", "box").child(Node::new("h3").text("Saved flights")).child(list)).child(settings_box)
    }
}

fn parse_json(text: &str) -> serde_json::Value {
    serde_json::from_str(text).unwrap_or(serde_json::Value::Null)
}

fn from_or_default<T: serde::de::DeserializeOwned + Default>(v: serde_json::Value) -> T {
    serde_json::from_value(v).unwrap_or_default()
}

/// The container the old shell gave each tab's content: a scrolling `page-main`.
fn frame(tab: &str, mut page: Node) -> Node {
    let framed = page.cls.iter().any(|c| matches!(c.as_str(), "page-main" | "study-layout" | "study-main"));
    if framed {
        return page;
    }
    let id = match tab {
        "pushback" => "pb-content",
        "performance" => "perf-content",
        "ground" => "ground-content",
        "loadsheet" => "loadsheet-content",
        "fap" if page.id.as_deref() == Some("fap-content") => return Node::el("div", "page-main").child(page),
        "fap" => return Node::el("div", "page-main").child(Node::new("div").id("fap-content").child(page)),
        other => return Node::el("div", "page-main").id(&format!("{other}-content")).child(page),
    };
    if page.id.as_deref() == Some(id) {
        page.cls.push("page-main".into());
        page
    } else {
        Node::el("div", "page-main").id(id).child(page)
    }
}

fn ground_groups() -> Vec<efb_pages::ground::Group> {
    cached(Source::Pages)["pages"]
        .as_array()
        .and_then(|p| p.iter().find(|x| x["kind"].as_str() == Some("groundServices")))
        .and_then(|p| serde_json::from_value(p["groups"].clone()).ok())
        .unwrap_or_default()
}

/// Whether a loadsheet value is a weight, which the plugin keeps in kg.
fn efb_weight(name: &str) -> bool {
    name.ends_with("_kg") || name.ends_with("/kg_desired")
}

fn efb_shown(name: &str, value: f64, unit: WeightUnit) -> f64 {
    if efb_weight(name) { unit.show(value) } else { value }
}

fn efb_value(name: &str) -> Option<f64> {
    let full = format!("fbw/efb/{name}");
    crate::published::numbers_named(&full).into_iter().find(|(k, _, _)| *k == full).map(|(_, v, _)| v)
}

fn cached(source: Source) -> Arc<Value> {
    super::data::get(source).0.unwrap_or_else(|| Arc::new(Value::Null))
}

fn study_pages() -> Arc<Vec<Value>> {
    thread_local! {
        static PAGES: std::cell::RefCell<Option<(u64, Arc<Vec<Value>>)>> = const { std::cell::RefCell::new(None) };
    }
    let (v, version) = super::data::get(Source::Pages);
    PAGES.with(|c| {
        if let Some((ver, p)) = c.borrow().as_ref().filter(|(ver, _)| *ver == version) {
            let _ = ver;
            return p.clone();
        }
        let mut pages = v.as_ref().and_then(|v| v["pages"].as_array().cloned()).unwrap_or_default();
        efb_pages::study::merge_deep(&mut pages);
        let pages = Arc::new(pages);
        *c.borrow_mut() = Some((version, pages.clone()));
        pages
    })
}

fn failures_model() -> Arc<efb_pages::failures::FailuresModel> {
    thread_local! {
        static MODEL: std::cell::RefCell<Option<(u64, Arc<efb_pages::failures::FailuresModel>)>> = const { std::cell::RefCell::new(None) };
    }
    let (v, version) = super::data::get(Source::Failures);
    MODEL.with(|c| {
        if let Some((_, m)) = c.borrow().as_ref().filter(|(ver, _)| *ver == version) {
            return m.clone();
        }
        let v = v.map(|v| (*v).clone()).unwrap_or(Value::Null);
        let m = Arc::new(match v.get("failures").filter(|l| l.is_array()) {
            Some(list) => efb_pages::failures::FailuresModel::from_list(
                serde_json::from_value(list.clone()).unwrap_or_default(),
                v.get("pending").and_then(|p| serde_json::from_value(p.clone()).ok()).unwrap_or_default(),
            ),
            None => from_or_default(v),
        });
        *c.borrow_mut() = Some((version, m.clone()));
        m
    })
}

fn tab_label(tab: &str) -> &str {
    TABS.iter().find(|t| t.0 == tab).map_or(tab, |t| t.1)
}

fn icon(key: &str) -> Node {
    let mut svg = Node::new("svg");
    for (k, v) in [("viewBox", "0 0 24 24"), ("fill", "none"), ("stroke", "currentColor"), ("stroke-width", "1.7"), ("stroke-linecap", "round"), ("stroke-linejoin", "round")] {
        svg.svgattr.insert(k.into(), v.into());
    }
    for d in ICONS.iter().find(|i| i.0 == key).map_or(&[][..], |i| i.1) {
        let mut a = BTreeMap::new();
        a.insert("d".to_string(), d.to_string());
        a.insert("_d".to_string(), "0".to_string());
        svg.shapes.push(Shape { t: "path".into(), a });
    }
    svg
}

fn set_icon(n: &mut Node, paths: &[&str]) {
    visit(n, &mut |k| {
        if k.tag == "svg" && k.shapes.is_empty() {
            for (a, v) in [("viewBox", "0 0 24 24"), ("width", "18"), ("height", "18"), ("fill", "none"), ("stroke", "currentColor"), ("stroke-width", "1.8")] {
                k.svgattr.insert(a.into(), v.into());
            }
            for d in paths {
                let mut a = BTreeMap::new();
                a.insert("d".to_string(), d.to_string());
                a.insert("_d".to_string(), "0".to_string());
                k.shapes.push(Shape { t: "path".into(), a });
            }
        }
    });
}

/// A closed `select` showing `label`; doc.rs gives it Chromium's menulist
/// look, sized by the widest of `options`.
fn to_dropdown<'a>(n: &mut Node, target: &str, label: &str, options: impl Iterator<Item = &'a str>) {
    n.tag = "select".into();
    n.attrs.remove("type");
    n.data.insert("act".into(), format!("select:{target}"));
    n.data.insert("label".into(), label.to_string());
    n.data.insert("options".into(), options.map(|o| format!("{o}={o}")).collect::<Vec<_>>().join("|"));
    n.value = None;
    n.kids.clear();
}

/// The EFB app's own `.select-list` placement: the select's left and width,
/// below it unless there is more room above, at most the room there less 8 px.
pub(crate) fn select_list_style(anchor: Option<Rect>, items: usize) -> String {
    const ITEM_H: f64 = 35.0;
    let r = anchor.unwrap_or(Rect::new(500.0, 200.0, 300.0, 40.0));
    let below = super::doc::VIEW_H - r.bottom();
    let height = (items as f64 * ITEM_H + 2.0).min(below.max(r.y) - 8.0).max(0.0);
    let top = if below >= height || below >= r.y { r.bottom() } else { r.y - height };
    format!("left:{}px;width:{}px;max-height:{}px;top:{}px", r.x, r.w, height, top)
}

fn decorate_home(mut page: Node) -> Node {
    visit(&mut page, &mut |n| {
        if n.tag == "button" && n.cls.is_empty() && n.kids.iter().any(|k| matches!(k, Kid::Text { text } if text == "Open flight plan")) {
            n.data.insert("act".into(), "tab:flightplan".into());
        }
        if has(n, "home-rem-col") {
            let first = n.kids.iter().any(|k| matches!(k, Kid::Node(c) if c.kids.iter().any(|t| matches!(t, Kid::Text { text } if text == "Checklists"))));
            for b in nodes_mut(n) {
                if has(b, "home-rem-row") {
                    let act = if first || has(b, "pin") { "tab:checklists" } else { "tab:maintenance" };
                    b.data.insert("act".into(), act.into());
                }
            }
        }
    });
    page
}

fn has(n: &Node, c: &str) -> bool {
    n.cls.iter().any(|x| x == c)
}

fn nodes_mut(n: &mut Node) -> impl Iterator<Item = &mut Node> {
    n.kids.iter_mut().filter_map(|k| if let Kid::Node(c) = k { Some(c) } else { None })
}

fn find_cls<'a>(n: &'a mut Node, c: &str) -> Option<&'a mut Node> {
    if has(n, c) {
        return Some(n);
    }
    for k in nodes_mut(n) {
        if let Some(f) = find_cls(k, c) {
            return Some(f);
        }
    }
    None
}

/// The Performance page's airport (`elevation_ft`, `runways[id, heading, tora_m, ...]`) from the FMS navdb.
/// `pcMetar`: wind, OAT and QNH out of a METAR.
pub(super) fn metar_fields(raw: &str) -> Vec<(&'static str, String)> {
    let mut out = Vec::new();
    let words: Vec<&str> = raw.split_whitespace().collect();
    if let Some(w) = words.iter().find_map(|w| {
        let body = w.strip_suffix("KT")?;
        let body = body.split('G').next()?;
        let (dir, spd) = body.split_at(3.min(body.len()));
        ((dir == "VRB" || dir.chars().all(|c| c.is_ascii_digit())) && (2..=3).contains(&spd.len()) && spd.chars().all(|c| c.is_ascii_digit())).then(|| (dir.to_string(), spd.to_string()))
    }) {
        out.push(("wdir", if w.0 == "VRB" { String::new() } else { w.0.parse::<u32>().unwrap_or(0).to_string() }));
        out.push(("wspd", w.1.parse::<u32>().unwrap_or(0).to_string()));
    }
    let temp = |t: &str| -> Option<i32> {
        let (neg, n) = t.strip_prefix('M').map_or((false, t), |n| (true, n));
        (n.len() == 2 && n.chars().all(|c| c.is_ascii_digit())).then(|| n.parse::<i32>().ok().map(|v| if neg { -v } else { v }))?
    };
    if let Some(t) = words.iter().find_map(|w| w.split_once('/').filter(|(_, b)| b.is_empty() || temp(b).is_some()).and_then(|(a, _)| temp(a))) {
        out.push(("oat", t.to_string()));
    }
    let digits4 = |w: &str, p: char| w.strip_prefix(p).filter(|d| d.len() == 4 && d.chars().all(|c| c.is_ascii_digit())).and_then(|d| d.parse::<f64>().ok());
    if let Some(q) = words.iter().find_map(|w| digits4(w, 'Q')) {
        out.push(("qnh", format!("{}", q)));
    } else if let Some(a) = words.iter().find_map(|w| digits4(w, 'A')) {
        out.push(("qnh", format!("{}", (a / 100.0 * 33.8639).round())));
    }
    out
}

/// Rain or drizzle in the METAR's weather groups.
fn metar_wet(raw: &str) -> bool {
    raw.split_whitespace().any(|w| {
        let w = w.trim_start_matches(['-', '+']).trim_start_matches("VC");
        let w = w.strip_prefix("SH").or_else(|| w.strip_prefix("TS")).unwrap_or(w);
        w.starts_with("RA") || w.starts_with("DZ")
    })
}

/// The chart stage's height in CSS pixels, below the source bar and the viewer's tools.
const CHART_STAGE_H: f64 = 700.0;

/// `foSlug`: the phrase key a checklist line is recorded under.
fn fo_slug(text: &str) -> String {
    let mut out = String::new();
    for c in text.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('_') {
            out.push('_');
        }
    }
    out.trim_matches('_').chars().take(60).collect()
}

/// `foResponse`: the recorded answer to a line, or "checked" for one without a set value.
fn fo_response(value: &str) -> String {
    let slug = fo_slug(value);
    if value.is_empty() || value.contains("__") || slug.is_empty() {
        "checked".into()
    } else {
        format!("r_{slug}")
    }
}

/// What a weather input is called in messages; empty for the other inputs.
fn name_of(key: &str) -> &'static str {
    PERF_WEATHER.iter().find(|(k, _)| *k == key).map_or("", |(_, name)| name)
}

/// Rounded, without a minus on zero.
fn whole(v: f64) -> String {
    format!("{}", v.round() as i64)
}

fn tenth(v: f64) -> String {
    format!("{}", (v * 10.0).round() / 10.0)
}

pub(super) fn perf_airport(db: &dyn fms::navdb::NavDatabase, icao: &str) -> Value {
    let Some(ap) = db.airport(icao) else { return json!({ "error": "Unknown airport" }) };
    let ends = db.runways(icao);
    let mag_var = ends.first().map_or(0.0, |r| (r.bearing - r.magnetic_bearing + 180.0).rem_euclid(360.0) - 180.0);
    let runways: Vec<Value> = ends
        .iter()
        .map(|r| {
            let id = r.ident().strip_prefix(icao).unwrap_or(r.ident());
            // shortcut: TORA = TODA = ASDA = LDA = the runway length (no declared distances in the navdb).
            json!({ "id": id, "heading": r.magnetic_bearing, "tora_m": r.length, "toda_m": r.length, "asda_m": r.length, "lda_m": r.length })
        })
        .collect();
    json!({ "elevation_ft": ap.location.alt.unwrap_or(0.0), "lat": ap.location.lat, "lon": ap.location.long, "mag_var": mag_var, "runways": runways })
}

fn visit(n: &mut Node, f: &mut dyn FnMut(&mut Node)) {
    f(n);
    for k in nodes_mut(n) {
        visit(k, f);
    }
}

fn maintenance_of(body: &str) -> Option<Maintenance> {
    let d: Value = serde_json::from_str(body).ok()?;
    let len = |k: &str| d.get(k).and_then(Value::as_array).map_or(0, Vec::len);
    Some(Maintenance {
        legal: d.pointer("/dispatch/legal") != Some(&Value::Bool(false)),
        blocking: d.pointer("/dispatch/blocking").and_then(Value::as_array).map(|a| a.iter().map(jstr).collect()).unwrap_or_default(),
        defects: len("defects"),
        deferrals: len("deferrals"),
        tech_log: len("techLog"),
        airframe_hours: d.get("airframeHours").and_then(Value::as_f64).filter(|h| *h != 0.0),
    })
}

fn saves_kind(s: &Value) -> String {
    let r = s.get("reason");
    match r {
        None | Some(Value::Null) => "Unreadable".into(),
        Some(Value::String(r)) => match r.as_str() {
            "manual" => "Manual",
            "autosave" => "Autosave",
            "quit" => "On quit",
            _ => "",
        }
        .into(),
        Some(o) => match o.get("phase").and_then(Value::as_str) {
            Some("pushback") => "Pushback",
            Some("takeoff") => "Take-off",
            Some("top_of_descent") => "Top of descent",
            Some("landing") => "Landing",
            Some("gate") => "At the gate",
            Some(_) => "Phase",
            None => "",
        }
        .into(),
    }
}

fn saves_summary(s: &Value) -> String {
    let m = s.get("summary").cloned().unwrap_or(json!({}));
    let st = |k: &str| m.get(k).and_then(Value::as_str).unwrap_or("").to_string();
    let mut parts = Vec::new();
    if !st("origin").is_empty() || !st("destination").is_empty() {
        let or = |v: String| if v.is_empty() { "----".to_string() } else { v };
        parts.push(format!("{}-{}", or(st("origin")), or(st("destination"))));
    }
    let ground = m.get("on_ground").and_then(Value::as_bool).unwrap_or(false);
    if ground {
        parts.push("On ground".into());
    } else if let Some(a) = m.get("altitude_ft").and_then(Value::as_f64) {
        parts.push(format!("{} ft", (a / 100.0).round() as i64 * 100));
    }
    if let (Some(k), false) = (m.get("ias_kt").and_then(Value::as_f64), ground) {
        parts.push(format!("{} kt", k.round() as i64));
    }
    if !st("flight_phase").is_empty() {
        parts.push(st("flight_phase").to_uppercase());
    }
    parts.join(" \u{b7} ")
}

fn urlencode(s: &str) -> String {
    s.bytes().map(|b| if b.is_ascii_alphanumeric() || b"-_.~".contains(&b) { (b as char).to_string() } else { format!("%{b:02X}") }).collect()
}

/// `YYYY-MM-DD HH:MMZ` for a Unix time.
pub fn utc_date(unix: f64) -> String {
    let secs = unix.max(0.0) as i64;
    let days = secs.div_euclid(86400);
    let rem = secs.rem_euclid(86400);
    let z = days + 719468;
    let era = z.div_euclid(146097);
    let doe = z - era * 146097;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 };
    let y = yoe + era * 400 + if m <= 2 { 1 } else { 0 };
    format!("{y:04}-{m:02}-{d:02} {:02}:{:02}Z", rem / 3600, rem % 3600 / 60)
}
