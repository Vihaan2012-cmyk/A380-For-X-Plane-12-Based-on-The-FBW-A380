use std::collections::BTreeMap;

use fms::navdb::MemoryNavDb;
use fms::service::{Command as Plan, PlanRef};
use fms_host::{Envelope, FmsCore, HostCommand, Snapshot};

use super::*;
use crate::page::Page;

fn db() -> MemoryNavDb {
    MemoryNavDb::from_fixture_json(include_str!("../../fms/tests/fixtures/navdb.json")).unwrap()
}

fn snapshot() -> Snapshot {
    let db = db();
    let mut core = FmsCore::new();
    let cmd = HostCommand::Plan(Plan::NewCityPair { from: "EGLL".into(), to: "KJFK".into(), alternate: None, plan: PlanRef::Active });
    core.command(&db, Envelope { id: 1, command: cmd });
    core.snapshot()
}

fn acts(m: &Mfd) -> Vec<String> {
    let mut v = Vec::new();
    tree::acts(&m.tree, &mut v);
    v
}

#[test]
fn every_page_builds_from_the_host_snapshot() {
    let s = snapshot();
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    let uris = [
        "fms/active/f-pln", "fms/active/init", "fms/active/fuel-load", "fms/active/perf", "fms/active/wind", "fms/active/f-pln-vert-rev", "fms/active/f-pln-hold",
        "fms/active/f-pln-direct-to", "fms/active/f-pln-airways", "fms/active/f-pln-departure", "fms/active/f-pln-arrival", "fms/position/monitor", "fms/sec/index/1",
        "fms/data/status", "atccom/connect", "surv/controls", "fcubkup/afs", "fcubkup/efis",
    ];
    for u in uris {
        let mut m = Mfd::default();
        m.capt.navigate(u);
        assert_ne!(m.capt.page(), Page::NotFound, "{u}");
        m.build(&src);
        assert!(acts(&m).iter().any(|a| a.starts_with("c|")), "{u}");
        assert!(!m.flat.is_empty());
    }
}

#[test]
fn fpln_lines_come_from_the_plan() {
    let s = snapshot();
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    let mut ui = UiState::new(true);
    ui.navigate("fms/active/f-pln");
    let m = model::fpln(&ui, &src);
    assert!(m.lines.iter().any(|l| l.ident.starts_with("EGLL")));
    assert!(m.lines.iter().any(|l| l.label == "END OF F-PLN"));
    assert!(m.dest.loaded);
    assert_eq!(m.dest.button_label, "KJFK");
}

#[test]
fn header_menu_navigates_and_init_field_sends_a_command() {
    let s = snapshot();
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    let mut m = Mfd::default();
    m.build(&src);
    assert!(m.act(&src, "c|psel:0").is_empty());
    assert_eq!(m.capt.page_selector, Some(0));
    m.act(&src, "c|item:CAPT_MFD_pageSelectorActive_2");
    assert_eq!(m.capt.page(), Page::FuelLoad);
    m.act(&src, "c|field:ZFW");
    assert!(m.keyboard());
    for c in "300.5".chars() {
        m.key(&src, None, Key::Char(c));
    }
    m.build(&src);
    assert!(tree::text_of(&m.tree).contains("300.5"));
    let (used, out) = m.key(&src, None, Key::Enter);
    assert!(used && !m.keyboard());
    match &out[..] {
        [Out::Fms(HostCommand::Perf(fms_data::Command::Enter { plan: 0, entry: fms_data::Entry::ZeroFuelWeightKg(Some(kg)) }))] => assert!((kg - 300_500.).abs() < 1e-6),
        o => panic!("{o:?}"),
    }
}

#[test]
fn escape_releases_the_keyboard_and_city_pair_is_entered() {
    let empty = Snapshot { plans: vec![None; 6], perf: BTreeMap::new(), phase: 0, ..Default::default() };
    let src = Sources::from_snapshot(&empty, sources::NO_VARS, &[]);
    let mut m = Mfd::default();
    m.act(&src, "c|field:FROM");
    m.key(&src, None, Key::Char('x'));
    assert_eq!(m.capt.scratchpad, "X");
    m.key(&src, None, Key::Escape);
    assert!(!m.keyboard());
    m.act(&src, "c|field:FROM");
    for c in "EGLL/KJFK".chars() {
        m.key(&src, None, Key::Char(c));
    }
    let (_, out) = m.key(&src, None, Key::Enter);
    assert!(matches!(&out[..], [Out::Fms(HostCommand::Plan(Plan::NewCityPair { from, to, .. }))] if from == "EGLL" && to == "KJFK"));
}

#[test]
fn hit_test_finds_the_innermost_act() {
    let mut body = mfd_tree::Node::new("body").child(mfd_tree::Node::new("div").attr(tree::ACT, "c|btn:A").child(mfd_tree::Node::new("span")));
    tree::tag(&mut body, "c");
    let flat = hit::flatten(&body);
    let boxes = [[0., 0., 100., 100.], [10., 10., 50., 50.], [12., 12., 5., 5.]];
    assert_eq!(hit::hit(&flat, &boxes, 13., 13.).as_deref(), Some("c|btn:A"));
    assert_eq!(hit::hit(&flat, &boxes, 90., 90.), None);
}

#[test]
fn revisions_menu_opens_on_a_leg_and_deletes() {
    let s = snapshot();
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    let mut m = Mfd::default();
    m.capt.navigate("fms/active/f-pln");
    m.build(&src);
    let a = acts(&m);
    let ident = a.iter().find(|x| x.starts_with("c|fpln:ident:")).cloned().unwrap();
    m.act(&src, &ident);
    assert_eq!(m.capt.open.as_deref(), Some("revisions"));
}

