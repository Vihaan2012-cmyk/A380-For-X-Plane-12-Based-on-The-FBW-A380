use std::path::PathBuf;
use std::sync::Arc;

use efb_pages::model::StatusModel;
use serde_json::{json, Map, Value};

use super::doc::NodeInfo;
use super::engine::{Backend, Efb};
use super::hit::{self, Rect};
use super::scroll::Scrolls;
use super::text::{key_of, vk, Key, Outcome, TextEdit};

pub(super) struct FileBackend {
    path: PathBuf,
    captured: bool,
    /// Every body the page sent through `route`, for tests that assert on commands.
    pub(super) routes: Vec<String>,
    fms: Option<(fms_host::FmsCore, Arc<fms::navdb::MemoryNavDb>)>,
}

impl FileBackend {
    pub(super) fn new(name: &str) -> Self {
        let path = std::env::temp_dir().join(format!("efb-native-{name}-{}.json", std::process::id()));
        let _ = std::fs::remove_file(&path);
        FileBackend { path, captured: false, routes: Vec::new(), fms: None }
    }
}

impl Backend for FileBackend {
    fn load_settings(&mut self) -> Map<String, Value> {
        std::fs::read_to_string(&self.path).ok().and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }
    fn save_settings(&mut self, values: &Map<String, Value>) -> Result<(), String> {
        let mut all = self.load_settings();
        all.extend(values.clone());
        std::fs::write(&self.path, Value::Object(all).to_string()).map_err(|e| e.to_string())
    }
    fn route(&mut self, _m: &str, _p: &str, b: &str) -> Option<(u16, String)> {
        self.routes.push(b.to_string());
        None
    }
    fn app_action(&mut self, _n: &str) -> Option<String> {
        None
    }
    fn fetch(&mut self, _u: &str) -> Option<(u16, String)> {
        None
    }
    fn status(&mut self) -> StatusModel {
        StatusModel::default()
    }
    fn clipboard_get(&mut self) -> String {
        "pasted".into()
    }
    fn clipboard_set(&mut self, _t: &str) {}
    fn keyboard_capture(&mut self, on: bool) {
        self.captured = on;
    }
    fn fms_snapshot(&mut self) -> Option<fms_host::Snapshot> {
        self.fms.as_ref().map(|(core, _)| core.snapshot())
    }
    fn fms_send(&mut self, commands: Vec<fms_host::HostCommand>) {
        let (core, db) = self.fms.as_mut().unwrap();
        for command in commands {
            core.command(&**db, fms_host::Envelope { id: 1, command });
        }
    }
    fn navdb(&mut self) -> Option<Arc<dyn fms::navdb::NavDatabase + Send + Sync>> {
        self.fms.as_ref().map(|(_, db)| db.clone() as _)
    }
}

fn info(parent: Option<usize>, act: Option<&str>) -> NodeInfo {
    NodeInfo { parent, tag: "div".into(), act: act.map(str::to_string), ..Default::default() }
}

#[test]
fn hit_finds_the_topmost_element_and_its_act() {
    let mut nodes = vec![info(None, None), info(Some(0), Some("tab:home")), info(Some(1), None), info(Some(0), Some("overlay"))];
    let boxes = vec![Rect::new(0., 0., 100., 100.), Rect::new(10., 10., 50., 50.), Rect::new(20., 20., 10., 10.), Rect::new(0., 0., 100., 100.)];
    nodes[3].hidden = true;
    let h = hit::hit(&nodes, &boxes, &|_| 0.0, 25., 25.).unwrap();
    assert_eq!(h.node, 2);
    assert_eq!(h.act, Some((1, "tab:home".into())));
    nodes[3].hidden = false;
    nodes[3].layer = 50;
    assert_eq!(hit::hit(&nodes, &boxes, &|_| 0.0, 25., 25.).unwrap().act, Some((3, "overlay".into())));
}

#[test]
fn hit_honours_clips_and_scroll_offsets() {
    let mut nodes = vec![info(None, None), info(Some(0), None), info(Some(1), Some("row:a")), info(Some(1), Some("row:b"))];
    nodes[1].clips = true;
    nodes[1].scroller = Some("list".into());
    let boxes = vec![Rect::new(0., 0., 500., 500.), Rect::new(0., 0., 100., 100.), Rect::new(0., 0., 100., 80.), Rect::new(0., 80., 100., 80.)];
    let at = |top: f64, y: f64| hit::hit(&nodes, &boxes, &|_| top, 50., y).and_then(|h| h.act).map(|a| a.1);
    assert_eq!(at(0., 90.), Some("row:b".into()));
    assert_eq!(at(0., 150.), None, "row b below the clip is not hit");
    assert_eq!(at(70., 50.), Some("row:b".into()), "scrolled up by 70 px");
    assert_eq!(hit::max_scroll(&nodes, &boxes, 1), 60.);
    assert_eq!(hit::hit(&nodes, &boxes, &|_| 0., 50., 50.).unwrap().scroller, Some((1, "list".into())));
}

#[test]
fn scroll_clamps_and_flings_decay() {
    let mut s = Scrolls::default();
    s.set_max("a", 300.);
    assert!(s.by("a", 500.));
    assert_eq!(s.top("a"), 300.);
    s.set("a", 0.);
    s.fling("a", 2.0);
    let mut last = 0.;
    for _ in 0..200 {
        s.tick(16.);
        assert!(s.top("a") >= last);
        last = s.top("a");
    }
    assert!(!s.moving());
    assert!(last > 100. && last <= 300., "{last}");
    assert!(s.to_json().starts_with("{\"a\":"));
}

#[test]
fn text_editing() {
    let mut t = TextEdit::new("abc", false, Some(5));
    assert_eq!(t.apply(Key::Left), Outcome::Moved);
    assert_eq!(t.apply(Key::Char('X')), Outcome::Edited);
    assert_eq!(t.display(true), "abX|c");
    assert_eq!(t.apply(Key::Backspace), Outcome::Edited);
    assert_eq!(t.apply(Key::Delete), Outcome::Edited);
    assert_eq!(t.text, "ab");
    assert_eq!(t.apply(Key::Paste("12345".into())), Outcome::Edited);
    assert_eq!(t.text, "ab123", "max length 5");
    t.apply(Key::SelectAll);
    t.apply(Key::Char('z'));
    assert_eq!((t.text.as_str(), t.caret), ("z", 1));
    let mut n = TextEdit::new("", true, None);
    n.apply(Key::Paste("1a2.5".into()));
    assert_eq!(n.text, "12.5");
    assert_eq!(n.apply(Key::Enter), Outcome::Commit);
    assert_eq!(n.apply(Key::Escape), Outcome::Release);
    let clip = || "c".to_string();
    assert_eq!(key_of(0, vk::LEFT, vk::DOWN_FLAG, &clip), Some(Key::Left));
    assert_eq!(key_of('%' as u32, vk::LEFT, vk::DOWN_FLAG, &clip), Some(Key::Left));
    assert_eq!(key_of('a' as u32, vk::A, vk::DOWN_FLAG, &clip), Some(Key::Char('a')));
    assert_eq!(key_of('v' as u32, vk::V, vk::DOWN_FLAG | vk::CTRL_FLAG, &clip), Some(Key::Paste("c".into())));
    assert_eq!(key_of('a' as u32, vk::A, vk::UP_FLAG, &clip), None);
}

