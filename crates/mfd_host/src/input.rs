use fms::geo::Coordinates;
use fms::navdb::{Fix, NavDatabase};
use fms::plan::AltitudeConstraint;
use fms::service::{Command as Plan, PlanRef};
use fms_data::{ClimbDerated, CostIndexMode, Entry, TakeoffAntiIce, TakeoffDerated, TakeoffPacks, TakeoffPowerSetting};
use fms_host::{HostCommand, NavaidEntry};

use crate::model::{self, plan_index};
use crate::page::{fms_uri, header_menu_uri, sub_header_uri, sys_uri, Page};
use crate::sources::Sources;
use crate::ui::UiState;

#[derive(Clone, Debug)]
pub enum Out {
    Fms(HostCommand),
    Var(String, f64),
    CpnyFplnRequest(usize),
    CpnyFplnInsert(usize),
    CpnyFplnClear,
    /// RTE SEL was opened: list X-Plane's flight plans.
    PlanFileList,
    /// One of the listed flight plans was picked.
    PlanFileLoad(usize),
    /// CPNY WIND REQUEST for a plan.
    CpnyWindRequest(usize),
    /// A `K:` event and its value.
    KeyEvent(String, f64),
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Key {
    Char(char),
    Enter,
    Backspace,
    Escape,
    Delete,
}

pub const FORMAT_ERROR: &str = "FORMAT ERROR";
pub const NOT_ALLOWED: &str = "NOT ALLOWED";
pub const NOT_IN_DATABASE: &str = "NOT IN DATABASE";
pub const OUT_OF_RANGE: &str = "ENTRY OUT OF RANGE";

const SCRATCHPAD_MAX: usize = 24;

fn perf(plan: usize, entry: Entry) -> Out {
    Out::Fms(HostCommand::Perf(fms_data::Command::Enter { plan, entry }))
}

fn plan_cmd(c: Plan) -> Out {
    Out::Fms(HostCommand::Plan(c))
}

fn strip_dup(key: &str) -> &str {
    key.split_once('#').map(|(k, _)| k).unwrap_or(key)
}

fn item_index(id: &str) -> Option<(&str, usize)> {
    let (p, i) = id.rsplit_once('_')?;
    Some((p, i.parse().ok()?))
}

fn ppos(src: &Sources) -> Coordinates {
    Coordinates::new(src.var("PLANE LATITUDE"), src.var("PLANE LONGITUDE"))
}

fn mag_var(src: &Sources) -> Option<f64> {
    let v = src.var("MAGVAR");
    if v == 0. {
        None
    } else {
        Some(v)
    }
}

fn category(ui: &UiState) -> String {
    match ui.uri.category.as_str() {
        c @ ("active" | "sec1" | "sec2" | "sec3") => c.to_string(),
        _ => "active".into(),
    }
}

/// The labelled page buttons that only navigate.
fn nav_button(ui: &UiState, label: &str) -> Option<String> {
    let cat = category(ui);
    let page = match label {
        "F-PLN" => "f-pln",
        "FUEL&LOAD" | "FUEL & LOAD" => "fuel-load",
        "PERF" => "perf",
        "INIT" => "init",
        "WIND" => "wind",
        "DIR TO" => return Some("fms/active/f-pln-direct-to".into()),
        "POSITION MONITOR" | "POS MONITOR" => return Some("fms/position/monitor".into()),
        _ => return None,
    };
    Some(fms_uri(&cat, page))
}

/// A press on the element with `data-act` = `act` (side prefix removed).
pub fn click(ui: &mut UiState, src: &Sources, act: &str) -> Vec<Out> {
    let (kind, key) = act.split_once(':').unwrap_or((act, ""));
    let mut out = Vec::new();
    let had_entry = ui.entry_message.take().is_some();
    ui.cleared_messages.retain(|m| src.messages.contains(m));
    if ui.focus.is_some() && !(kind == "field" && ui.focus.as_deref() == Some(act)) {
        out = blur(ui, src);
    }
    match kind {
        "psel" => {
            let i: usize = key.parse().unwrap_or(0);
            if ui.uri.sys == "fms" {
                ui.page_selector = if ui.page_selector == Some(i) { None } else { Some(i) };
                ui.open = None;
            } else if let Some(u) = sub_header_uri(&ui.uri.sys, i) {
                ui.navigate(u);
            }
        }
        "dd" | "bmenu" => {
            ui.page_selector = None;
            ui.menu_scroll = 0.;
            let opening = ui.open.as_deref() != Some(key);
            ui.open = if opening { Some(key.to_string()) } else { None };
            if opening && kind == "dd" && free_text_dropdown(key) {
                ui.focus = Some(act.to_string());
                ui.scratchpad.clear();
                ui.keyboard = true;
            }
            if opening && key.ends_with("_MFD_f-pln-arr-appr-btn") {
                ui.menu_scroll = appr_menu_scroll(ui, src);
            }
            if opening && key.ends_with("_MFD_rtesel") {
                out.push(Out::PlanFileList);
            }
        }
        "item" => out.extend(item(ui, src, key)),
        "field" => ui.focus_field(act),
        "tab" => {
            let i = key.parse().unwrap_or(0);
            ui.tabs.insert(ui.page(), i);
            ui.close_popups();
        }
        "icon" => {
            ui.close_popups();
            if ui.page() == Page::Fpln {
                let (_, start, total) = model::fpln_visible_lines(ui, src);
                let down = strip_dup(key) == "down";
                let page = model::FPLN_PAGE_LINES;
                let next = if down { (start + page - 1).min(total.saturating_sub(page)) } else { (start + 1).saturating_sub(page) };
                ui.fpln_scroll = Some(next);
                out.extend(plan_centre(ui, src));
            }
        }
        "fpln" => out.extend(fpln_click(ui, src, key)),
        "radio" => out.extend(radio(ui, src, key)),
        "surv" => out.extend(surv_toggle(src, strip_dup(key))),
        "btn" if had_entry && strip_dup(key) == "CLEAR INFO" => ui.close_popups(),
        "btn" => out.extend(button(ui, src, strip_dup(key))),
        _ => ui.close_popups(),
    }
    out
}

/// FBW `apprButtonScrollTo`: the approach menu opens at the first approach of the destination runway, 36 px per item.
fn appr_menu_scroll(ui: &UiState, src: &Sources) -> f64 {
    let idx = plan_index(ui, src);
    let Some(p) = model::proc_plan(ui, src, idx) else { return 0. };
    let rw = p.destination_runway.as_ref().map(|r| r.ident());
    model::approach_options(p).iter().position(|a| a.runway_ident.as_deref() == rw).map_or(0., |i| (i + 1) as f64 * 36.)
}

fn free_text_dropdown(key: &str) -> bool {
    key.ends_with("_MFD_directToDropdown") || key.ends_with("_MFD_insertNextWptDropdown")
}

fn fpln_click(ui: &mut UiState, src: &Sources, key: &str) -> Vec<Out> {
    let mut parts = key.split(':');
    let col = parts.next().unwrap_or("");
    let line: usize = parts.next().and_then(|s| strip_dup(s).parse().ok()).unwrap_or(0);
    let (lines, _, _) = model::fpln_visible_lines(ui, src);
    let Some(d) = lines.get(line) else { return Vec::new() };
    let Some(leg) = d.original_leg_index else { return Vec::new() };
    ui.revised_leg = Some(leg);
    ui.revised_altn = d.is_altn;
    match col {
        "ident" => {
            ui.page_selector = None;
            ui.open = if ui.open.as_deref() == Some("revisions") { None } else { Some("revisions".into()) };
        }
        "time" | "spd" | "alt" if col != "time" || !d.is_altn => {
            let cat = category(ui);
            ui.navigate(&format!("fms/{cat}/f-pln-vert-rev/{}", match col {
                "time" => "rta",
                "spd" => "spd",
                _ => "alt",
            }));
        }
        _ => ui.close_popups(),
    }
    Vec::new()
}

fn revision(ui: &mut UiState, src: &Sources, i: usize) -> Vec<Out> {
    let idx = plan_index(ui, src);
    let items = model::revisions_menu(ui, src);
    ui.open = None;
    if items.get(i).is_none_or(|m| m.disabled) {
        return Vec::new();
    }
    let Some(leg) = ui.revised_leg else { return Vec::new() };
    let r = PlanRef::from_index(idx);
    let altn = ui.revised_altn;
    let cat = category(ui);
    match i {
        0 => {
            ui.navigate("fms/active/f-pln-direct-to");
            ui.dir_to_selected = model::dir_to_legs(src).iter().position(|&l| l == leg);
            vec![plan_cmd(Plan::DirectToLeg { ppos: ppos(src), true_track: src.var("GPS GROUND TRUE TRACK"), index: leg, mag_var: mag_var(src), with_abeam: false, plan: r })]
        }
        1 => {
            ui.insert_next_open = true;
            Vec::new()
        }
        2 => {
            let _ = altn;
            vec![plan_cmd(Plan::DeleteElementAt { index: leg, insert_discontinuity: false, plan: r })]
        }
        3 => {
            ui.navigate(&fms_uri(&cat, "f-pln-departure"));
            Vec::new()
        }
        4 => {
            ui.navigate(&fms_uri(&cat, "f-pln-arrival"));
            Vec::new()
        }
        6 => {
            ui.navigate(&fms_uri(&cat, "f-pln-hold"));
            Vec::new()
        }
        7 => {
            ui.navigate(&fms_uri(&cat, "f-pln-airways"));
            Vec::new()
        }
        9 => vec![plan_cmd(Plan::EnableAltn { index: leg, cruise_level: 100., plan: r })],
        10 => {
            ui.new_dest_open = true;
            Vec::new()
        }
        11 => {
            ui.navigate(&format!("fms/{cat}/f-pln-vert-rev/alt"));
            Vec::new()
        }
        13 => {
            ui.navigate(&format!("fms/{cat}/f-pln-vert-rev/step-alts"));
            Vec::new()
        }
        14 => {
            ui.navigate(&format!("fms/{cat}/wind/withReturn/{leg}"));
            Vec::new()
        }
        _ => Vec::new(),
    }
}

fn item(ui: &mut UiState, src: &Sources, id: &str) -> Vec<Out> {
    let Some((prefix, i)) = item_index(id) else { return Vec::new() };
    let side = format!("{}_MFD_", ui.side());
    let name = prefix.strip_prefix(&side).unwrap_or(prefix);
    let idx = plan_index(ui, src);
    let r = PlanRef::from_index(idx);
    let pp = model::proc_plan(ui, src, idx);
    let alt = model::proc_target_is_alternate(ui, src, idx);
    let mut out = Vec::new();
    let set_dep = |id: Option<String>| plan_cmd(Plan::SetDeparture { id, plan: r, alternate: alt });
    let set_dep_trans = |id: Option<String>| plan_cmd(Plan::SetDepartureEnrouteTransition { id, plan: r, alternate: alt });
    let set_appr = |id: Option<String>| plan_cmd(Plan::SetApproach { id, plan: r, alternate: alt });
    let set_via = |id: Option<String>| plan_cmd(Plan::SetApproachVia { id, plan: r, alternate: alt });
    let set_star = |id: Option<String>| plan_cmd(Plan::SetArrival { id, plan: r, alternate: alt });
    let set_arr_trans = |id: Option<String>| plan_cmd(Plan::SetArrivalEnrouteTransition { id, plan: r, alternate: alt });
    match name {
        "mfd-fms-wind-cpny-wind-request" | "cpnywind" => {
            let plan = model::wind_plan_index(idx);
            out.push(if i == 0 { plan_cmd(Plan::InsertWindUplink { plan: PlanRef::from_index(plan) }) } else { Out::Fms(HostCommand::WindUplinkDelete { plan }) });
        }
        "fplnreq" => {
            ui.close_popups();
            return vec![if i == 0 { Out::CpnyFplnInsert(idx) } else { Out::CpnyFplnClear }];
        }
        "rtesel" => {
            ui.close_popups();
            return vec![Out::PlanFileLoad(i)];
        }
        "sysSelectorDropdown" => {
            ui.close_popups();
            ui.navigate(sys_uri(i));
            return out;
        }
        "pageSelectorActive" | "pageSelectorPosition" | "pageSelectorSecIndex" | "pageSelectorData" => {
            let sel = match name {
                "pageSelectorActive" => 0,
                "pageSelectorPosition" => 1,
                "pageSelectorSecIndex" => 2,
                _ => 3,
            };
            ui.close_popups();
            if let Some(u) = header_menu_uri(sel, i) {
                ui.navigate(u);
            }
            return out;
        }
        "revisionsMenu" => return revision(ui, src, i),
        "windbtn" => ui.efob_and_wind = !ui.efob_and_wind,
        "f-pln-dep-rwy-btn" => {
            if let Some(rw) = pp.and_then(|p| model::sorted_runways(&p.available_origin_runways).get(i).copied()) {
                out.push(plan_cmd(Plan::SetOriginRunway { runway: rw.ident().to_string(), plan: r, alternate: alt }));
                out.push(set_dep(None));
                out.push(set_dep_trans(None));
            }
        }
        "f-pln-dep-sid-btn" => {
            let id = if i == 0 { None } else { pp.and_then(|p| model::sorted_departures(p).get(i - 1).map(|d| d.database_id.clone())) };
            if i == 0 || id.is_some() {
                out.push(set_dep(id));
                out.push(set_dep_trans(None));
            }
        }
        "f-pln-dep-trans-btn" => {
            let id = if i == 0 { None } else { pp.and_then(|p| p.departure.get()).and_then(|d| d.enroute_transitions.get(i - 1)).map(|t| t.database_id.clone()) };
            if i == 0 || id.is_some() {
                out.push(set_dep_trans(id));
            }
        }
        "f-pln-arr-rwy-btn" => {
            if let Some(rw) = pp.and_then(|p| model::sorted_runways(&p.available_destination_runways).get(i).copied()) {
                out.push(plan_cmd(Plan::SetDestinationRunway { runway: rw.ident().to_string(), plan: r, alternate: alt }));
                out.push(set_appr(None));
                out.push(set_via(None));
            }
        }
        "f-pln-arr-appr-btn" => {
            let appr = if i == 0 { None } else { pp.and_then(|p| model::approach_options(p).get(i - 1).copied()) };
            if i == 0 || appr.is_some() {
                if let Some(a) = appr {
                    out.push(plan_cmd(Plan::SetDestinationRunway { runway: a.runway_ident.clone().unwrap_or_default(), plan: r, alternate: alt }));
                }
                out.push(set_appr(appr.map(|a| a.database_id.clone())));
                out.push(set_via(None));
            }
        }
        "f-pln-arr-via-btn" => {
            let id = if i == 0 { None } else { pp.and_then(|p| model::via_options(p).get(i - 1).map(|t| t.database_id.clone())) };
            if i == 0 || id.is_some() {
                out.push(set_via(id));
            }
        }
        "f-pln-arr-star-btn" => {
            let id = if i == 0 { None } else { pp.and_then(|p| model::star_options(p).get(i - 1).map(|a| a.database_id.clone())) };
            if i == 0 || id.is_some() {
                out.push(set_star(id));
                out.push(set_arr_trans(None));
            }
        }
        "f-pln-arr-trans-btn" => {
            let id = if i == 0 { None } else { pp.and_then(|p| p.arrival.get()).and_then(|a| a.enroute_transitions.get(i - 1)).map(|t| t.database_id.clone()) };
            if i == 0 || id.is_some() {
                out.push(set_arr_trans(id));
            }
        }
        "directToDropdown" => {
            if src.tmpy() {
                out.push(plan_cmd(Plan::TemporaryDelete));
            }
            let legs = model::dir_to_legs(src);
            if let Some(&index) = legs.get(i) {
                ui.dir_to_selected = Some(i);
                out.push(plan_cmd(Plan::DirectToLeg { ppos: ppos(src), true_track: src.var("GPS GROUND TRUE TRACK"), index, mag_var: mag_var(src), with_abeam: ui.dir_to_option == 1, plan: PlanRef::Active }));
            }
        }
        "insertNextWptDropdown" => {
            let target = model::next_wpt_options(ui, src.plan(idx)).get(i).map(|(leg, _)| *leg);
            let waypoint = target.and_then(|t| model::revised_plan(ui, src.plan(idx)).and_then(|p| p.leg_at(t))).and_then(|l| l.definition.waypoint.clone());
            if let (Some(index), Some(waypoint)) = (ui.revised_leg, waypoint) {
                out.push(plan_cmd(Plan::NextWaypoint { index, waypoint, plan: r }));
                ui.insert_next_open = false;
                ui.revised_leg = None;
                ui.revised_altn = false;
            }
        }
        n if n.starts_with("stepAltWpt") => {
            if let (Ok(line), Some(&leg)) = (n["stepAltWpt".len()..].parse::<usize>(), model::vert_rev_legs(ui, src).get(i)) {
                match step_waypoint(ui, src, line, leg) {
                    Ok(o) => out.extend(o),
                    Err(m) => ui.entry_message = Some(m.to_string()),
                }
            }
        }
        "clbConstraintWptDropdown" | "altConstraintWptDropdown" => {
            if let Some(&leg) = model::vert_rev_legs(ui, src).get(i) {
                ui.revised_leg = Some(leg);
            }
        }
        n if n.starts_with("sec") && n.ends_with("index_import") => {
            let sec = n.trim_start_matches("sec").trim_end_matches("index_import").parse::<usize>().unwrap_or(3);
            if i == 0 {
                out.push(plan_cmd(Plan::SecondaryCopyFromActive { index: sec.saturating_sub(2).max(1) }));
            }
        }
        _ => out.extend(perf_dropdown(ui, src, name, i)),
    }
    ui.close_popups();
    out
}

/// PERF and INIT dropdowns, by the id prefix FBW gives them.
fn perf_dropdown(ui: &UiState, src: &Sources, name: &str, i: usize) -> Vec<Out> {
    let idx = plan_index(ui, src);
    let e = match name {
        "initCostIndexModeDropdown" | "clbCostIndexModeDropdown" | "crzCostIndexModeDropdown" | "desCostIndexModeDropdown" => {
            Entry::CostIndexMode(if i == 0 { CostIndexMode::Lrc } else { CostIndexMode::Econ })
        }
        "flapDropdown" if mfd_pages_b::perf::takeoff_flaps_setting(i).is_some() => Entry::TakeoffFlaps(mfd_pages_b::perf::takeoff_flaps_setting(i)),
        "deratedDropdown" => Entry::TakeoffDerated(match i {
            1 => TakeoffDerated::D02,
            2 => TakeoffDerated::D03,
            3 => TakeoffDerated::D04,
            4 => TakeoffDerated::D05,
            _ => TakeoffDerated::D01,
        }),
        "deratedClbDropdown" => Entry::ClimbDerated(match i {
            1 => ClimbDerated::D01,
            2 => ClimbDerated::D02,
            3 => ClimbDerated::D03,
            4 => ClimbDerated::D04,
            5 => ClimbDerated::D05,
            _ => ClimbDerated::None,
        }),
        "packsDropdown" => Entry::TakeoffPacks(if i == 0 { TakeoffPacks::OffApu } else { TakeoffPacks::On }),
        "antiIceDropdown" => Entry::TakeoffAntiIce(match i {
            1 => TakeoffAntiIce::EngOnly,
            2 => TakeoffAntiIce::EngWings,
            _ => TakeoffAntiIce::Off,
        }),
        _ => return Vec::new(),
    };
    vec![perf(idx, e)]
}

/// FBW `MfdSurvControls` writes: the XPDR and TCAS pairs go together with their `*_MIRROR` flag.
fn xpdr_out(auto: bool, alt_rptg: bool) -> Vec<Out> {
    let b = |v: bool| if v { 1. } else { 0. };
    vec![Out::Var(model::XPDR_AUTO.into(), b(auto)), Out::Var(model::XPDR_ALT_RPTG.into(), b(alt_rptg)), Out::Var(model::XPDR_MIRROR.into(), 1.)]
}

fn tcas_out(level: u8, alt_select: u8) -> Vec<Out> {
    vec![Out::Var(model::TCAS_ALERT_LEVEL.into(), level as f64), Out::Var(model::TCAS_ALT_SELECT.into(), alt_select as f64), Out::Var(model::TCAS_MIRROR.into(), 1.)]
}

/// A SURV ON/OFF button, by the label above it. The TAWS ones write FBW's `*_OFF` vars.
fn surv_toggle(src: &Sources, label: &str) -> Vec<Out> {
    let off = |var: &str| vec![Out::Var(var.into(), if src.flag(var) { 0. } else { 1. })];
    match label {
        "ALT RPTG" => {
            let (auto, alt) = model::xpdr_settings(src);
            xpdr_out(auto, !alt)
        }
        "TERR SYS" => off("L:A32NX_GPWS_TERR_OFF"),
        "GPWS" => off("L:A32NX_GPWS_SYS_OFF"),
        "G/S MODE" => off("L:A32NX_GPWS_GS_OFF"),
        "FLAP MODE" => off("L:A32NX_GPWS_FLAPS_OFF"),
        // shortcut: WXR buttons (WXR, PRED W/S, TURB, GAIN, MODE, WX ON VD) do nothing yet; wire them with the native WXR.
        _ => Vec::new(),
    }
}

fn radio(ui: &mut UiState, src: &Sources, key: &str) -> Vec<Out> {
    let Some((prefix, i)) = item_index(key) else { return Vec::new() };
    // SURV radio ids always carry CAPT_MFD_, on both sides.
    let surv = prefix.rsplit("_MFD_").next().unwrap_or(prefix);
    match surv {
        "survControlsXpdrStatus" => return xpdr_out(i == 0, model::xpdr_settings(src).1),
        "survControlsTcasTara" if i < 3 => return tcas_out(2 - i as u8, model::tcas_settings(src).1),
        "survControlsTcasNormAbvBlw" if i < 3 => return tcas_out(model::tcas_settings(src).0, i as u8),
        _ => {}
    }
    let side = format!("{}_MFD_", ui.side());
    let name = prefix.strip_prefix(&side).unwrap_or(prefix);
    let idx = plan_index(ui, src);
    match name {
        "directToOptionsRadio" => {
            if i == 0 {
                ui.dir_to_option = i;
            }
            Vec::new()
        }
        "toThrustSettingRadio" if i < 2 && src.phase < model::PHASE_TAKEOFF => {
            vec![perf(idx, Entry::TakeoffPowerSetting(if i == 0 { TakeoffPowerSetting::Toga } else { TakeoffPowerSetting::Flex }))]
        }
        "apprFlapsSettingsRadio" => vec![perf(idx, Entry::ApproachFlapsThree(i == 0))],
        "altCstrRadioButtons" => {
            let (Some(leg), Some(p)) = (ui.revised_leg, src.plan(idx)) else { return Vec::new() };
            let Some(c) = p.leg_at(leg).and_then(|l| l.altitude_constraint()) else { return Vec::new() };
            let descriptor = match i {
                1 => "+",
                2 => "-",
                _ => "@",
            };
            let constraint = AltitudeConstraint { descriptor: descriptor.into(), altitude1: c.altitude1, altitude2: None };
            vec![plan_cmd(Plan::SetPilotAltitudeConstraint { index: leg, descent: src.phase >= model::PHASE_CRUISE, constraint: Some(constraint), plan: PlanRef::from_index(idx) })]
        }
        _ => Vec::new(),
    }
}

fn reset_revised(ui: &mut UiState) {
    ui.revised_leg = None;
    ui.revised_altn = false;
}

/// Buttons whose target depends on the page they are on (FBW `onClick` handlers).
fn page_button(ui: &mut UiState, label: &str) -> bool {
    let cat = category(ui);
    let page = ui.page();
    let sec = ui.uri.sec();
    let tab = ui.tab(Page::SecIndex, 0) + 1;
    let uri: String = match (page, label) {
        (Page::SecIndex, "F-PLN") => format!("fms/sec{tab}/f-pln"),
        (Page::SecIndex, "PERF") => format!("fms/sec{tab}/perf"),
        (Page::SecIndex, "WIND") => format!("fms/sec{tab}/wind/withReturn"),
        (Page::SecIndex, "FUEL&LOAD") => format!("fms/sec{tab}/fuel-load"),
        (Page::SecIndex, "INIT") => format!("fms/sec{tab}/init"),
        (Page::Init, "ACFT STATUS") => "fms/data/status".into(),
        (Page::Init, "WIND") => format!("fms/{cat}/wind/withReturn"),
        (Page::Init, "IRS") | (Page::PosMonitor, "IRS") => "fms/position/irs".into(),
        (Page::Init, "NAVAIDS") => "fms/position/navaids/withReturn".into(),
        (Page::PosMonitor, "NAVAIDS") => "fms/position/navaids/nav".into(),
        (Page::Init, "FUEL&LOAD") => format!("fms/{cat}/fuel-load"),
        (Page::Init, "T.O. PERF") => format!("fms/{cat}/perf/to"),
        (Page::Init | Page::Fpln, "RETURN") if sec.is_some() => format!("fms/sec/index/{}", sec.unwrap_or(1)),
        (Page::Perf, "SPD CSTR") => format!("fms/{cat}/f-pln-vert-rev/spd"),
        (Page::Perf, "STEP ALTs") => format!("fms/{cat}/f-pln-vert-rev/step-alts"),
        (Page::Perf, "POS MONITOR") => "fms/position/monitor/withReturn".into(),
        (Page::DirTo | Page::Airways, "RETURN" | "TMPY F-PLN") => fms_uri(&cat, "f-pln"),
        (Page::Hold | Page::Departure | Page::Arrival, "RETURN") => {
            reset_revised(ui);
            "back".into()
        }
        (Page::Hold | Page::Departure | Page::Arrival, "TMPY F-PLN") => {
            reset_revised(ui);
            fms_uri(&cat, "f-pln")
        }
        _ => return false,
    };
    ui.navigate(&uri);
    true
}

fn button(ui: &mut UiState, src: &Sources, label: &str) -> Vec<Out> {
    ui.close_popups();
    let idx = plan_index(ui, src);
    let label = label.trim_end_matches('*').trim_end();
    if ui.page() == Page::SurvControls && label == "IDENT" {
        return vec![Out::KeyEvent("XPNDR_IDENT_ON".into(), 1.)];
    }
    if page_button(ui, label) {
        return Vec::new();
    }
    if let Some(u) = nav_button(ui, label) {
        ui.navigate(&u);
        return Vec::new();
    }
    if label.contains("CPNY WIND") && label.ends_with("REQUEST") {
        return vec![Out::CpnyWindRequest(model::wind_plan_index(idx))];
    }
    if label.contains("CPNY F-PLN") {
        return if label.starts_with("RECEIVED") {
            vec![Out::CpnyFplnInsert(idx)]
        } else if label.contains("PENDING") {
            Vec::new()
        } else {
            vec![Out::CpnyFplnRequest(idx)]
        };
    }
    match label {
        // The menu has no items until the host has listed the files; it opens when it does.
        "RTE SEL" if ui.page() == Page::Init => {
            if !mfd_pages_b::init::rte_sel_disabled(&model::init(ui, src)) {
                ui.open = Some(format!("{}_MFD_rtesel", ui.side()));
                return vec![Out::PlanFileList];
            }
        }
        // POSITION/MONITOR, FBW `PositionMonitorPage`: the sensor block and the frozen snapshot.
        "DISPLAY POS SENSORS" | "HIDE POS SENSORS" => ui.pos_sensors = !ui.pos_sensors,
        // POSITION/IRS, FBW `MfdFmsPositionIrs`: the selected unit's data block, or none again.
        "IRS1" | "IRS2" | "IRS3" if ui.page() == Page::PosIrs => {
            let n = label.as_bytes()[3] as usize - b'0' as usize;
            ui.irs_data_for = if ui.irs_data_for == n { 0 } else { n };
        }
        "FREEZE POS DATA" | "UNFREEZE POS DATA" => {
            ui.pos_frozen = match ui.pos_frozen {
                Some(_) => None,
                None => {
                    let day = src.var("E:ZULU TIME").max(0.) as u64 % 86_400;
                    Some(format!("{:02}:{:02}", day / 3600, (day % 3600) / 60))
                }
            }
        }
        "RETURN" => ui.navigate("back"),
        "CLOSE" => ui.message_list_open = false,
        "MSG LIST" => ui.message_list_open = true,
        "CLEAR INFO" => {
            if let Some(m) = src.messages.iter().find(|m| !ui.cleared_messages.contains(m)) {
                ui.cleared_messages.push(m.clone());
            }
        }
        "ACTIVATE APPR" if ui.page() == Page::Perf => ui.approach_dialog_open = true,
        "CONFIRM" if ui.approach_dialog_open => {
            ui.approach_dialog_open = false;
            return vec![Out::Fms(HostCommand::ActivateApproach)];
        }
        "CANCEL" => {
            ui.approach_dialog_open = false;
            ui.new_dest_open = false;
            ui.insert_next_open = false;
            reset_revised(ui);
        }
        "CANCEL NOISE" if ui.page() == Page::Perf => return vec![perf(idx, Entry::NoiseEnabled(false))],
        "DELETE SPD CSTR" | "DELETE ALT CSTR" if ui.page() == Page::VertRev => {
            let Some(leg) = model::vert_rev_selected(ui, src) else { return Vec::new() };
            let r = PlanRef::from_index(idx);
            let descent = src.phase >= model::PHASE_CRUISE;
            return vec![if label == "DELETE SPD CSTR" {
                plan_cmd(Plan::SetPilotSpeedConstraint { index: leg, descent, speed: None, plan: r })
            } else {
                plan_cmd(Plan::SetPilotAltitudeConstraint { index: leg, descent, constraint: None, plan: r })
            }];
        }
        "ERASE TMPY" | "ERASE" | "ERASE DIR TO" => {
            ui.dir_to_selected = None;
            if label == "ERASE DIR TO" {
                ui.navigate(&fms_uri(&category(ui), "f-pln"));
            }
            return vec![plan_cmd(Plan::TemporaryDelete)];
        }
        "INSERT TMPY" | "INSERT" | "INSERT DIR TO" | "TMPY F-PLN" => {
            if label == "TMPY F-PLN" {
                ui.navigate(&fms_uri(&category(ui), "f-pln"));
                return Vec::new();
            }
            if ui.page() == Page::DirTo {
                ui.navigate(&fms_uri(&category(ui), "f-pln"));
            }
            if label == "INSERT DIR TO" {
                return vec![Out::KeyEvent("A32NX.FMGC_DIR_TO_TRIGGER".into(), 0.), plan_cmd(Plan::TemporaryInsert)];
            }
            return vec![plan_cmd(Plan::TemporaryInsert)];
        }
        _ if ui.page() == Page::Fpln
            && src.plan(idx).and_then(|p| p.destination_airport.as_ref()).is_some_and(|a| !a.ident.is_empty() && label.starts_with(a.ident.as_str())) =>
        {
            reset_revised(ui);
            ui.navigate(&fms_uri(&category(ui), "f-pln-arrival"));
        }
        "DEPARTURE" if ui.page() == Page::Init => {
            let m = model::init(ui, src);
            if m.from.is_some() && m.to.is_some() && m.flight_phase == 0 {
                ui.navigate(&fms_uri(&category(ui), "f-pln-departure"));
            }
        }
        "DEST" => {
            let plan = src.plan(idx);
            let dest = plan.and_then(|p| p.destination_leg_index());
            let lines = model::fpln_line_data(plan, model::preds(idx, src), model::pwps(idx, src));
            let count = if src.tmpy() && ui.uri.sec().is_none() { 8 } else { 9 };
            let line = dest.and_then(|d| lines.iter().position(|l| !l.is_altn && l.original_leg_index == Some(d)));
            ui.fpln_scroll = Some(line.map_or(0, |k| (k + 1).saturating_sub(count)));
            return plan_centre(ui, src);
        }
        "ACTIVATE SEC" | "SWAP ACTIVE" => {
            if let Some(n) = ui.uri.sec().or(Some(ui.tab(Page::SecIndex, 0) + 1)) {
                return vec![plan_cmd(Plan::ActiveAndSecondarySwap { index: n })];
            }
        }
        _ => {}
    }
    Vec::new()
}

/// FBW's MFD keys: typed characters go to the scratchpad of the focused field,
/// ENTER validates, ESC (and a click elsewhere) releases the keyboard.
/// A KCCU page or arrow key (`DIR`, `FPLN`, `UP`, ...), as FBW `MFD.tsx`'s hEvent listener and
/// `MfdFmsFpln`'s one-line UP/DOWN scroll. Returns whether the key means anything here.
pub fn kccu_command(ui: &mut UiState, src: &Sources, key: &str) -> (bool, Vec<Out>) {
    let uri = match key {
        "DIR" => "fms/active/f-pln-direct-to",
        "PERF" => "fms/active/perf",
        "INIT" => "fms/active/init",
        "NAVAID" => "fms/position/navaids",
        "FPLN" => "fms/active/f-pln/top",
        "DEST" => "fms/active/f-pln/dest",
        "SECINDEX" => "fms/sec/index",
        "SURV" => "surv/controls",
        "ATCCOM" => "atccom/connect",
        "CLRINFO" => return (true, button(ui, src, "CLEAR INFO")),
        "UP" | "DOWN" if ui.page() == Page::Fpln => {
            return (true, step_fpln(ui, src, key == "UP"));
        }
        _ => return (false, Vec::new()),
    };
    ui.navigate(uri);
    if key == "DEST" {
        // FBW `f-pln/dest`: the last page of lines, the destination at the bottom.
        let (_, _, total) = model::fpln_visible_lines(ui, src);
        ui.fpln_scroll = Some(total.saturating_sub(model::FPLN_PAGE_LINES));
        return (true, plan_centre(ui, src));
    }
    (true, Vec::new())
}

/// Moves the flight plan one line, and the ND's PLAN centre with it.
pub fn step_fpln(ui: &mut UiState, src: &Sources, up: bool) -> Vec<Out> {
    let (_, start, total) = model::fpln_visible_lines(ui, src);
    ui.fpln_scroll = Some(if up { start.saturating_sub(1) } else { (start + 1).min(total.saturating_sub(1)) });
    plan_centre(ui, src)
}

/// FBW `MfdFmsFpln`: opening the page puts the ND's PLAN centre at the top of the list, leaving it
/// puts the centre back on the active leg.
pub fn page_changed(ui: &UiState, src: &Sources, before: Page) -> Vec<Out> {
    match (before == Page::Fpln, ui.page() == Page::Fpln) {
        (false, true) => plan_centre(ui, src),
        (true, false) => {
            let Some(plan) = src.plan(0) else { return Vec::new() };
            let index = plan.active_leg_index.max(0) as usize;
            vec![Out::Fms(HostCommand::SetPlanCentre { side: usize::from(!ui.captain), fp_index: 0, index, in_alternate: false })]
        }
        _ => Vec::new(),
    }
}

/// `MfdFmsFpln` moves the ND's PLAN centre with the top of the list, so the map
/// steps one waypoint at a time as the crew scrolls (#118). Nothing issued this
/// before, and the centre never moved.
fn plan_centre(ui: &UiState, src: &Sources) -> Vec<Out> {
    let Some((fp_index, index, in_alternate)) = model::fpln_plan_centre(ui, src) else { return Vec::new() };
    vec![Out::Fms(HostCommand::SetPlanCentre { side: usize::from(!ui.captain), fp_index, index, in_alternate })]
}

pub fn key(ui: &mut UiState, src: &Sources, db: Option<&dyn NavDatabase>, k: Key) -> (bool, Vec<Out>) {
    let Some(field) = ui.focus.clone() else { return (false, Vec::new()) };
    match k {
        Key::Escape => {
            ui.release_keyboard();
            ui.close_popups();
            (true, Vec::new())
        }
        Key::Backspace => {
            ui.scratchpad.pop();
            (true, Vec::new())
        }
        Key::Char(c) => {
            let c = c.to_ascii_uppercase();
            if (c.is_ascii_alphanumeric() || "./+-/ ".contains(c)) && ui.scratchpad.len() < SCRATCHPAD_MAX {
                ui.scratchpad.push(c);
            }
            (true, Vec::new())
        }
        Key::Enter | Key::Delete => {
            let text = if k == Key::Delete { "CLR".to_string() } else { ui.scratchpad.trim().to_string() };
            ui.release_keyboard();
            ui.close_popups();
            if text.is_empty() {
                return (true, Vec::new());
            }
            (true, commit_field(ui, src, db, &field, &text))
        }
    }
}

fn commit_field(ui: &mut UiState, src: &Sources, db: Option<&dyn NavDatabase>, field: &str, text: &str) -> Vec<Out> {
    let f = field.split_once('|').map(|(_, a)| a).unwrap_or(field);
    let label = strip_dup(f.strip_prefix("field:").unwrap_or(f));
    let nth = f.split_once('#').and_then(|(_, n)| n.parse::<usize>().ok()).unwrap_or(1);
    match commit(ui, src, db, label, nth, text) {
        Ok(out) => out,
        Err(m) => {
            ui.entry_message = Some(m.to_string());
            Vec::new()
        }
    }
}

/// FBW `InputField` blur: leaving a field validates what was typed.
pub fn blur(ui: &mut UiState, src: &Sources) -> Vec<Out> {
    let Some(field) = ui.focus.clone() else { return Vec::new() };
    let text = ui.scratchpad.trim().to_string();
    ui.release_keyboard();
    if text.is_empty() {
        return Vec::new();
    }
    commit_field(ui, src, None, &field, &text)
}

const MMO: f64 = 0.89;
const VMO: f64 = 340.;
const MAX_CERTIFIED_ALT: f64 = 43100.;

fn parse_num(text: &str) -> Result<f64, &'static str> {
    text.trim().parse::<f64>().ok().filter(|v| v.is_finite()).ok_or(FORMAT_ERROR)
}