#[test]
fn page_selector_click_changes_the_tree() {
    let empty = Snapshot { plans: vec![None; 6], perf: BTreeMap::new(), phase: 0, ..Default::default() };
    let src = Sources::from_snapshot(&empty, sources::NO_VARS, &[]);
    let mut m = Mfd::default();
    let before = m.build(&src).clone();
    m.act(&src, "c|psel:0");
    let after = m.build(&src).clone();
    assert_ne!(before, after);
}

#[test]
fn init_takes_a_flight_number_and_city_pair_on_a_fresh_fms() {
    let db = db();
    let mut core = FmsCore::new();
    core.tick(&db, 0., &Default::default());
    let s = core.snapshot();
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    let mut m = Mfd::default();
    m.capt.navigate("fms/active/init");
    m.build(&src);
    let all = acts(&m);
    let mut sent = Vec::new();
    for (field, text) in [("FLT NBR", "EK1"), ("FROM", "EGLL"), ("TO", "KJFK")] {
        let act = all.iter().find(|a| a.ends_with(&format!("c|field:{field}"))).cloned().unwrap();
        sent.extend(m.act(&src, &act));
        for c in text.chars() {
            sent.extend(m.key(&src, Some(&db), Key::Char(c)).1);
        }
        sent.extend(m.key(&src, Some(&db), Key::Enter).1);
        m.build(&src);
    }
    let text = format!("{sent:?}");
    assert!(text.contains("SetFlightNumber { plan: 0, number: \"EK1\" }"), "{text}");
    assert!(text.contains("NewCityPair { from: \"EGLL\", to: \"KJFK\""), "{text}");
}

#[test]
#[ignore]
fn dump_perf_document() {
    let html_ui = std::env::var("MFD_HTML_UI").expect("MFD_HTML_UI");
    let native = mfd_native::Native::load(&html_ui, 1.).unwrap();
    let s = snapshot();
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    let mut m = Mfd::default();
    m.build(&src);
    for (name, uri) in [("perf", "fms/active/perf"), ("fpln", "fms/active/f-pln")] {
        m.capt.navigate(uri);
        m.fo.navigate(uri);
        let tree = m.build(&src).clone();
        let t0 = std::time::Instant::now();
        let html = native.document(&tree);
        eprintln!("{name}: {} bytes, document {:.2} ms", html.len(), t0.elapsed().as_secs_f64() * 1000.0);
        std::fs::write(format!("{}/{name}.dom.html", std::env::var("MFD_DUMP_DIR").unwrap_or(".".into())), html).unwrap();
    }
    m.capt.navigate("fms/active/perf");
    m.fo.navigate("fms/active/perf");
    m.build(&src);
    m.act(&src, "c|psel:0");
    let tree = m.build(&src).clone();
    std::fs::write(format!("{}/perf_menu.dom.html", std::env::var("MFD_DUMP_DIR").unwrap_or(".".into())), native.document(&tree)).unwrap();
    m.act(&src, "c|psel:0");
    for (name, tab) in [("perf_clb", "c|tab:1"), ("perf_des", "c|tab:3")] {
        m.build(&src);
        m.act(&src, tab);
        let tree = m.build(&src).clone();
        std::fs::write(format!("{}/{name}.dom.html", std::env::var("MFD_DUMP_DIR").unwrap_or(".".into())), native.document(&tree)).unwrap();
    }
}

#[test]
fn cpny_fpln_request_then_insert() {
    let mut s = snapshot();
    s.plans[0] = None;
    let state = std::cell::Cell::new(0.);
    let vars = |n: &str| if n == model::CPNY_FPLN_STATE { state.get() } else { 0. };
    let mut m = Mfd::default();
    m.capt.navigate("fms/active/init");
    let src = Sources::from_snapshot(&s, &vars, &[]);
    m.build(&src);
    let act = |m: &Mfd, text: &str| m.flat.iter().filter_map(|f| f.act.clone()).find(|a| a.contains(text));
    let request = act(&m, "CPNY F-PLN").expect("CPNY F-PLN REQUEST button");
    assert!(matches!(m.act(&src, &request)[..], [Out::CpnyFplnRequest(0)]), "{request}");
    state.set(2.);
    let src = Sources::from_snapshot(&s, &vars, &[]);
    m.build(&src);
    assert!(model::init(&m.capt, &src).cpny_fpln_avail);
    assert!(m.act(&src, "c|bmenu:CAPT_MFD_fplnreq").is_empty());
    assert!(matches!(m.act(&src, "c|item:CAPT_MFD_fplnreq_0")[..], [Out::CpnyFplnInsert(0)]));
    assert!(matches!(m.act(&src, "c|item:CAPT_MFD_fplnreq_1")[..], [Out::CpnyFplnClear]));
}

#[test]
fn rte_sel_lists_the_plan_files_and_picks_one() {
    let mut s = snapshot();
    s.plans[0] = None;
    let state = std::cell::Cell::new(0.);
    let vars = |n: &str| if n == model::CPNY_FPLN_STATE { state.get() } else { 0. };
    let files: Vec<String> = ["EGLLKJFK", "OMDBEGLL"].map(String::from).to_vec();
    let mut m = Mfd::default();
    m.capt.navigate("fms/active/init");
    let src = Sources::from_snapshot(&s, &vars, &[]);
    m.build(&src);
    assert!(matches!(m.act(&src, "c|btn:RTE SEL")[..], [Out::PlanFileList]));
    let src = src.with_plan_files(&files);
    let menu = |m: &Mfd| m.flat.iter().filter(|f| f.act.as_deref().is_some_and(|a| a.contains("rtesel_")) && !f.hidden).count();
    m.build(&src);
    assert_eq!(menu(&m), 2, "the list opens once the files are there");
    assert!(matches!(m.act(&src, "c|item:CAPT_MFD_rtesel_1")[..], [Out::PlanFileLoad(1)]));
    m.build(&src);
    assert_eq!(menu(&m), 0);
    assert!(matches!(m.act(&src, "c|bmenu:CAPT_MFD_rtesel")[..], [Out::PlanFileList]), "opening it again reads the folder again");
    // A plan already waiting for INSERT*, or an active one, keeps the button off.
    state.set(2.);
    m.capt.close_popups();
    m.build(&src);
    assert!(m.act(&src, "c|btn:RTE SEL").is_empty());
    let active = snapshot();
    let src = Sources::from_snapshot(&active, sources::NO_VARS, &[]).with_plan_files(&files);
    m.build(&src);
    assert!(m.act(&src, "c|btn:RTE SEL").is_empty());
}