fn page(efb: &mut Efb<FileBackend>) -> String {
    efb.tick(1.0);
    efb.document().map(str::to_string).unwrap_or_default()
}

fn click(efb: &mut Efb<FileBackend>, act: &str) {
    let nodes = efb.nodes().to_vec();
    let idx = hit::find_act(&nodes, act).unwrap_or_else(|| panic!("no element with act {act}"));
    let mut boxes = vec![Rect::default(); nodes.len()];
    boxes[0] = Rect::new(0., 0., 1430., 1000.);
    let mut p = Some(idx);
    while let Some(i) = p {
        boxes[i] = Rect::new(100., 100., 40., 20.);
        p = nodes[i].parent.filter(|&q| q != 0);
    }
    efb.set_boxes(boxes);
    assert!(efb.pointer(110., 105., 0, 0));
    assert!(efb.pointer(110., 105., 2, 0));
}

#[test]
fn settings_toggle_round_trips_through_the_settings_file() {
    let mut efb = Efb::new(FileBackend::new("toggle"));
    efb.locked = false;
    efb.activate("tab:settings");
    let html = page(&mut efb);
    assert!(html.contains("data-act=\"toggle:xphfbw.encoderAccel\""));
    assert!(html.contains("data-cs=\""));
    click(&mut efb, "toggle:xphfbw.encoderAccel");
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&efb.backend.path).unwrap()).unwrap();
    assert_eq!(saved["xphfbw.encoderAccel"], Value::Bool(true));
    assert!(saved["xphfbw.userKeys"].as_str().unwrap().contains("xphfbw.encoderAccel"));
    let path = efb.backend.path.clone();
    let mut again = Efb::new(FileBackend { path: path.clone(), captured: false, routes: Vec::new(), fms: None });
    again.locked = false;
    again.activate("tab:settings");
    let html = page(&mut again);
    let at = html.find("data-act=\"toggle:xphfbw.encoderAccel\"").unwrap();
    let input = &html[at..at + html[at..].find("</label>").unwrap()];
    assert!(input.contains(" checked=\"\""), "the reloaded page shows the switch on");
    let _ = std::fs::remove_file(path);
}

#[test]
fn the_aircraft_state_buttons_do_what_they_say() {
    let mut efb = Efb::new(FileBackend::new("state-buttons"));
    efb.locked = false;
    efb.activate("tab:settings");
    efb.activate(&format!("st-cat:{}", efb_pages::settings::SettingsTable::bundled().categories.iter().position(|c| c.name == "Realism").unwrap()));
    let html = page(&mut efb);
    for (kind, label) in [("repairAirframe", "Repair airframe"), ("resetAircraftState", "Reset state"), ("resetAirframe", "New airframe")] {
        let at = html.find(&format!("data-act=\"plugin:{kind}\"")).unwrap();
        assert!(html[at..].split("</button>").next().unwrap().ends_with(label), "{kind}");
    }
}

#[test]
fn text_field_focus_keyboard_and_commit() {
    let mut efb = Efb::new(FileBackend::new("text"));
    efb.locked = false;
    efb.activate("tab:settings");
    page(&mut efb);
    efb.activate("focus:set:xphfbw.registration");
    assert!(efb.backend.captured);
    let html = page(&mut efb);
    assert!(html.contains("id=\"efbn-kb\""), "on-screen keyboard shown");
    efb.activate("kb:char:70");
    assert!(efb.key('-' as u32, 0xBD, vk::DOWN_FLAG));
    efb.activate("kb:char:88");
    assert!(efb.key(27, vk::ESCAPE, vk::DOWN_FLAG), "Esc releases");
    assert!(!efb.backend.captured);
    let saved: Value = serde_json::from_str(&std::fs::read_to_string(&efb.backend.path).unwrap()).unwrap();
    assert_eq!(saved["xphfbw.registration"], Value::String("F-X".into()));
    assert!(!efb.key('a' as u32, vk::A, vk::DOWN_FLAG), "keys go back to X-Plane");
    let _ = std::fs::remove_file(&efb.backend.path);
}

/// #125: the failures and breakers lists must sit inside a scroll container,
/// or the wheel has nothing to move and `failures_scroll_top` stays at zero.
#[test]
fn the_failures_and_breakers_pages_scroll() {
    let _g = crate::failures::tests::serial();
    for tab in ["failures", "breakers"] {
        let mut efb = Efb::new(FileBackend::new(tab));
        efb.locked = false;
        efb.activate(&format!("tab:{tab}"));
        page(&mut efb);
        let nodes = efb.nodes().to_vec();
        let id = if tab == "failures" { "failures-content" } else { "breakers-content" };
        let Some(mut at) = nodes.iter().position(|n| n.id.as_deref() == Some(id)) else {
            panic!("{tab}: no {id} node");
        };
        // What `failures_scroll_top` walks: the list only moves if one of its own
        // ancestors is a scroll container (#125).
        let mut found = None;
        loop {
            if nodes[at].scroller.is_some() {
                found = nodes[at].scroller.clone();
                break;
            }
            match nodes[at].parent {
                Some(p) => at = p,
                None => break,
            }
        }
        assert!(found.is_some(), "{tab}: {id} has no scroll container above it, so the wheel has nothing to move");
    }
}