fn in_range(v: f64, lo: f64, hi: f64) -> Result<f64, &'static str> {
    if v < lo || v > hi {
        Err(OUT_OF_RANGE)
    } else {
        Ok(v)
    }
}

fn num(text: &str) -> Result<Option<f64>, &'static str> {
    if text == "CLR" {
        return Ok(None);
    }
    parse_num(text).map(Some)
}

fn num_in(text: &str, lo: f64, hi: f64) -> Result<Option<f64>, &'static str> {
    match num(text)? {
        Some(v) => in_range(v, lo, hi).map(Some),
        None => Ok(None),
    }
}

/// FBW `SpeedKnotsFormat(90, Vmo)`.
fn knots(text: &str) -> Result<Option<f64>, &'static str> {
    num_in(text, 90., VMO)
}

/// FBW `SpeedMachFormat(0.1, Mmo)`: `82` is .82.
fn mach(text: &str) -> Result<Option<f64>, &'static str> {
    if text == "CLR" {
        return Ok(None);
    }
    let mut v = parse_num(text)?;
    if v > MMO {
        v = parse_num(&format!("0.{text}"))?;
    }
    in_range(v, 0.1, MMO).map(Some)
}

/// FBW `FlightLevelFormat`: `FL350` or `350`.
fn flight_level(text: &str) -> Result<Option<f64>, &'static str> {
    if text == "CLR" {
        return Ok(None);
    }
    let t = text.strip_prefix("FL").filter(|r| !r.is_empty() && r.len() <= 3 && r.chars().all(|c| c.is_ascii_digit())).unwrap_or(text);
    in_range(parse_num(t)?, 0., MAX_CERTIFIED_ALT / 100.).map(Some)
}