#[test]
fn a_kccu_types_only_into_its_own_sides_focused_field() {
    let empty = Snapshot { plans: vec![None; 6], perf: BTreeMap::new(), phase: 0, ..Default::default() };
    let src = Sources::from_snapshot(&empty, sources::NO_VARS, &[]);
    let mut m = Mfd::default();
    m.act(&src, "c|field:FROM");
    assert!(!m.kccu_key(true, &src, None, Key::Char('Q')).0, "the right KCCU leaves the captain's field alone");
    for c in "EGLL/KJFK".chars() {
        m.kccu_key(false, &src, None, Key::Char(c));
    }
    let (_, out) = m.kccu_key(false, &src, None, Key::Enter);
    assert!(matches!(&out[..], [Out::Fms(HostCommand::Plan(Plan::NewCityPair { from, to, .. }))] if from == "EGLL" && to == "KJFK"));
}

/// `MfdFmsFpln` moves the ND's PLAN centre with the top of the list. The
/// command existed and the EFIS interface handled it, but nothing issued it,
/// so the map never stepped through the waypoints (#118).
#[test]
fn scrolling_the_fpln_steps_the_nd_plan_centre_one_waypoint_at_a_time() {
    use fms_host::command::HostCommand;
    let s = snapshot();
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    let mut m = Mfd::default();
    assert!(m.kccu_command(false, &src, "FPLN").0);
    m.build(&src);

    let centre = |out: &[crate::Out]| {
        out.iter().find_map(|o| match o {
            crate::Out::Fms(HostCommand::SetPlanCentre { side, index, .. }) => Some((*side, *index)),
            _ => None,
        })
    };

    let first = centre(&m.kccu_command(false, &src, "DOWN").1).expect("a plan centre on the first step");
    assert_eq!(first.0, 0, "the captain's KCCU moves the captain's ND");
    let second = centre(&m.kccu_command(false, &src, "DOWN").1).expect("and on the next");
    assert!(second.1 >= first.1, "stepping down never walks back up the plan");
    let back = centre(&m.kccu_command(false, &src, "UP").1).expect("and coming back up");
    assert!(back.1 <= second.1, "stepping up never walks forward");

    // The page's own arrows and the mouse wheel move it too.
    assert!(centre(&m.act(&src, "c|icon:down")).is_some(), "the page arrow");
    m.capt.fpln_scroll = Some(0);
    let down = centre(&m.wheel_fpln(&src, 100., 100.).expect("the wheel steps the plan")).expect("a plan centre from the wheel");
    assert_eq!((m.capt.fpln_scroll, down), (Some(1), first));
    let left = centre(&m.kccu_command(false, &src, "PERF").1).expect("leaving the page puts the centre back");
    assert_eq!(left.1 as i32, src.plan(0).unwrap().active_leg_index.max(0) as i32);
    assert!(m.wheel_fpln(&src, 100., 100.).is_none(), "only on the F-PLN page");
}

#[test]
fn kccu_page_keys_open_fbws_pages_and_arrows_scroll_the_fpln() {
    let s = snapshot();
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    let mut m = Mfd::default();
    for (key, page) in [
        ("INIT", Page::Init),
        ("PERF", Page::Perf),
        ("DIR", Page::DirTo),
        ("NAVAID", Page::PosNavaids),
        ("SECINDEX", Page::SecIndex),
        ("SURV", Page::SurvControls),
        ("ATCCOM", Page::AtcConnect),
        ("FPLN", Page::Fpln),
    ] {
        assert!(m.kccu_command(false, &src, key).0, "{key}");
        assert_eq!(m.capt.page(), page, "{key}");
    }
    assert_eq!(m.fo.page(), Mfd::default().fo.page(), "the left KCCU leaves the F/O's MFD alone");
    m.build(&src);
    m.kccu_command(false, &src, "DOWN");
    assert_eq!(m.capt.fpln_scroll, Some(1));
    m.kccu_command(false, &src, "UP");
    assert_eq!(m.capt.fpln_scroll, Some(0));
    m.kccu_command(false, &src, "DEST");
    let (_, start, total) = model::fpln_visible_lines(&m.capt, &src);
    assert_eq!(start, total.saturating_sub(model::FPLN_PAGE_LINES), "DEST shows the end of the plan");
    assert!(!m.kccu_command(false, &src, "MAILBOX").0, "FBW moves the cursor to the SD there");
}

#[test]
fn a_discontinuity_line_opens_its_revision_menu_and_deletes() {
    let s = snapshot();
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    let mut m = Mfd::default();
    m.capt.navigate("fms/active/f-pln");
    m.build(&src);
    let (lines, _, _) = model::fpln_visible_lines(&m.capt, &src);
    let k = lines.iter().position(|l| l.label == "DISCONTINUITY").expect("city pair has a disco");
    let act = format!("c|fpln:ident:{k}");
    assert!(acts(&m).contains(&act), "the DISCONTINUITY line is pressable");
    m.act(&src, &act);
    assert_eq!(m.capt.open.as_deref(), Some("revisions"));
    let out = m.act(&src, "c|item:CAPT_MFD_revisionsMenu_2");
    assert!(!out.is_empty(), "DELETE * removes it: {out:?}");
}