#[test]
fn drag_scrolls_instead_of_tapping_and_wheel_scrolls() {
    let mut efb = Efb::new(FileBackend::new("drag"));
    efb.locked = false;
    efb.activate("tab:settings");
    page(&mut efb);
    let nodes = efb.nodes().to_vec();
    let inside = |i: usize, list: usize| {
        let mut p = nodes[i].parent;
        while let Some(q) = p {
            if q == list {
                return true;
            }
            p = nodes[q].parent;
        }
        false
    };
    let (list, row) = (0..nodes.len())
        .filter(|&l| nodes[l].scroller.is_some() && nodes[l].id.is_none())
        .find_map(|l| (l + 1..nodes.len()).find(|&i| nodes[i].act.as_deref().is_some_and(|a| a.starts_with("toggle:")) && inside(i, l)).map(|r| (l, r)))
        .expect("a settings scroller holding a switch");
    let id = nodes[list].scroller.clone().unwrap();
    let mut boxes = vec![Rect::default(); nodes.len()];
    let mut p = nodes[list].parent;
    while let Some(i) = p {
        boxes[i] = Rect::new(0., 0., 1430., 1000.);
        p = nodes[i].parent;
    }
    boxes[list] = Rect::new(200., 100., 800., 500.);
    let mut p = nodes[row].parent;
    while let Some(i) = p.filter(|&i| i != list) {
        boxes[i] = Rect::new(200., 100., 800., 1800.);
        p = nodes[i].parent;
    }
    boxes[row] = Rect::new(250., 150., 100., 30.);
    efb.set_boxes(boxes);
    let before = std::fs::read_to_string(&efb.backend.path).unwrap_or_default();
    efb.tick(100.);
    efb.pointer(260., 160., 0, 0);
    efb.tick(116.);
    efb.pointer(260., 120., 1, 0);
    efb.tick(132.);
    efb.pointer(260., 80., 1, 0);
    efb.pointer(260., 80., 2, 0);
    assert_eq!(efb.scrolls.top(&id), 80.);
    assert_eq!(std::fs::read_to_string(&efb.backend.path).unwrap_or_default(), before, "a drag is not a tap");
    efb.tick(400.);
    assert!(efb.scrolls.top(&id) > 80., "momentum after release");
    let t = efb.scrolls.top(&id);
    efb.pointer(300., 300., 4, 1);
    efb.pointer(300., 300., 4, 1);
    efb.tick(430.);
    let mid = efb.scrolls.top(&id);
    assert!(mid < t && mid > t - 96., "a wheel step glides, not jumps: {t} -> {mid}");
    efb.tick(1400.);
    assert_eq!(efb.scrolls.top(&id), (t - 96.).max(0.));
    assert!(efb.scroll_json().contains(&id));
}

#[test]
fn pseudo_elements_become_children() {
    let sheet = super::style::prepare(".st-switch span::after{content:'';position:absolute;} .x:before{content:'\\2713'}");
    assert!(sheet.css.contains(".st-switch span > efbn-after"));
    assert_eq!(sheet.pseudo.len(), 2);
    assert_eq!(sheet.pseudo[1].content.as_deref(), Some("\u{2713}"));
}

#[test]
fn selects_get_the_menulist_look_and_the_app_list() {
    let mut efb = Efb::new(FileBackend::new("select"));
    efb.locked = false;
    efb.activate("tab:settings");
    let html = page(&mut efb);
    assert!(html.contains("class=\"st-sel efbn-sel\"") || html.contains("efbn-sel\""), "closed select rebuilt");
    assert!(html.contains("<div") && html.contains("class=\"efbn-sel-a\""), "arrow drawn");
    efb.activate("select:zoom");
    let html = page(&mut efb);
    assert!(html.contains("class=\"select-list no-drag-scroll\""));
    assert!(html.contains("class=\"select-item on\""));
    assert_eq!(super::engine::select_list_style(Some(Rect::new(100., 900., 200., 40.)), 3), "left:100px;width:200px;max-height:107px;top:793px");
}

#[test]
#[ignore]
fn page_build_times() {
    let _g = crate::failures::tests::serial();
    let mut efb = Efb::new(FileBackend::new("times"));
    for tab in ["home", "study", "failures", "breakers", "components", "maintenance", "wear", "ground", "pushback", "loadsheet", "checklists", "settings", "performance", "fap", "atc"] {
        efb.activate(&format!("tab:{tab}"));
        let t = std::time::Instant::now();
        efb.document();
        let first = t.elapsed().as_secs_f64() * 1e3;
        efb.activate("dismiss");
        let t = std::time::Instant::now();
        efb.document();
        eprintln!("{tab:12} first {first:7.1} ms, unchanged rebuild {:6.1} ms, {} elements", t.elapsed().as_secs_f64() * 1e3, efb.nodes().len());
    }
}

#[test]
#[ignore]
fn data_source_times() {
    let _g = crate::failures::tests::serial();
    use crate::study::web;
    let time = |name: &str, f: &dyn Fn() -> String| {
        let t = std::time::Instant::now();
        let s = f();
        eprintln!("{name:18} {:7.1} ms {:8} bytes", t.elapsed().as_secs_f64() * 1e3, s.len());
    };
    for _ in 0..2 {
        time("pages_json", &web::pages_json);
        time("failures_json", &web::failures_json);
        time("breakers_json", &web::breakers_json);
        time("components_json", &web::components_json);
        time("maintenance_json", &web::maintenance_json);
        time("wear_json", &web::wear_json);
    }
}

#[test]
#[ignore]
fn fap_first_button_style() {
    let _g = crate::failures::tests::serial();
    let mut efb = Efb::new(FileBackend::new("fap"));
    efb.activate("tab:fap");
    let html = efb.document().unwrap().to_string();
    std::fs::write(std::env::var("FAP_DUMP").unwrap_or("fap.html".into()), &html).unwrap();
    let i = html.find("CABIN STATUS").unwrap();
    let start = html[..i].rfind("<button").unwrap();
    eprintln!("{}", &html[start..i + 20]);
}

#[test]
#[ignore]
fn failures_diagram_dump() {
    let _g = crate::failures::tests::serial();
    let mut efb = Efb::new(FileBackend::new("failures"));
    efb.activate("tab:failures");
    efb.activate("fail:open:part-separation");
    let html = efb.document().unwrap().to_string();
    std::fs::write(std::env::var("FAIL_DUMP").unwrap_or("failures.html".into()), &html).unwrap();
    eprintln!("ff-family {} ff-diagram {} svg {}", html.matches("ff-family").count(), html.matches("ff-diagram").count(), html.matches("<svg").count());
}

#[test]
fn ground_plan_chips_and_hint_reach_the_document() {
    let _g = crate::failures::tests::serial();
    let mut efb = Efb::new(FileBackend::new("ground"));
    efb.locked = false;
    efb.activate("tab:ground");
    let html = page(&mut efb);
    assert!(html.contains(">CHOCKS</text>") && html.contains(">TUG</text>"), "chip names are written into <text>");
    assert!(html.contains("Tap a door, a cowl or a service"));
}