/// FBW `AltitudeOrFlightLevelFormat`: up to three digits are hundreds of feet.
/// The plan the STEP ALTs page edits, its cruise level and its steps.
fn step_plan(ui: &UiState, src: &Sources) -> Result<(PlanRef, f64, Vec<(usize, f64)>), &'static str> {
    let idx = plan_index(ui, src);
    let p = src.plan(idx).ok_or(NOT_ALLOWED)?;
    let crz = src.perf(idx).and_then(|d| d.cruise_flight_level).ok_or(NOT_ALLOWED)?;
    Ok((PlanRef::from_index(idx), crz, model::cruise_steps(p)))
}

/// FBW `tryAddCruiseStep`: the step if the insertion rules allow it, else STEP NOT ALLOWED AT.
fn add_step(ui: &mut UiState, src: &Sources, r: PlanRef, crz: f64, others: &[(usize, f64)], leg: usize, altitude: f64) -> Option<Out> {
    if model::step_allowed(crz, others, leg, altitude) {
        ui.step_refused = None;
        return Some(plan_cmd(Plan::AddOrUpdateCruiseStep { index: leg, altitude, plan: r }));
    }
    let ident = src.plan(plan_index(ui, src)).and_then(|p| p.leg_at(leg)).map(|l| l.ident.clone()).unwrap_or_default();
    ui.step_refused = Some(format!("STEP NOT ALLOWED AT {ident}"));
    None
}