#[test]
fn kccu_arrows_and_the_wheel_scroll_an_open_sid_list() {
    let s = snapshot();
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    let mut menu = mfd_tree::Node::el("div", "mfd-dropdown-menu");
    for _ in 0..20 {
        menu = menu.child(mfd_tree::Node::el("span", "mfd-dropdown-menu-element"));
    }
    let mut m = Mfd::default();
    m.tree = mfd_tree::Node::new("body")
        .child(mfd_tree::Node::el("div", "mfd-dropdown-container").child(mfd_tree::Node::new("div").attr(tree::ACT, "c|dd:SID")).child(menu));
    m.capt.open = Some("SID".into());
    assert!(m.kccu_command(false, &src, "DOWN").0);
    assert_eq!(m.capt.menu_scroll, 33.);
    assert!(m.wheel(10., 100.));
    assert_eq!(m.capt.menu_scroll, 133.);
    m.kccu_command(false, &src, "UP");
    assert_eq!(m.capt.menu_scroll, 100.);
    assert_eq!(m.fo.menu_scroll, 0., "the left KCCU leaves the F/O's menu alone");
}

#[test]
fn fpln_lines_show_the_vnav_speed_and_altitude_predictions() {
    let mut s = snapshot();
    let p = fms_host::WaypointPrediction { altitude: 12000., speed: 250., seconds_from_present: 600., estimated_fuel_on_board: 200_000., ..Default::default() };
    s.predictions.insert(0, p);
    let vars = |n: &str| if n == "E:ZULU TIME" { 3600. } else { 0. };
    let src = Sources::from_snapshot(&s, &vars, &[]);
    let mut ui = UiState::new(true);
    ui.navigate("fms/active/f-pln");
    let (lines, _, _) = model::fpln_visible_lines(&ui, &src);
    let l = lines.iter().find(|l| l.original_leg_index == Some(0)).unwrap();
    assert_eq!((l.altitude_prediction, l.speed_prediction), (Some(12000.), Some(250.)));
    assert_eq!(l.eta_ms, Some(4200. * 1000.));
}

#[test]
fn surv_controls_toggle_taws_set_tcas_xpdr_and_squawk() {
    let s = snapshot();
    let vars = |n: &str| match n {
        "TRANSPONDER CODE:1" => 0x2000 as f64,
        "L:A32NX_TCAS_MODE" => 2.,
        _ => 0.,
    };
    let src = Sources::from_snapshot(&s, &vars, &[]);
    let mut m = Mfd::default();
    m.capt.navigate("surv/controls");
    m.build(&src);
    assert!(tree::text_of(&m.tree).contains("2000"), "BCD squawk shown as 2000");
    let a = acts(&m);
    for want in ["c|surv:TERR SYS", "c|surv:GPWS", "c|surv:G/S MODE", "c|surv:FLAP MODE", "c|surv:ALT RPTG", "c|field:SQWK", "c|btn:IDENT"] {
        assert!(a.iter().any(|x| x == want), "{want} in {a:?}");
    }
    let var = |out: &[Out], name: &str| out.iter().find_map(|o| match o { Out::Var(n, v) if n == name => Some(*v), _ => None });
    let out = m.act(&src, "c|surv:GPWS");
    assert_eq!(var(&out, "L:A32NX_GPWS_SYS_OFF"), Some(1.));
    let out = m.act(&src, "c|radio:CAPT_MFD_survControlsTcasTara_1");
    assert_eq!((var(&out, model::TCAS_ALERT_LEVEL), var(&out, model::TCAS_MIRROR)), (Some(1.), Some(1.)), "TA ONLY");
    let out = m.act(&src, "c|radio:CAPT_MFD_survControlsXpdrStatus_1");
    assert_eq!((var(&out, model::XPDR_AUTO), var(&out, model::XPDR_ALT_RPTG)), (Some(0.), Some(1.)), "STBY keeps ALT RPTG");
    assert!(matches!(&m.act(&src, "c|btn:IDENT")[..], [Out::KeyEvent(k, _)] if k == "XPNDR_IDENT_ON"));

    m.act(&src, "c|field:SQWK");
    for c in "7700".chars() {
        m.key(&src, None, Key::Char(c));
    }
    let (_, out) = m.key(&src, None, Key::Enter);
    assert!(matches!(&out[..], [Out::KeyEvent(k, v)] if k == "XPNDR_SET" && *v == 0x7700 as f64), "{out:?}");
    m.act(&src, "c|field:SQWK");
    for c in "7800".chars() {
        m.key(&src, None, Key::Char(c));
    }
    assert!(m.key(&src, None, Key::Enter).1.is_empty(), "8 is not an octal digit");

    // The model shows what the MFD set.
    let set = |n: &str| match n {
        "L:A380X_TCAS_MFD_MIRROR" => 1.,
        "L:A380X_TCAS_MFD_ALERT_LEVEL" => 1.,
        "L:A380X_TCAS_MFD_ALT_SELECT" => 2.,
        _ => 0.,
    };
    let src = Sources::from_snapshot(&s, &set, &[]);
    let c = model::surv_controls(&m.capt, &src);
    assert_eq!((c.tcas_tara_selected, c.tcas_alt_selected, c.xpdr_selected), (Some(1), Some(2), Some(1)), "XPDR unset, transponder off: STBY");

    // Before the MFD sets it, XPDR shows what the transponder does: STBY (1) after a cold and dark spawn.
    for (state, want) in [(1., Some(1)), (5., Some(0))] {
        let tx = move |n: &str| if n == "TRANSPONDER STATE:1" { state } else { 0. };
        let src = Sources::from_snapshot(&s, &tx, &[]);
        assert_eq!(model::surv_controls(&m.capt, &src).xpdr_selected, want, "state {state}");
    }
}

#[test]
fn only_the_active_init_fuel_and_perf_pages_restart_preflight() {
    let mut m = Mfd::default();
    m.fo.navigate("fms/active/f-pln");
    for (u, want) in [("fms/active/init", true), ("fms/active/fuel-load", true), ("fms/active/perf", true), ("fms/sec1/init", false), ("fms/position/navaids", false), ("fms/active/f-pln", false)] {
        m.capt.navigate(u);
        assert_eq!(m.preflight_page_open(), want, "{u}");
    }
}