/// The only door controls were the plan's SVG chips, which the native EFB
/// cannot hit-test, so no door could be opened from the ground tab at all.
#[test]
fn the_ground_tab_can_open_every_door() {
    let _g = crate::failures::tests::serial();
    let mut efb = Efb::new(FileBackend::new("door-rows"));
    efb.locked = false;
    efb.activate("tab:ground");
    let html = page(&mut efb);
    for name in ["M1L", "M5R", "U1L", "U3R", "CARGO_FWD", "CARGO_AFT"] {
        assert!(html.contains(&format!("data-act=\"gs:door:{name}\"")), "{name} has no pressable row");
    }
    click(&mut efb, "gs:door:M1L");
    let sent = efb.backend.routes.join("\n");
    assert!(sent.contains("fbw/door/M1L/toggle"), "the row must issue the door command, sent: {sent}");
}

#[test]
fn performance_tabs_options_inputs_and_calculate_work() {
    let mut efb = Efb::new(FileBackend::new("perf"));
    efb.locked = false;
    efb.activate("tab:performance");
    assert!(page(&mut efb).contains("data-act=\"pc:calc:to\""));
    efb.activate("pc:to:thrust=TOGA");
    page(&mut efb);
    assert_eq!(efb.perf.to.get("thrust").map(String::as_str), Some("TOGA"));
    efb.activate("focus:pc:to:oat");
    page(&mut efb);
    efb.activate("kb:char:50");
    efb.activate("kb:char:53");
    assert!(efb.key(27, vk::ESCAPE, vk::DOWN_FLAG));
    assert_eq!(efb.perf.to.get("oat").map(String::as_str), Some("25"));
    efb.activate("pc:calc:to");
    assert!(efb.perf.calc_to);
    efb.activate("pc:tab:ldg");
    assert!(page(&mut efb).contains("data-act=\"pc:calc:ldg\""));
}

#[test]
fn performance_airport_comes_from_the_navdb() {
    let db = fms::navdb::MemoryNavDb::from_fixture_json(include_str!("../../crates/fms/tests/fixtures/navdb.json")).unwrap();
    let ap = super::engine::perf_airport(&db, "EGLL");
    let ids: Vec<&str> = ap["runways"].as_array().unwrap().iter().filter_map(|r| r["id"].as_str()).collect();
    assert!(ids.contains(&"09L"), "{ids:?}");
    assert!(ap["runways"][0]["tora_m"].as_f64().unwrap() > 3000.);
    assert_eq!(super::engine::perf_airport(&db, "ZZZZ")["error"], "Unknown airport");
}

#[test]
fn a_settings_slider_drags_and_saves() {
    let mut efb = Efb::new(FileBackend::new("slider"));
    efb.locked = false;
    efb.activate("tab:settings");
    efb.activate("st-cat:1");
    let html = page(&mut efb);
    for key in ["SOUND_LEVEL_MASTER", "SOUND_LEVEL_FBW"] {
        let act = &format!("range:{key}");
        assert!(html.contains(&format!("data-act=\"{act}\"")), "no slider act in the page");
        let at = html.find(&format!("data-act=\"{act}\"")).unwrap();
        let tag = &html[html[..at].rfind('<').unwrap()..at + html[at..].find('>').unwrap()];
        assert!(tag.contains("width:220px"), "the slider has no width, so it can't be drawn or pressed: {tag}");
        let nodes = efb.nodes().to_vec();
        let idx = hit::find_act(&nodes, act).unwrap_or_else(|| panic!("no element with act {act}"));
        let mut boxes = vec![Rect::default(); nodes.len()];
        boxes[0] = Rect::new(0., 0., 1430., 1000.);
        let mut p = Some(idx);
        while let Some(i) = p {
            boxes[i] = Rect::new(100., 100., 200., 20.);
            p = nodes[i].parent.filter(|&q| q != 0);
        }
        efb.set_boxes(boxes);
        assert!(efb.pointer(150., 110., 0, 0));
        assert!(efb.pointer(200., 110., 1, 0));
        assert!(efb.pointer(200., 110., 2, 0));
        let saved: Value = serde_json::from_str(&std::fs::read_to_string(&efb.backend.path).unwrap()).unwrap();
        assert_eq!(saved[key], "50");
    }
}

#[test]
fn metar_gives_wind_oat_and_qnh() {
    let f = |m: &str| super::engine::metar_fields(m).into_iter().map(|(k, v)| format!("{k}={v}")).collect::<Vec<_>>().join(" ");
    assert_eq!(f("EGLL 031020Z 24012G22KT 9999 -RA BKN012 08/M02 Q1003"), "wdir=240 wspd=12 oat=8 qnh=1003");
    assert_eq!(f("KJFK 031051Z VRB03KT 10SM M05/M10 A3012"), "wdir= wspd=3 oat=-5 qnh=1020");
    assert_eq!(f(""), "");
}

#[test]
fn from_aircraft_fills_the_performance_inputs() {
    let mut efb = Efb::new(FileBackend::new("perf-ac"));
    efb.locked = false;
    efb.activate("tab:performance");
    efb.perf_vars = [("A32NX_AIRFRAME_GW", 512_340.0), ("A32NX_AIRFRAME_GW_CG_PERCENT_MAC", 31.27), ("AMBIENT TEMPERATURE", 21.4), ("SEA LEVEL PRESSURE", 1008.6), ("AMBIENT WIND DIRECTION", 271.0), ("AMBIENT WIND VELOCITY", 9.6)]
        .into_iter()
        .map(|(k, v)| (k.to_string(), v))
        .collect();
    efb.activate("pc:aircraft:to");
    let g = |k: &str| efb.perf.to.get(k).cloned().unwrap_or_default();
    assert_eq!((g("tow"), g("cg"), g("oat"), g("qnh"), g("wdir"), g("wspd")), ("512.3".into(), "31.3".into(), "21".into(), "1009".into(), "271".into(), "10".into()));
}