/// FBW `handleCruiseStepWaypointModified`: moves a step, or picks the waypoint of the entry line.
fn step_waypoint(ui: &mut UiState, src: &Sources, line: usize, leg: usize) -> Result<Vec<Out>, &'static str> {
    let (r, crz, mut steps) = step_plan(ui, src)?;
    if line < steps.len() {
        let (old, altitude) = steps.remove(line);
        let Some(add) = add_step(ui, src, r, crz, &steps, leg, altitude) else { return Ok(Vec::new()) };
        return Ok(vec![plan_cmd(Plan::RemoveCruiseStep { index: old, plan: r }), add]);
    }
    ui.step_new.0 = Some(leg);
    Ok(new_step(ui, src, r, crz, &steps))
}

/// FBW `handleCruiseStepAltitudeModified`: changes or clears a step, or sets the altitude of the entry line.
fn step_altitude(ui: &mut UiState, src: &Sources, line: usize, altitude: Option<f64>) -> Result<Vec<Out>, &'static str> {
    let (r, crz, mut steps) = step_plan(ui, src)?;
    if line < steps.len() {
        let (leg, _) = steps.remove(line);
        return Ok(match altitude {
            None => vec![plan_cmd(Plan::RemoveCruiseStep { index: leg, plan: r })],
            Some(a) => add_step(ui, src, r, crz, &steps, leg, a).into_iter().collect(),
        });
    }
    ui.step_new.1 = altitude;
    Ok(new_step(ui, src, r, crz, &steps))
}