#[test]
fn navaids_page_tunes_vor_frequency_and_course_through_the_fms() {
    let db = db();
    let mut core = FmsCore::new();
    let mut m = Mfd::default();
    m.capt.navigate("fms/position/navaids");
    let mut enter = |m: &mut Mfd, core: &mut FmsCore, act: &str, text: &str| {
        let s = core.snapshot();
        let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
        m.build(&src);
        m.act(&src, act);
        for c in text.chars() {
            m.key(&src, Some(&db), Key::Char(c));
        }
        let (_, out) = m.key(&src, Some(&db), Key::Enter);
        for o in &out {
            if let Out::Fms(c) = o {
                core.command(&db, Envelope { id: 1, command: c.clone() });
            }
        }
        out
    };
    assert!(!enter(&mut m, &mut core, "c|field:VOR1#2", "112.30").is_empty());
    enter(&mut m, &mut core, "c|field:VOR1#3", "90");
    assert!(enter(&mut m, &mut core, "c|field:VOR2#2", "118.00").is_empty(), "above the VOR band");
    assert!(enter(&mut m, &mut core, "c|field:LS", "ZZZZ").is_empty(), "not in the database");
    let s = core.snapshot();
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    m.build(&src);
    let text = tree::text_of(&m.tree);
    assert!(text.contains("112.30") && text.contains("090"), "{text}");
    assert!(enter(&mut m, &mut core, "c|field:VOR1#2", "CLR").iter().any(|o| matches!(o, Out::Fms(HostCommand::TuneVor { index: 0, entry: fms_host::NavaidEntry::Clear }))));
    assert_eq!(core.snapshot().navaids.vor[0].frequency, None);
}

#[test]
fn fpln_lists_the_top_of_descent_before_its_leg() {
    let mut s = snapshot();
    let dest = s.plans[0].as_ref().and_then(|p| p.destination_leg_index()).unwrap();
    s.pseudo_waypoints.push(fms_host::PseudoWaypointPrediction { ident: "(T/D)".into(), along_leg_index: Some(dest), displayed_on_mcdu: true, altitude: Some(35000.), ..Default::default() });
    s.pseudo_waypoints.push(fms_host::PseudoWaypointPrediction { ident: "(HIDDEN)".into(), along_leg_index: Some(dest), displayed_on_mcdu: false, ..Default::default() });
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    let lines = model::fpln_line_data(src.plan(0), model::preds(0, &src), model::pwps(0, &src));
    let td = lines.iter().position(|l| l.ident == "(T/D)").expect("T/D listed");
    assert!(lines[td].is_pseudo && lines[td].original_leg_index.is_none());
    assert_eq!(lines[td + 1].original_leg_index, Some(dest));
    assert!(!lines.iter().any(|l| l.ident == "(HIDDEN)"));
    let mut ui = UiState::new(true);
    ui.navigate("fms/active/f-pln");
    let (shown, _, _) = model::fpln_visible_lines(&ui, &src);
    let active = s.plans[0].as_ref().unwrap().active_leg_index as usize;
    assert!(shown.iter().filter(|l| l.is_active_leg).all(|l| l.original_leg_index == Some(active)));
}

/// Two pseudo waypoints on one leg: each distance is from the line above, as on the photo of T/D and DECEL before EMBAY.
#[test]
fn fpln_pseudo_waypoints_share_out_their_leg_distance() {
    let mut s = snapshot();
    let dest = s.plans[0].as_ref().and_then(|p| p.destination_leg_index()).unwrap();
    s.predictions.insert(dest - 1, fms_host::WaypointPrediction { distance_from_start: 11., ..Default::default() });
    let distances = |s: &Snapshot| {
        let src = Sources::from_snapshot(s, sources::NO_VARS, &[]);
        let lines = model::fpln_line_data(src.plan(0), model::preds(0, &src), model::pwps(0, &src));
        let at = lines.iter().position(|l| l.original_leg_index == Some(dest)).unwrap();
        lines[..=at].iter().rev().take_while(|l| l.is_pseudo || l.original_leg_index == Some(dest)).map(|l| l.dist.unwrap()).collect::<Vec<_>>()
    };
    let whole = distances(&s)[0];
    for (ident, distance_from_start) in [("(T/D)", 16.), ("(DECEL)", 18.)] {
        s.pseudo_waypoints.push(fms_host::PseudoWaypointPrediction { ident: ident.into(), along_leg_index: Some(dest), displayed_on_mcdu: true, distance_from_start, ..Default::default() });
    }
    assert_eq!(distances(&s), [whole - 7., 2., 5.]);
}

#[test]
fn fpln_dest_row_shows_the_destination_time_and_efob() {
    let mut s = snapshot();
    let dest = s.plans[0].as_ref().and_then(|p| p.destination_leg_index()).unwrap();
    s.predictions.insert(dest, fms_host::WaypointPrediction { seconds_from_present: 600., estimated_fuel_on_board: 22046.2, ..Default::default() });
    let now = |n: &str| if n == "E:ZULU TIME" { 3600. } else { 0. };
    let src = Sources::from_snapshot(&s, &now, &[]);
    let mut ui = UiState::new(true);
    ui.navigate("fms/active/f-pln");
    let d = model::fpln(&ui, &src).dest;
    assert_eq!(d.time_ms, Some(4_200_000.));
    assert!((d.efob_kg.unwrap() - 10_000.).abs() < 1.);
}