/// An EFB on the Performance page beside an FMS with EGLL 09L to KJFK 04R and weights entered.
fn efb_with_fms(name: &str) -> Efb<FileBackend> {
    use fms::service::{Command as Plan, PlanRef};
    use fms_data::{Command, Entry};
    use fms_host::HostCommand;
    let db = fms::navdb::MemoryNavDb::from_fixture_json(include_str!("../../crates/fms/tests/fixtures/navdb.json")).unwrap();
    let mut backend = FileBackend::new(name);
    backend.fms = Some((fms_host::FmsCore::new(), Arc::new(db)));
    let enter = |entry| HostCommand::Perf(Command::Enter { plan: 0, entry });
    backend.fms_send(vec![
        HostCommand::Plan(Plan::NewCityPair { from: "EGLL".into(), to: "KJFK".into(), alternate: None, plan: PlanRef::Active }),
        HostCommand::Plan(Plan::SetOriginRunway { runway: "EGLL09L".into(), plan: PlanRef::Active, alternate: false }),
        HostCommand::Plan(Plan::SetDestinationRunway { runway: "KJFK04R".into(), plan: PlanRef::Active, alternate: false }),
        HostCommand::Plan(Plan::TemporaryInsert),
        enter(Entry::ZeroFuelWeightKg(Some(340_000.))),
        enter(Entry::BlockFuelKg(Some(90_000.))),
    ]);
    let mut efb = Efb::new(backend);
    efb.locked = false;
    efb.activate("tab:performance");
    efb
}

#[test]
fn takeoff_performance_goes_from_the_mfd_and_back() {
    let mut efb = efb_with_fms("perf-mfd-to");
    let pd = |efb: &mut Efb<FileBackend>| efb.backend.fms_snapshot().unwrap().perf[&0].clone();
    efb.activate("pc:to:tora=1500");
    efb.activate("pc:mfd:to");
    let html = page(&mut efb);
    assert!(html.contains("From the MFD: EGLL 09L, TOW, packs, anti-ice"), "{html}");
    let g = |k: &str| efb.perf.to.get(k).cloned().unwrap_or_default();
    assert_eq!((g("icao"), g("rwy"), g("tora"), g("tow"), g("packs"), g("ai")), ("EGLL".into(), "09L".into(), "".into(), "428.5".into(), "ON".into(), "OFF".into()));
    assert!(!html.contains("pc:send:to"), "nothing to send before CALCULATE");

    efb.activate("pc:calc:to");
    assert!(page(&mut efb).contains("data-act=\"pc:send:to\""));
    assert_eq!(pd(&mut efb).v1, None);
    efb.activate("pc:send:to");
    let (_, r) = efb_pages::perf::takeoff_result(&efb.perf_view()).unwrap();
    let sent = pd(&mut efb);
    assert_eq!((sent.v1, sent.vr, sent.v2, sent.flex_takeoff_temperature), (Some(r.v1), Some(r.vr), Some(r.v2), r.flex));
    assert!(r.flex.is_some() && sent.airliner_flex_lvar() == r.flex.unwrap());
    assert_eq!(sent.takeoff_ths_for, Some(33.));
    assert!(page(&mut efb).contains("Sent to the MFD: V1 "));

    efb.activate("pc:to:icao=KJFK");
    efb.activate("pc:to:tow=330");
    efb.activate("pc:calc:to");
    efb.activate("pc:send:to");
    assert!(page(&mut efb).contains("Not sent: the MFD has EGLL 09L, this result is for KJFK 04R"));
    assert_eq!(pd(&mut efb), sent);

    efb.activate("pc:mfd:to");
    efb.activate("pc:to:thrust=DERATE");
    efb.activate("pc:calc:to");
    efb.activate("pc:send:to");
    assert!(page(&mut efb).contains("does not take a derated takeoff"));
    assert_eq!(pd(&mut efb), sent);
}

#[test]
fn a_takeoff_shift_shortens_the_runway() {
    let mut efb = efb_with_fms("perf-mfd-shift");
    efb.activate("pc:mfd:to");
    let full = efb_pages::perf::to_params(&efb.perf_view());
    efb.backend.fms_send(vec![fms_host::HostCommand::Perf(fms_data::Command::Enter { plan: 0, entry: fms_data::Entry::TakeoffShift(Some(500.)) })]);
    efb.activate("pc:mfd:to");
    let short = efb_pages::perf::to_params(&efb.perf_view());
    for (a, b) in [(full.tora, short.tora), (full.toda, short.toda), (full.asda, short.asda)] {
        assert!((a - b - 500.).abs() < 1., "{a} {b}");
    }
}

#[test]
fn landing_performance_goes_from_the_mfd_and_back() {
    let mut efb = efb_with_fms("perf-mfd-ldg");
    efb.activate("pc:mfd:ldg");
    assert!(page(&mut efb).contains("From the MFD: KJFK 04R. Not in the MFD yet: LW, CG"));
    for set in ["lw=380", "wdir=20", "wspd=15", "oat=4", "qnh=1009", "conf=3"] {
        efb.activate(&format!("pc:ldg:{set}"));
    }
    efb.activate("pc:calc:ldg");
    efb.activate("pc:send:ldg");
    let (_, r) = efb_pages::perf::landing_result(&efb.perf_view()).unwrap();
    let pd = efb.backend.fms_snapshot().unwrap().perf[&0].clone();
    assert_eq!((pd.approach_wind_direction, pd.approach_wind_magnitude, pd.approach_temperature, pd.approach_qnh), (Some(20.), Some(15.), Some(4.), Some(1009.)));
    assert_eq!((pd.pilot_vapp, pd.approach_flaps_three_selected), (Some(r.vapp), true));

    efb.perf.ldg.clear();
    efb.activate("pc:mfd:ldg");
    let g = |k: &str| efb.perf.ldg.get(k).cloned().unwrap_or_default();
    assert_eq!((g("icao"), g("rwy"), g("wdir"), g("wspd"), g("oat"), g("qnh"), g("conf")), ("KJFK".into(), "04R".into(), "20".into(), "15".into(), "4".into(), "1009".into(), "3".into()));
}

/// One flight loop of the host's weather, with X-Plane's answer for every airport.
fn weather_tick(efb: &mut Efb<FileBackend>, now: f64, weather: Option<(f64, f64, f64, f64)>) -> usize {
    let due = efb.perf_weather_due(now);
    for (kind, ap) in &due {
        efb.perf_weather_in(kind, &ap.icao, weather.map(|(d, s, t, q)| super::engine::PerfWeather::simulated(&ap.icao, d, s, t, q)));
    }
    due.len()
}

fn landing_weather(efb: &Efb<FileBackend>) -> [String; 4] {
    ["wdir", "wspd", "oat", "qnh"].map(|k| efb.perf.ldg.get(k).cloned().unwrap_or("-".into()))
}