fn new_step(ui: &mut UiState, src: &Sources, r: PlanRef, crz: f64, steps: &[(usize, f64)]) -> Vec<Out> {
    let (Some(leg), Some(altitude)) = ui.step_new else { return Vec::new() };
    ui.step_new = (None, None);
    add_step(ui, src, r, crz, steps, leg, altitude).into_iter().collect()
}

fn alt_or_fl(text: &str) -> Result<Option<f64>, &'static str> {
    if text == "CLR" {
        return Ok(None);
    }
    let t = text.strip_prefix("FL").unwrap_or(text);
    let v = parse_num(t)?;
    in_range(if t.len() <= 3 { v * 100. } else { v }, 0., MAX_CERTIFIED_ALT).map(Some)
}

/// FBW `AltitudeFormat(min, maxCertifiedAlt)`: feet as typed.
fn altitude(text: &str, min: f64) -> Result<Option<f64>, &'static str> {
    num_in(text, min, MAX_CERTIFIED_ALT)
}

/// FBW `TropoFormat`.
fn tropo(text: &str) -> Result<Option<f64>, &'static str> {
    if text == "CLR" {
        return Ok(None);
    }
    let v = parse_num(text)?;
    in_range(if text.len() <= 3 { v * 100. } else { v }, 1000., 60000.).map(Some)
}