#[test]
fn perf_activate_appr_asks_then_sends_the_approach_phase() {
    let s = snapshot();
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    let mut m = Mfd::default();
    m.capt.navigate("fms/active/perf");
    m.build(&src);
    assert!(m.act(&src, "c|btn:ACTIVATE APPR *").is_empty());
    assert!(model::perf(&m.capt, &src).approach_dialog_visible);
    m.build(&src);
    let out = m.act(&src, "c|btn:CONFIRM *");
    assert!(matches!(&out[..], [Out::Fms(fms_host::HostCommand::ActivateApproach)]), "{out:?}");
    assert!(!m.capt.approach_dialog_open);
}

#[test]
fn appr_radio_minimum_field_shows_for_ils_and_gls_only() {
    let mut s = snapshot();
    let mut ui = UiState::new(true);
    ui.navigate("fms/active/perf");
    for (t, want) in [(5, true), (6, true), (12, false)] {
        s.plans[0].as_mut().unwrap().approach = Some(fms::navdb::Procedure { approach_type: t, ..Default::default() });
        let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
        assert_eq!(model::perf(&ui, &src).precision_approach, want, "type {t}");
    }
}

#[test]
fn step_alts_take_a_waypoint_and_an_altitude_and_send_the_step() {
    let db = db();
    let mut core = FmsCore::new();
    core.command(&db, Envelope { id: 1, command: HostCommand::Plan(Plan::NewCityPair { from: "EGLL".into(), to: "KJFK".into(), alternate: None, plan: PlanRef::Active }) });
    core.command(&db, Envelope { id: 2, command: HostCommand::Perf(fms_data::Command::Enter { plan: 0, entry: fms_data::Entry::CruiseFlightLevel(350.) }) });
    let s = core.snapshot();
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    let mut m = Mfd::default();
    m.capt.navigate("fms/active/f-pln-vert-rev/step-alts");
    m.build(&src);
    let vm = model::vert_rev(&m.capt, &src);
    assert!(vm.step_disabled_reason.is_none(), "{:?}", vm.step_disabled_reason);
    assert!(vm.step_lines[0].visible, "the entry line shows with no steps yet");
    assert!(!vm.step_lines[1].visible);
    let legs = model::vert_rev_legs(&m.capt, &src);
    assert!(!legs.is_empty(), "no waypoint to step at");
    assert!(acts(&m).iter().any(|a| a == "c|field:STEP ALT"), "{:?}", acts(&m));
    m.act(&src, "c|field:STEP ALT");
    for c in "FL370".chars() {
        m.key(&src, None, Key::Char(c));
    }
    let (_, out) = m.key(&src, None, Key::Enter);
    assert!(out.is_empty(), "no waypoint picked yet: {out:?}");
    assert_eq!(m.capt.step_new.1, Some(37_000.));
    let out = m.act(&src, "c|item:CAPT_MFD_stepAltWpt0_0");
    assert!(
        matches!(&out[..], [Out::Fms(HostCommand::Plan(Plan::AddOrUpdateCruiseStep { index, altitude, .. }))] if *index == legs[0] && (*altitude - 37_000.).abs() < 1e-6),
        "{out:?}"
    );
    assert_eq!(m.capt.step_new, (None, None));
}

#[test]
fn a_step_must_be_a_thousand_feet_away_and_no_climb_follows_a_step_descent() {
    assert!(model::step_allowed(350., &[], 3, 37_000.));
    assert!(!model::step_allowed(350., &[], 3, 35_500.));
    assert!(model::step_allowed(350., &[(2, 33_000.)], 5, 32_000.));
    assert!(!model::step_allowed(350., &[(2, 33_000.)], 5, 35_000.), "climb after a step descent");
    assert!(!model::step_allowed(350., &[(6, 37_000.)], 3, 36_500.), "within 1000 ft of the step after it");
}

#[test]
fn cpny_wind_request_shows_pending_then_offers_insert_and_clear() {
    let db = db();
    let mut core = FmsCore::new();
    core.command(&db, Envelope { id: 1, command: HostCommand::Plan(Plan::NewCityPair { from: "EGLL".into(), to: "KJFK".into(), alternate: None, plan: PlanRef::Active }) });
    let s = core.snapshot();
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    let mut m = Mfd::default();
    m.capt.navigate("fms/active/init");
    m.build(&src);
    let request = acts(&m).into_iter().find(|a| a.contains("CPNY WIND") && a.contains("REQUEST")).expect("CPNY WIND REQUEST button");
    assert!(matches!(m.act(&src, &request)[..], [Out::CpnyWindRequest(0)]), "{request}");

    core.command(&db, Envelope { id: 2, command: HostCommand::WindUplinkRequest { plan: 0 } });
    let s = core.snapshot();
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    assert!(model::init(&m.capt, &src).cpny_wind_uplink_in_progress);
    assert_eq!(model::wind(&m.capt, &src).cpny_bottom, "PENDING...");

    core.command(&db, Envelope { id: 3, command: HostCommand::WindUplinkReceived { plan: 0, ofp: None } });
    let mut s = core.snapshot();
    assert!(!Sources::from_snapshot(&s, sources::NO_VARS, &[]).plan(0).unwrap().pending_wind_uplink.is_wind_uplink_in_progress(), "no reply ends the request");

    s.plans[0].as_mut().unwrap().pending_wind_uplink.on_uplink_ready_to_insert();
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    let w = model::wind(&m.capt, &src);
    assert_eq!((w.cpny_top.as_str(), w.cpny_menu.len()), ("RECEIVED", 2));
    assert!(matches!(m.act(&src, "c|item:CAPT_MFD_cpnywind_0")[..], [Out::Fms(HostCommand::Plan(Plan::InsertWindUplink { plan: PlanRef::Active }))]));
    assert!(matches!(m.act(&src, "c|item:mfd-fms-wind-cpny-wind-request_1")[..], [Out::Fms(HostCommand::WindUplinkDelete { plan: 0 })]));
}