fn mfd_weather(efb: &mut Efb<FileBackend>) -> [Option<f64>; 4] {
    let pd = efb.backend.fms_snapshot().unwrap().perf[&0].clone();
    [pd.approach_wind_direction, pd.approach_wind_magnitude, pd.approach_temperature, pd.approach_qnh]
}

#[test]
fn default_weather_is_never_sent() {
    let mut efb = efb_with_fms("perf-no-weather");
    efb.activate("pc:mfd:ldg");
    efb.activate("pc:tab:ldg");
    assert_eq!(weather_tick(&mut efb, 0., None), 1);
    assert!(page(&mut efb).contains("No weather for KJFK: wind, OAT, QNH at default values"));
    efb.activate("pc:ldg:lw=380");
    efb.activate("pc:calc:ldg");
    efb.activate("pc:send:ldg");
    assert!(page(&mut efb).contains("Left out, not known: wind, OAT, QNH"));
    assert_eq!(mfd_weather(&mut efb), [None; 4]);
    assert!(efb.backend.fms_snapshot().unwrap().perf[&0].pilot_vapp.is_some());

    // One value typed: that one goes.
    efb.activate("pc:ldg:qnh=1021");
    efb.activate("pc:calc:ldg");
    efb.activate("pc:send:ldg");
    assert!(page(&mut efb).contains("QNH. Check its PERF page. Left out, not known: wind, OAT"));
    assert_eq!(mfd_weather(&mut efb), [None, None, None, Some(1021.)]);
}

#[test]
fn the_destinations_weather_fills_in_and_goes_to_the_mfd() {
    let mut efb = efb_with_fms("perf-weather");
    efb.activate("pc:tab:ldg");
    assert_eq!(weather_tick(&mut efb, 0., None), 0, "no airport yet");
    efb.activate("pc:mfd:ldg");
    assert_eq!(weather_tick(&mut efb, 0., Some((30., 8.2, 5.6, 1028.4))), 1);
    let magnetic = efb.perf.ldg["wdir"].clone();
    assert!(["42", "43"].contains(&magnetic.as_str()), "{magnetic}");
    assert_eq!(landing_weather(&efb), [magnetic.as_str(), "8", "6", "1028"]);
    assert!(page(&mut efb).contains("Weather from X-Plane at KJFK"));
    efb.activate("pc:ldg:lw=380");
    efb.activate("pc:calc:ldg");
    efb.activate("pc:send:ldg");
    assert!(page(&mut efb).contains("CONF FULL, wind, OAT, QNH. Check"));
    assert_eq!(mfd_weather(&mut efb), [magnetic.parse().ok(), Some(8.), Some(6.), Some(1028.)]);

    // A shown result keeps its weather until the next CALCULATE.
    assert_eq!(weather_tick(&mut efb, 30_000., None), 0);
    assert_eq!(weather_tick(&mut efb, 61_000., Some((30., 12., 7., 1026.))), 1);
    assert!(efb.perf.calc_ldg);
    assert_eq!(landing_weather(&efb)[1..], ["8", "6", "1028"]);
    // What this page sent is not taken for the pilot's own.
    efb.activate("pc:mfd:ldg");
    efb.activate("pc:calc:ldg");
    assert_eq!(landing_weather(&efb)[1..], ["12", "7", "1026"]);

    // The pilot's own is.
    efb.backend.fms_send(vec![fms_host::HostCommand::Perf(fms_data::Command::Enter { plan: 0, entry: fms_data::Entry::ApproachQnh(Some(1001.)) })]);
    efb.activate("pc:mfd:ldg");
    weather_tick(&mut efb, 130_000., Some((30., 14., 9., 1025.)));
    assert_eq!(landing_weather(&efb)[1..], ["14", "9", "1001"]);

    // The air at altitude does not replace it.
    efb.perf_vars = [("A32NX_AIRFRAME_GW".to_string(), 390_000.), ("AMBIENT TEMPERATURE".into(), -50.), ("AMBIENT WIND VELOCITY".into(), 90.)].into();
    efb.activate("pc:aircraft:ldg");
    assert_eq!((efb.perf.ldg["lw"].as_str(), efb.perf.ldg["oat"].as_str(), efb.perf.ldg["wspd"].as_str()), ("390", "9", "14"));

    // Another airport drops all but typed values.
    efb.activate("pc:ldg:icao=EGLL");
    assert_eq!(landing_weather(&efb), ["-", "-", "-", "-"]);
}

#[test]
fn typed_weather_stays_until_it_is_emptied() {
    let mut efb = efb_with_fms("perf-typed");
    efb.activate("pc:tab:ldg");
    efb.activate("pc:mfd:ldg");
    let type_in = |efb: &mut Efb<FileBackend>, key: &str, text: &str| {
        efb.activate(&format!("focus:pc:ldg:{key}"));
        for _ in 0..6 {
            efb.key(8, vk::BACK, vk::DOWN_FLAG);
        }
        text.chars().for_each(|c| efb.activate(&format!("kb:char:{}", c as u32)));
        efb.key(27, vk::ESCAPE, vk::DOWN_FLAG);
    };
    type_in(&mut efb, "wspd", "20");
    type_in(&mut efb, "oat", "-3");
    weather_tick(&mut efb, 0., Some((30., 8., 6., 1028.)));
    assert_eq!(landing_weather(&efb), ["-", "20", "-3", "1028"], "a typed wind is not given another direction");
    efb.activate("focus:pc:ldg:qnh");
    efb.key(27, vk::ESCAPE, vk::DOWN_FLAG);
    weather_tick(&mut efb, 61_000., Some((30., 8., 6., 1027.)));
    assert_eq!(landing_weather(&efb)[3], "1027", "looking at a field is not typing in it");
    type_in(&mut efb, "oat", "");
    assert_eq!(landing_weather(&efb)[2], "6");
    efb.activate("pc:ldg:icao=EGLL");
    assert_eq!(landing_weather(&efb), ["-", "20", "-", "-"]);
}

#[test]
fn a_metar_or_a_calm_wind_fills_in_too() {
    use super::engine::PerfWeather;
    let mut efb = efb_with_fms("perf-metar-auto");
    efb.activate("pc:mfd:ldg");
    efb.perf_weather_due(0.);
    efb.perf_weather_in("ldg", "KJFK", PerfWeather::reported("KJFK", "KJFK 271451Z VRB03KT 10SM 06/M02 A3037"));
    assert_eq!(landing_weather(&efb), ["", "3", "6", "1028"]);
    efb.perf_weather_in("ldg", "KJFK", Some(PerfWeather::simulated("KJFK", 210., 0.3, -0.4, 1028.)));
    assert_eq!(landing_weather(&efb), ["", "0", "0", "1028"]);
    assert!(PerfWeather::reported("KJFK", "").is_none());
}