/// FBW `CrzTempFormat`: a positive number without `+` is below zero.
fn crz_temp(text: &str) -> Result<Option<f64>, &'static str> {
    if text == "CLR" {
        return Ok(None);
    }
    let v = parse_num(text)?;
    in_range(if v > 0. && !text.starts_with('+') { -v } else { v }, -99., 99.).map(Some)
}

/// FBW `TripWindFormat`: `HD`/`-`/`H` is a headwind, `TL`/`+`/`T` a tailwind.
fn trip_wind(text: &str) -> Result<Option<f64>, &'static str> {
    if text == "CLR" {
        return Ok(None);
    }
    let (sign, rest) = if let Some(r) = text.strip_prefix("HD") {
        (-1., r)
    } else if let Some(r) = text.strip_prefix('-').or_else(|| text.strip_prefix('H')) {
        (-1., r)
    } else if let Some(r) = text.strip_prefix("TL") {
        (1., r)
    } else if let Some(r) = text.strip_prefix('+').or_else(|| text.strip_prefix('T')) {
        (1., r)
    } else {
        (1., text)
    };
    in_range(sign * parse_num(rest)?, -250., 250.).map(Some)
}

/// FBW `DescentRateFormat(-999, -100)`: a positive number is a descent.
fn descent_rate(text: &str) -> Result<Option<f64>, &'static str> {
    if text == "CLR" {
        return Ok(None);
    }
    let v = parse_num(text)?;
    in_range(if v > 0. { -v } else { v }, -999., -100.).map(Some)
}

/// FBW `QnhFormat`: `1013`, or `2992` / `29.92` inches.
fn qnh(text: &str) -> Result<Option<f64>, &'static str> {
    if text == "CLR" {
        return Ok(None);
    }
    let parsed = parse_num(text)?;
    let digits = |s: &str| s.chars().all(|c| c.is_ascii_digit());
    let inches_shape = (text.len() == 4 && digits(text)) || (text.len() == 5 && text.as_bytes()[2] == b'.' && digits(&text[..2]) && digits(&text[3..]));
    if inches_shape {
        let decimal = text.contains('.');
        let inches = if decimal { parsed } else { parsed / 100. };
        if (22.0..=32.48).contains(&inches) {
            return Ok(Some(inches));
        }
        if decimal {
            return Err(OUT_OF_RANGE);
        }
    }
    if !text.is_empty() && text.len() <= 4 && digits(text) {
        in_range(parsed, 745., 1100.).map(Some)
    } else {
        Err(FORMAT_ERROR)
    }
}

fn weight(text: &str, metric: bool) -> Result<Option<f64>, &'static str> {
    Ok(num(text)?.map(|v| model::weight_to_kg(v, metric)))
}