/// The FMS keeps wind directions in radians; the WIND page shows degrees
/// (a wind from 250 degrees used to read "004").
#[test]
fn the_wind_page_shows_wind_directions_in_degrees() {
    assert_eq!(model::wind_direction(250f64.to_radians()), "250");
    assert_eq!(model::wind_direction(5f64.to_radians()), "005");
    assert_eq!(model::wind_direction(-90f64.to_radians()), "270");

    let mut s = snapshot();
    let p = s.plans[0].as_mut().unwrap();
    // Stored as the crew's entries and the company winds are (`to_radians`).
    let vector = |deg: f64, kt: f64| fms::winds::WindVector { direction: Some(deg.to_radians()), magnitude: Some(kt) };
    p.winds.climb.push(fms::winds::WindEntry { vector: vector(250., 40.), altitude: Some(20_000.), flags: 0 });
    p.winds.descent.push(fms::winds::WindEntry { vector: vector(5., 12.), altitude: Some(10_000.), flags: 0 });
    p.winds.alternate = vector(90., 15.);
    let src = Sources::from_snapshot(&s, sources::NO_VARS, &[]);
    let mut m = Mfd::default();
    m.capt.navigate("fms/active/wind");
    let w = model::wind(&m.capt, &src);
    assert_eq!((w.climb[0].dir.as_str(), w.climb[0].spd.as_str()), ("250", "040"));
    assert_eq!(w.descent[0].dir, "005");
    assert_eq!((w.alternate_dir.as_str(), w.alternate_spd.as_str()), ("090", "015"));
}

#[test]
fn the_irs_page_reads_the_three_inertial_references() {
    // GitHub #106: POSITION/IRS was a stub, so every row and the data block stayed blank.
    let snap = snapshot();
    let arinc = |v: f32| (v.to_bits() as f64) + 3. * 4_294_967_296.;
    let vars = |n: &str| match n {
        "PLANE LATITUDE" => 50.5,
        "PLANE LONGITUDE" => 8.25,
        _ if n.ends_with("MODE_SELECTOR_KNOB") => 1.,
        // NAV_MODE for 1 and 2, ALIGNMENT_NOT_READY + 2 minutes for 3.
        "L:A32NX_ADIRS_IR_1_MAINT_WORD" | "L:A32NX_ADIRS_IR_2_MAINT_WORD" => arinc(4.),
        "L:A32NX_ADIRS_IR_3_MAINT_WORD" => arinc((1 | 1 << 16) as f32),
        "L:A32NX_ADIRS_IR_1_LATITUDE" => arinc(50.5),
        "L:A32NX_ADIRS_IR_1_LONGITUDE" => arinc(8.25),
        "L:A32NX_ADIRS_IR_1_GROUND_SPEED" => arinc(412.3),
        "L:A32NX_ADIRS_IR_1_HEADING" => arinc(93.0),
        "L:A32NX_ADIRS_IR_1_TRUE_HEADING" => arinc(95.5),
        _ => 0.,
    };
    let src = Sources::from_snapshot(&snap, &vars, &[]);
    let mut m = Mfd::default();
    m.capt.navigate("fms/position/irs");
    let p = model::position_irs(&m.capt, &src);
    assert_eq!(p.status, ["NAV".to_string(), "NAV".to_string(), "ALIGN".to_string()]);
    assert_eq!(p.second[2], "AVAIL IN 2 MIN");
    assert_eq!(p.alignment_label, "IRS ALIGNING ON GPS POS:");
    assert_eq!(p.show_data_for, 1);
    assert_eq!(p.ground_speed, "412.3");
    assert_eq!(p.magnetic_variation, "2.5");
    // True 095.5, magnetic 093.0: 2.5 degrees EAST.
    assert_eq!(p.magnetic_variation_unit, "\u{b0}E");
    assert_eq!(p.data_position, p.gpirs_position);

    m.act(&src, "c|btn:IRS3");
    assert_eq!(model::position_irs(&m.capt, &src).show_data_for, 3);
    m.act(&src, "c|btn:IRS3");
    assert_eq!(model::position_irs(&m.capt, &src).show_data_for, 0, "pressing it again puts the block away");
}

#[test]
fn display_pos_sensors_shows_the_sensor_block_and_freeze_stamps_the_time() {
    // Tester, 8 Dec: the button highlighted under the pointer and did nothing.
    let snap = snapshot();
    let vars = |n: &str| if n == "E:ZULU TIME" { 3600. + 23. * 60. } else { 0. };
    let src = Sources::from_snapshot(&snap, &vars, &[]);
    let mut m = Mfd::default();
    m.capt.navigate("fms/position/monitor");
    assert!(!model::position_monitor(&m.capt, &src).sensors_visible);
    m.act(&src, "c|btn:DISPLAY POS SENSORS");
    assert!(model::position_monitor(&m.capt, &src).sensors_visible, "DISPLAY shows them");
    m.act(&src, "c|btn:HIDE POS SENSORS");
    assert!(!model::position_monitor(&m.capt, &src).sensors_visible, "HIDE puts them away again");

    m.act(&src, "c|btn:FREEZE POS DATA");
    let frozen = model::position_monitor(&m.capt, &src);
    assert!(frozen.frozen);
    assert_eq!(frozen.frozen_time, "01:23");
    m.act(&src, "c|btn:UNFREEZE POS DATA");
    assert!(!model::position_monitor(&m.capt, &src).frozen);
}