/// SEND TO MFD replaces the FMS's VAPP: both must read the speed tables alike.
#[test]
fn the_landing_speeds_are_the_fmss() {
    for tonnes in [280., 300., 328.8, 350., 391.] {
        let mut efb = efb_with_fms("perf-vapp");
        efb.activate("pc:mfd:ldg");
        efb.activate(&format!("pc:ldg:lw={tonnes}"));
        efb.activate("pc:ldg:cg=35.6");
        efb.activate("pc:calc:ldg");
        let (_, r) = efb_pages::perf::landing_result(&efb.perf_view()).unwrap();
        let fms = fms_host::fms_perf::speeds::SpeedsLookupTables::approach_vls(5, 35.6, tonnes * 1000.);
        assert!((r.vls - fms).abs() <= 0.51 && (r.vapp - fms - 5.).abs() <= 0.51, "{tonnes}: {} {} {fms}", r.vls, r.vapp);
    }
}

#[test]
fn true_winds_become_magnetic() {
    let mut efb = efb_with_fms("perf-mag");
    efb.activate("pc:mfd:ldg");
    let variation = efb.perf.airport_ldg.as_ref().unwrap()["mag_var"].as_f64().unwrap();
    assert!((-14.0..-11.0).contains(&variation), "{variation}");
    efb.perf_set_metar("ldg", "KJFK 262251Z 35010KT 10SM 04/M02 A2992");
    assert_eq!(efb.perf.ldg["wdir"], format!("{}", (350. - variation).round() - 360.));
    efb.perf_set_metar("ldg", "KJFK 262251Z VRB03KT 10SM 04/M02 A2992");
    assert_eq!(efb.perf.ldg["wdir"], "");
}

#[test]
fn throttle_calibration_page_loads_edits_and_sets_detents() {
    let mut efb = Efb::new(FileBackend::new("throttle"));
    efb.locked = false;
    efb.activate("tab:throttle");
    let html = page(&mut efb);
    assert!(html.contains("Throttle calibration"), "the page still says to start X-Plane");
    assert!(html.contains("data-act=\"thr:set:2\""));
    let before = html.matches(" checked=\"\"").count();
    efb.activate("thr:enabled");
    assert_eq!(page(&mut efb).matches(" checked=\"\"").count(), before + 1);
    efb.activate("focus:thr:band:3");
    page(&mut efb);
    for _ in 0..8 {
        efb.activate("kb:bksp");
    }
    for c in ['0', '.', '1'] {
        efb.activate(&format!("kb:char:{}", c as u32));
    }
    assert!(efb.key(27, vk::ESCAPE, vk::DOWN_FLAG));
    let html = page(&mut efb);
    let start = html[..html.find("focus:thr:band:3").unwrap()].rfind("<input").unwrap();
    let tag = &html[start..start + html[start..].find('>').unwrap()];
    assert!(tag.contains("value=\"0.100\""), "band edited: {}", tag.split(" data-cs").next().unwrap_or(tag));
    efb.activate("thr:set:2");
    assert!(page(&mut efb).contains("No throttle axis is assigned in X-Plane."));
}

#[test]
fn cargo_page_counts_special_loads_and_builds_the_notoc() {
    let mut efb = Efb::new(FileBackend::new("cargo"));
    efb.locked = false;
    efb.activate("tab:cargo");
    efb.activate("cargo:plus:gen");
    efb.activate("cargo:plus:gen");
    efb.activate("cargo:minus:gen");
    let html = page(&mut efb);
    assert!(html.contains("3,000 kg") || html.contains("3000 kg"), "one PMC pallet in the FWD hold");
    assert!(html.contains("NOTOC"));
}

#[test]
fn documents_page_ticks_folds_pins_and_zooms() {
    let mut efb = Efb::new(FileBackend::new("docs"));
    efb.locked = false;
    efb.activate("tab:checklists");
    let html = page(&mut efb);
    assert!(html.contains("data-act=\"docs:fold:card:n:0\""), "checklist cards are pressable");
    efb.activate("docs:fold:card:n:0");
    let html = page(&mut efb);
    let tick = html.split("data-act=\"docs:tick:n:0:").nth(1).and_then(|r| r.split('"').next()).expect("a tickable line").to_string();
    efb.activate(&format!("docs:tick:n:0:{tick}"));
    assert!(efb.docs_state.ticks.get("n:0").is_some_and(|t| t.contains(&tick.parse::<usize>().unwrap())));
    efb.activate("docs:complete:n:0");
    assert!(!efb.docs_state.folds.contains("card:n:0"), "COMPLETE closes the card");
    efb.activate("docs:sel:n:0");
    efb.activate("docs:pin:n:0");
    assert_eq!(efb.docs_state.pins, vec!["n:0".to_string()]);
    efb.activate("docs:zoom:in");
    assert!((efb.docs_state.zoom - 1.1).abs() < 1e-9);
    efb.activate("docs:reset-all");
    assert!(efb.docs_state.ticks.is_empty());
}

#[test]
fn status_diagnostics_and_support_pages_render_from_the_plugin() {
    let mut efb = Efb::new(FileBackend::new("status"));
    efb.locked = false;
    efb.activate("tab:status");
    assert!(page(&mut efb).contains("X-Plane: connected"));
    efb.activate("tab:diagnostics");
    efb.tick(5000.0);
    let html = efb.document().map(str::to_string).unwrap_or_default();
    assert!(html.contains("Not capturing this session") || html.contains("Capturing to"), "diagnostics state shown");
    efb.activate("tab:support");
    assert!(page(&mut efb).contains("data-act=\"action:open-logs\""));
}

#[test]
fn failures_schedule_panel_opens_and_takes_a_trigger() {
    let _g = crate::failures::tests::serial();
    let mut efb = Efb::new(FileBackend::new("fs"));
    efb.locked = false;
    efb.activate("tab:failures");
    efb.activate("fs:toggle");
    let html = page(&mut efb);
    assert!(html.contains("data-act=\"fs:go\""), "the schedule form is open");
    efb.activate("opt:fs:when=aboveSpeed");
    page(&mut efb);
    efb.activate("fs:value");
    for c in ['1', '2', '0'] {
        efb.activate(&format!("kb:char:{}", c as u32));
    }
    assert!(efb.key(27, vk::ESCAPE, vk::DOWN_FLAG));
    assert!(page(&mut efb).contains("value=\"120\""));
}