fn icao(text: &str) -> Result<String, &'static str> {
    if text.len() == 4 && text.chars().all(|c| c.is_ascii_alphanumeric()) {
        Ok(text.to_string())
    } else {
        Err(FORMAT_ERROR)
    }
}

fn fix(db: Option<&dyn NavDatabase>, ident: &str) -> Result<Fix, &'static str> {
    db.and_then(|d| d.search_fix(ident).into_iter().next()).ok_or(NOT_IN_DATABASE)
}

/// What validating a field does: the FMS command for its label (or `data-key`) on this page.
fn commit(ui: &mut UiState, src: &Sources, db: Option<&dyn NavDatabase>, label: &str, nth: usize, text: &str) -> Result<Vec<Out>, &'static str> {
    let idx = plan_index(ui, src);
    let r = PlanRef::from_index(idx);
    let p = |e: Entry| Ok(vec![perf(idx, e)]);
    let metric = ui.metric;
    let page = ui.page();
    match (page, label) {
        (Page::PosNavaids, "VOR1" | "VOR2" | "LS") => navaid_entry(src, db, label, nth, text),
        (Page::PosNavaids, "LIST OF DESELECTED NAVAIDS") => {
            let des = &src.navaids.deselected;
            if text == "CLR" {
                let ident = des.get(nth - 1).ok_or(NOT_ALLOWED)?;
                return Ok(vec![Out::Fms(HostCommand::DeselectNavaid { ident: ident.clone(), deselect: false })]);
            }
            if !(1..=5).contains(&text.len()) || !text.chars().all(|c| c.is_ascii_alphanumeric()) {
                return Err(FORMAT_ERROR);
            }
            if db.is_some_and(|d| d.navaids(text).is_empty()) {
                return Err(NOT_IN_DATABASE);
            }
            let mut out = Vec::new();
            if let Some(old) = des.get(nth - 1) {
                out.push(Out::Fms(HostCommand::DeselectNavaid { ident: old.clone(), deselect: false }));
            }
            out.push(Out::Fms(HostCommand::DeselectNavaid { ident: text.to_string(), deselect: true }));
            Ok(out)
        }
        (Page::SurvControls, "SQWK") => {
            // FBW `SquawkFormat`: four octal digits, sent as BCD16.
            if text.len() != 4 || !text.chars().all(|c| ('0'..='7').contains(&c)) {
                return Err(FORMAT_ERROR);
            }
            Ok(vec![Out::KeyEvent("XPNDR_SET".into(), u32::from_str_radix(text, 16).unwrap_or(0) as f64)])
        }
        (Page::Init, "FLT NBR") => Ok(vec![Out::Fms(HostCommand::SetFlightNumber { plan: idx, number: text.to_string() })]),
        (Page::Init, "FROM") | (Page::Init, "TO") => {
            let (from, to) = match text.split_once('/') {
                Some((f, t)) => (Some(icao(f)?), Some(icao(t)?)),
                None if label == "FROM" => (Some(icao(text)?), ui.pending_to.clone().or_else(|| src.plan(idx).and_then(|p| p.destination_airport.as_ref()).map(|a| a.ident.clone()))),
                None => (ui.pending_from.clone().or_else(|| src.plan(idx).and_then(|p| p.origin_airport.as_ref()).map(|a| a.ident.clone())), Some(icao(text)?)),
            };
            ui.pending_from = from.clone();
            ui.pending_to = to.clone();
            match (from, to) {
                (Some(from), Some(to)) => {
                    ui.pending_from = None;
                    ui.pending_to = None;
                    Ok(vec![plan_cmd(Plan::NewCityPair { from, to, alternate: None, plan: r })])
                }
                _ => Ok(Vec::new()),
            }
        }
        (Page::Init, "ALTN") => {
            let a = if text == "CLR" || text == "NONE" { None } else { Some(icao(text)?) };
            Ok(vec![plan_cmd(Plan::SetAlternate { icao: a, plan: r })])
        }
        (Page::Init | Page::Perf, "CRZ FL" | "CRZ") => p(Entry::CruiseFlightLevel(flight_level(text)?.ok_or(NOT_ALLOWED)?)),
        (Page::Init, "CRZ TEMP") => p(Entry::CruiseTemperature(crz_temp(text)?)),
        (Page::Init | Page::FuelLoad | Page::Perf, "CI") => p(Entry::CostIndex(num_in(text, 0., 999.)?)),
        (Page::Init, "TROPO") => p(Entry::Tropopause(tropo(text)?)),
        (Page::Init, "TRIP WIND") => p(Entry::TripWind(trip_wind(text)?)),
        (Page::FuelLoad, "ZFW") => p(Entry::ZeroFuelWeightKg(weight(text, metric)?)),
        (Page::FuelLoad, "ZFWCG" | "ZFW CG" | "CG") => p(Entry::ZeroFuelWeightCg(num(text)?)),
        (Page::FuelLoad, "BLOCK") => p(Entry::BlockFuelKg(weight(text, metric)?)),
        (Page::FuelLoad, "TAXI") => p(Entry::TaxiFuelKg(weight(text, metric)?)),
        (Page::FuelLoad, "RTE RSV") if nth == 1 => p(Entry::RouteReserveFuelKg(weight(text, metric)?)),
        (Page::FuelLoad, "RTE RSV") => p(Entry::RouteReservePercent(num(text)?)),
        (Page::FuelLoad, "ALTN") => p(Entry::AlternateFuelKg(weight(text, metric)?)),
        (Page::FuelLoad, "FINAL") if nth == 1 => p(Entry::FinalHoldingFuelKg(weight(text, metric)?)),
        (Page::FuelLoad, "FINAL") => p(Entry::FinalHoldingTimeMin(time_min(text)?)),
        (Page::FuelLoad, "MIN FUEL AT DEST") => p(Entry::MinDestFobKg(weight(text, metric)?)),
        (Page::FuelLoad, "PAX" | "PAX NBR") => p(Entry::PaxNumber(num_in(text, 0., 999.)?)),
        (Page::Perf, "V1") => p(Entry::V1(knots(text)?)),
        (Page::Perf, "VR") => p(Entry::Vr(knots(text)?)),
        (Page::Perf, "V2") => p(Entry::V2(knots(text)?)),
        (Page::Perf, "FLEX" | "FLEX TO TEMP") => p(Entry::FlexTemperature(num_in(text, 0., 99.)?)),
        (Page::Perf, "THS FOR") => p(Entry::ThsFor(num_in(text.trim_start_matches("UP").trim_start_matches("DN"), 0., 99.9)?)),
        (Page::Perf, "T.O SHIFT") => p(Entry::TakeoffShift(num(text)?)),
        (Page::Perf, "THR RED") if perf_tab(ui, src) == 5 => p(Entry::MissedThrustReductionAltitude(alt_or_fl(text)?)),
        (Page::Perf, "ACCEL") if perf_tab(ui, src) == 5 => p(Entry::MissedAccelerationAltitude(alt_or_fl(text)?)),
        (Page::Perf, "EO ACCEL") if perf_tab(ui, src) == 5 => p(Entry::MissedEngineOutAccelerationAltitude(alt_or_fl(text)?)),
        (Page::Perf, "THR RED") => p(Entry::ThrustReductionAltitude(alt_or_fl(text)?)),
        (Page::Perf, "ACCEL") => p(Entry::AccelerationAltitude(alt_or_fl(text)?)),
        (Page::Perf, "EO ACCEL") => p(Entry::EngineOutAccelerationAltitude(alt_or_fl(text)?)),
        (Page::Perf, "TRANS") if perf_tab(ui, src) >= 3 => p(Entry::TransitionLevel(flight_level(text)?)),
        (Page::Perf, "TRANS") => p(Entry::TransitionAltitude(altitude(text, 1.)?)),
        (Page::Perf, "N1") => p(Entry::NoiseN1(num_in(text, 40., 110.)?)),
        (Page::Perf, "SPD") => p(Entry::NoiseSpeed(knots(text)?)),
        (Page::Perf, "END" | "NOISE END") => p(Entry::NoiseEndAltitude(alt_or_fl(text)?)),
        (Page::Perf, "PRESEL") => p(Entry::PreselectedClimbSpeed(knots(text)?)),
        (Page::Perf, "PRESEL MACH") => p(Entry::PreselectedCruiseSpeed(mach(text)?)),
        (Page::Perf, "PRESEL SPD") => p(Entry::PreselectedCruiseSpeed(knots(text)?)),
        (Page::Perf, "DES MACH") => p(Entry::ManagedDescentMach(mach(text)?)),
        (Page::Perf, "DES SPD") => p(Entry::ManagedDescentSpeed(knots(text)?)),
        (Page::Perf, "DES CABIN RATE" | "CABIN RATE") => p(Entry::DescentCabinRate(descent_rate(text)?)),
        (Page::Perf, "QNH") => p(Entry::ApproachQnh(qnh(text)?)),
        (Page::Perf, "OAT" | "TEMP") => p(Entry::ApproachTemperature(num_in(text, -99., 99.)?)),
        (Page::Perf, "WIND DIR") => p(Entry::ApproachWindDirection(num_in(text, 0., 359.)?)),
        (Page::Perf, "WIND SPD") => p(Entry::ApproachWindMagnitude(num_in(text, 0., 250.)?)),
        (Page::Perf, "MAG WIND") => {
            let (d, s) = text.split_once('/').ok_or(FORMAT_ERROR)?;
            let mut out = Vec::new();
            if !d.is_empty() {
                out.push(perf(idx, Entry::ApproachWindDirection(num_in(d, 0., 359.)?)));
            }
            if !s.is_empty() {
                out.push(perf(idx, Entry::ApproachWindMagnitude(num_in(s, 0., 250.)?)));
            }
            Ok(out)
        }
        (Page::Perf, "BARO") => p(Entry::ApproachBaroMinimum(altitude(text, 0.)?)),
        (Page::Perf, "RADIO") => p(Entry::ApproachRadioMinimum(if matches!(text, "NO DH" | "NODH" | "NONE" | "NO") { Some(0.) } else { altitude(text, 1.)? })),
        (Page::Perf, "VAPP") => p(Entry::Vapp(knots(text)?)),
        (Page::VertRev, "STEP ALT") => step_altitude(ui, src, nth.saturating_sub(1), alt_or_fl(text)?),
        (Page::VertRev, "SPD CSTR" | "SPD") => {
            let leg = model::vert_rev_selected(ui, src).ok_or(NOT_ALLOWED)?;
            Ok(vec![plan_cmd(Plan::SetPilotSpeedConstraint { index: leg, descent: src.phase >= model::PHASE_CRUISE, speed: knots(text)?, plan: r })])
        }
        (Page::VertRev, "ALT CSTR" | "ALT") => {
            let leg = model::vert_rev_selected(ui, src).ok_or(NOT_ALLOWED)?;
            let descriptor = src.plan(idx).and_then(|p| p.leg_at(leg)).and_then(|l| l.altitude_constraint()).map(|c| if matches!(c.descriptor.as_str(), "+" | "-") { c.descriptor } else { "@".to_string() }).unwrap_or_else(|| "@".into());
            let c = alt_or_fl(text)?.map(|a| AltitudeConstraint { descriptor, altitude1: a, altitude2: None });
            Ok(vec![plan_cmd(Plan::SetPilotAltitudeConstraint { index: leg, descent: src.phase >= model::PHASE_CRUISE, constraint: c, plan: r })])
        }
        (Page::Fpln, _) if ui.insert_next_open || ui.new_dest_open => {
            let leg = ui.revised_leg.ok_or(NOT_ALLOWED)?;
            let out = if ui.new_dest_open {
                plan_cmd(Plan::NewDest { index: leg, airport: icao(text)?, plan: r, alternate: model::proc_target_is_alternate(ui, src, idx) })
            } else {
                plan_cmd(Plan::NextWaypoint { index: leg, waypoint: fix(db, text)?, plan: r })
            };
            ui.new_dest_open = false;
            ui.insert_next_open = false;
            reset_revised(ui);
            Ok(vec![out])
        }
        (Page::DirTo, _) => {
            let f = fix(db, text)?;
            let mut out = Vec::new();
            if src.tmpy() {
                out.push(plan_cmd(Plan::TemporaryDelete));
            }
            ui.dir_to_selected = None;
            ui.dir_to_text = f.ident.clone();
            out.push(plan_cmd(Plan::DirectToWaypoint { ppos: ppos(src), true_track: src.var("GPS GROUND TRUE TRACK"), waypoint: f, mag_var: mag_var(src), with_abeam: false, plan: PlanRef::Active }));
            Ok(out)
        }
        _ => Err(NOT_ALLOWED),
    }
}