#[test]
fn the_perf_page_shows_the_computed_speeds_levels_and_weights() {
    let mut snap = snapshot();
    snap.perf_live = fms_host::PerfLive {
        rec_max_fl: Some(392.0),
        opt_fl: Some(375.0),
        eo_max_fl: Some(310.0),
        gross_weight_kg: Some(498_000.0),
        landing_weight_kg: Some(391_000.0),
        green_dot: Some(245.0),
        slat_retraction: Some(221.0),
        flap_retraction: Some(196.0),
        approach_green_dot: Some(228.0),
        approach_slat_retraction: Some(205.0),
        approach_flap_retraction: Some(181.0),
        approach_vls: Some(142.0),
        approach_vref: Some(138.0),
        approach_head_wind: Some(12.0),
        approach_cross_wind: Some(-5.0),
        managed_speed_active: true,
        trip_fuel_kg: Some(107_000.0),
        trip_seconds: Some(7.0 * 3600.0 + 25.0 * 60.0),
        cg_percent: Some(37.5),
        dest_efob_kg: Some(18_400.0),
        dest_seconds: Some(7.0 * 3600.0 + 25.0 * 60.0),
        ..Default::default()
    };
    let ui = UiState::new(true);
    let src = Sources::from_snapshot(&snap, crate::sources::NO_VARS, &[]);
    let m = model::perf(&ui, &src);
    assert_eq!((m.rec_max_fl.as_str(), m.opt_fl.as_str(), m.eo_max_fl.as_str()), ("392", "375", "310"));
    assert!(!m.rec_max_fl_not_avail && !m.opt_fl_not_avail && !m.eo_max_fl_not_avail);
    assert_eq!((m.to_green_dot, m.to_slat_retraction, m.to_flap_retraction), (Some(245.0), Some(221.0), Some(196.0)));
    assert_eq!((m.appr_green_dot, m.appr_vls, m.appr_vref), (Some(228.0), Some(142.0), Some(138.0)));
    assert_eq!((m.appr_head_wind, m.appr_cross_wind), (Some(12.0), Some(-5.0)));
    assert_eq!(m.landing_weight_kg, Some(391_000.0));
    assert!(m.managed_speed_active);
}

#[test]
fn the_fuel_and_load_page_shows_the_trip_fuel_time_and_centre_of_gravity() {
    let mut snap = snapshot();
    snap.perf_live = fms_host::PerfLive {
        trip_fuel_kg: Some(107_000.0),
        trip_seconds: Some(7.0 * 3600.0 + 25.0 * 60.0),
        cg_percent: Some(37.5),
        dest_efob_kg: Some(18_400.0),
        landing_weight_kg: Some(391_000.0),
        ..Default::default()
    };
    let ui = UiState::new(true);
    let src = Sources::from_snapshot(&snap, crate::sources::NO_VARS, &[]);
    let m = model::fuel(&ui, &src);
    assert_eq!(m.trip_fuel_kg, Some(107_000.0));
    assert_eq!(m.trip_fuel_time, "07:25");
    assert_eq!(m.center_of_gravity, Some(37.5));
    assert_eq!(m.dest_efob_kg, Some(18_400.0));
    assert_eq!(m.landing_weight_kg, Some(391_000.0));
}

#[test]
fn the_perf_crz_tab_counts_down_to_the_top_of_descent() {
    let mut snap = snapshot();
    let ui = UiState::new(true);
    let clock = |name: &str| if name == "E:ZULU TIME" { 14.0 * 3600.0 + 57.0 * 60.0 } else { 0.0 };
    let texts = |snap: &Snapshot| {
        let m = model::perf(&ui, &Sources::from_snapshot(snap, &clock, &[]));
        (m.crz_mode1, m.crz_spd1, m.crz_pred1, m.crz_mode2, m.crz_spd2, m.crz_pred2, m.crz_pred)
    };
    let s = |t: &str| Some(t.to_string());
    snap.phase = 2;
    assert_eq!(texts(&snap), (s("PRESEL"), None, None, s("MANAGED"), s("---"), s("--:-- ----"), s("td")));
    snap.perf_live = fms_host::PerfLive {
        managed_speed_active: true,
        cruise_speed: fms_host::TableSpeed { knots: Some(250.0), mach: None },
        cruise_prediction: Some(fms_host::CruisePrediction { is_step: false, distance_nm: 21.6, seconds: 312.0 }),
        ..Default::default()
    };
    assert_eq!(texts(&snap), (s("PRESEL"), None, None, s("MANAGED"), s("250"), s("15:02   22"), s("td")));
    snap.phase = 3;
    assert_eq!(texts(&snap), (s("MANAGED"), s("250"), s("15:02   22"), None, None, None, s("td")));
    snap.phase = 4;
    assert_eq!(texts(&snap).2, s("--:-- ----"));
}

#[test]
fn the_perf_clb_tab_predicts_the_top_of_climb() {
    let mut snap = snapshot();
    let ui = UiState::new(true);
    let clock = |name: &str| if name == "E:ZULU TIME" { 14.0 * 3600.0 + 57.0 * 60.0 } else { 0.0 };
    let texts = |snap: &Snapshot| {
        let m = model::perf(&ui, &Sources::from_snapshot(snap, &clock, &[]));
        (m.climb_pred_ref, m.clb_pred1, m.clb_pred2)
    };
    let s = |t: &str| Some(t.to_string());
    snap.perf.entry(0).or_default().cruise_flight_level = Some(350.0);
    snap.phase = 2;
    assert_eq!(texts(&snap), (Some(35_000.0), s("--:-- ----"), None));
    snap.perf_live.climb_prediction = Some(fms_host::CruisePrediction { is_step: false, distance_nm: 121.6, seconds: 1212.0 });
    assert_eq!(texts(&snap), (Some(35_000.0), s("15:17  122"), None));
    snap.phase = 0;
    assert_eq!(texts(&snap), (Some(35_000.0), None, s("00:20  122")));
    snap.phase = 3;
    assert_eq!(texts(&snap), (None, None, None));
}

#[test]
fn a_perf_page_with_no_weight_yet_still_reads_dashes() {
    let snap = snapshot();
    let ui = UiState::new(true);
    let src = Sources::from_snapshot(&snap, crate::sources::NO_VARS, &[]);
    let m = model::perf(&ui, &src);
    assert_eq!(m.rec_max_fl, "---");
    assert!(m.rec_max_fl_not_avail, "the page marks it unavailable rather than showing a made-up level");
    assert_eq!(m.to_green_dot, None);
    assert_eq!(m.dest_eta, "--:--");
}