/// The Charts page with an FAA chart drawn by PDFium on the efbx display, fitted, then zoomed and dragged: `A380_PDFIUM_DIR`, `A380_HTML_UI`, `A380_CHART_OUT`.
#[cfg(feature = "native-displays")]
#[test]
#[ignore]
fn charts_page_draws_a_pdf_chart_on_the_display() {
    use crate::native_displays::{Display, Inputs};
    let out = PathBuf::from(std::env::var("A380_CHART_OUT").unwrap());
    let cache = out.join("cache");
    std::env::set_var("A380_CHART_CACHE", &cache);
    std::env::set_var("A380_IMAGE_DIR", &cache);
    crate::native_displays::load().unwrap();
    let _ = crate::native_displays::gpu_init();
    let mut display = Display::new("efbx", "").expect("efbx display");
    let (w, h) = display.size();
    let mut draw = |html: &str, name: &str| -> Vec<Rect> {
        let mut inputs = Inputs::try_new().unwrap();
        inputs.set_bus(super::host::DOM_TOPIC, &serde_json::to_string(html).unwrap());
        inputs.set_dpr(1.5);
        let (pw, ph) = ((w as f64 * 1.5) as u32, (h as f64 * 1.5) as u32);
        let mut px = vec![0u8; pw as usize * ph as usize * 4];
        display.draw(&inputs, &mut px, pw, ph, pw as usize * 4).unwrap();
        std::fs::write(out.join(name), super::pdf::encode_png(pw, ph, &px)).unwrap();
        display.boxes().iter().map(|b| Rect::new(b[0] as f64, b[1] as f64, b[2] as f64, b[3] as f64)).collect()
    };
    let mut efb = Efb::new(FileBackend::new("chart-draw"));
    efb.locked = false;
    efb.activate("tab:charts");
    efb.charts.list = serde_json::from_value(serde_json::json!([{ "id": "APD", "name": "AIRPORT DIAGRAM", "category": "Airport", "kind": "pdf", "url": "https://aeronav.faa.gov/d-tpp/2613/00375AD.PDF" }])).unwrap();
    efb.charts.current = Some(0);
    let mut html = String::new();
    for _ in 0..600 {
        efb.tick(1.0);
        if let Some(d) = efb.document() {
            html = d.to_string();
        }
        if html.contains("-0-d.png") {
            break;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    assert!(html.contains("chart:pan"), "the viewer is on the page");
    let boxes = draw(&html, "1-first.png");
    efb.set_boxes(boxes);
    let html = page(&mut efb);
    let boxes = draw(&html, "2-fit.png");
    efb.set_boxes(boxes);
    efb.activate("chart:zoom-in");
    efb.activate("chart:zoom-in");
    efb.pointer(900.0, 600.0, 0, 0);
    efb.pointer(700.0, 400.0, 1, 0);
    efb.pointer(700.0, 400.0, 2, 0);
    let html = page(&mut efb);
    draw(&html, "3-zoomed.png");
    efb.charts.night = true;
    for _ in 0..200 {
        let html = page(&mut efb);
        if html.contains("-n.png") {
            draw(&html, "4-night.png");
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    panic!("no night sheet");
}

/// The throttle page's two toggles never changed when pressed (#132).
#[test]
fn the_throttle_tab_toggles_calibration_and_reversers() {
    let _g = crate::failures::tests::serial();
    let mut efb = Efb::new(FileBackend::new("throttle-toggles"));
    efb.locked = false;
    efb.activate("tab:throttle");
    let before = page(&mut efb);
    for act in ["thr:enabled", "thr:reverse"] {
        assert!(before.contains(&format!("data-act=\"{act}\"")), "{act} is not in the document");
    }
    let checks = |h: &str| h.matches("checked").count();
    click(&mut efb, "thr:enabled");
    let after = page(&mut efb);
    assert_ne!(checks(&before), checks(&after), "pressing the row left the box unchecked");
}

/// Every checkbox in the real stylesheet must look different when checked.
/// The tick was drawn by `:checked::after`, and the cascade drops any rule
/// with a pseudo-element, so no box ever looked ticked (#132).
#[test]
fn the_real_stylesheet_shows_a_checked_box_as_checked() {
    let doc = css_cascade::parse_html(r#"<html><body><input id="on" type="checkbox" checked><input id="off" type="checkbox"></body></html>"#);
    let mut c = css_cascade::Cascade::with_defaults(1430., 1000.);
    c.add_host_sheets();
    c.add_sheet(crate::efb_native::style::EFB_CSS, 1);
    let st = c.compute(&doc);
    let at = |id: &str| doc.els.iter().position(|e| e.id.as_deref() == Some(id)).expect(id);
    let bg = |id: &str| st[at(id)].get("background-color").unwrap_or("").to_string();
    assert_ne!(bg("on"), bg("off"), "a ticked box renders exactly like an empty one");
}

#[test]
fn the_weight_unit_setting_changes_the_pages_and_what_is_typed() {
    let _g = crate::failures::tests::serial();
    let mut efb = Efb::new(FileBackend::new("weight-unit"));
    efb.locked = false;
    efb.activate("tab:loadsheet");
    assert!(page(&mut efb).contains(">kg<"));
    efb.commit_setting("EFB_PREFERRED_WEIGHT_UNIT", json!("lb"));
    let html = page(&mut efb);
    assert!(html.contains(">lb<") && !html.contains(">kg<"), "{html}");

    efb.activate("tab:cargo");
    efb.activate("cargo:plus:gen");
    let html = page(&mut efb);
    assert!(html.contains("6,614 lb") && !html.contains("3,000 kg"), "one PMC pallet in the FWD hold");

    // Typed in thousands of pounds, kept in tonnes for the calculation and the MFD.
    efb.activate("tab:performance");
    assert!(page(&mut efb).contains(">klb<"));
    efb.activate("focus:pc:to:tow");
    for c in "870".bytes() {
        efb.activate(&format!("kb:char:{c}"));
    }
    assert!(efb.key(27, vk::ESCAPE, vk::DOWN_FLAG));
    assert_eq!(efb.perf.to.get("tow").map(String::as_str), Some("394.625"));
    assert!(page(&mut efb).contains("870"));
    efb.commit_setting("EFB_PREFERRED_WEIGHT_UNIT", json!("kg"));
    assert!(page(&mut efb).contains("394.625"));
}