fn perf_tab(ui: &UiState, src: &Sources) -> usize {
    ui.tab(Page::Perf, model::perf_tab_default(src, plan_index(ui, src)))
}

fn time_min(text: &str) -> Result<Option<f64>, &'static str> {
    if text == "CLR" {
        return Ok(None);
    }
    if text.len() == 4 && text.chars().all(|c| c.is_ascii_digit()) {
        let h: f64 = text[..2].parse().map_err(|_| FORMAT_ERROR)?;
        let m: f64 = text[2..].parse().map_err(|_| FORMAT_ERROR)?;
        return Ok(Some(h * 60. + m));
    }
    num(text)
}

/// FBW `MfdFmsPositionNavaids`: VOR1/VOR2/LS rows, field 1 ident, 2 frequency, 3 course.
fn navaid_entry(src: &Sources, db: Option<&dyn NavDatabase>, label: &str, nth: usize, text: &str) -> Result<Vec<Out>, &'static str> {
    let n = src.navaids;
    let vor = match label {
        "VOR1" => Some(0),
        "VOR2" => Some(1),
        _ => None,
    };
    let t = vor.map_or(&n.ls, |i| &n.vor[i]);
    if vor.is_none() && nth < 3 && n.ls_locked {
        return Err(NOT_ALLOWED);
    }
    let tune = |entry| Out::Fms(match vor {
        Some(index) => HostCommand::TuneVor { index, entry },
        None => HostCommand::TuneLs(entry),
    });
    let entry = match (nth, text) {
        (3, _) => {
            let course = num_in(text, 0., 360.)?;
            return Ok(vec![Out::Fms(match vor {
                Some(index) => HostCommand::VorCourse { index, course },
                None => HostCommand::LsCourse(course),
            })]);
        }
        (1, "CLR") if t.ident_manual => NavaidEntry::Clear,
        (2, "CLR") if t.freq_manual => NavaidEntry::Clear,
        (_, "CLR") => return Err(NOT_ALLOWED),
        (1, _) => {
            if !(1..=4).contains(&text.len()) || !text.chars().all(|c| c.is_ascii_alphanumeric()) {
                return Err(FORMAT_ERROR);
            }
            // The FMS picks the nearest match; this only catches idents the database lacks.
            let known = |d: &dyn NavDatabase| match vor {
                Some(_) => d.navaids(text).iter().any(|f| f.database_id.starts_with('V')),
                None => d.search_fix(text).iter().any(|f| f.database_id.starts_with('V')),
            };
            if db.is_some_and(|d| !known(d)) {
                return Err(NOT_IN_DATABASE);
            }
            if vor.is_some() && n.deselected.iter().any(|d| d == text) {
                return Err(NOT_ALLOWED);
            }
            NavaidEntry::Ident(text.to_string())
        }
        _ => {
            // FBW `VorFrequencyFormat` / `LsFrequencyFormat`.
            let hi = if vor.is_some() { 117.95 } else { 111.95 };
            NavaidEntry::Freq(in_range(parse_num(text)?, 108., hi)?)
        }
    };
    Ok(vec![tune(entry)])
}
