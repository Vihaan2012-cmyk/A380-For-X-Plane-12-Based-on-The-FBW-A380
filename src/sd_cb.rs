//! The C/B system display page's list (FCOM DSC-24-20 "C/B ECAM PAGE").
//!
//! The ELMS C/B monitoring function "identifies the tripped C/Bs that connect
//! loads to the electrical networks and displays these tripped C/Bs on the C/B
//! page of the SD", the last one at the top.
//!
//! Two catalogues hold breakers and both belong on the page: `crate::breakers`
//! (the named panel breakers the crew pulls, FLAPS/SLATS among them) and
//! `deep::breakers` (the 399 ELMS trip units `BREAKERS_TRIPPED_NOT_COMMANDED_
//! COUNT` and ELEC C/B TRIPPED are built from). The first publishes its open
//! ones through [`set_panel_open`] out of the loop that already reads them;
//! the second is read from `BKR_<id>_STATUS`, and only when
//! `BREAKERS_OPEN_COUNT` says something is open, so a healthy aircraft costs
//! one variable read.

use std::sync::Mutex;

use serde_json::{json, Value};

use crate::deep::breakers::catalog;
// `Io` exists with the js feature only (lib.rs), and so does the page logic.
#[cfg(feature = "js")]
use crate::native_systems_host::Io;

pub const TOPIC: &str = "sd_cb_tripped";

/// One open breaker of `crate::breakers`, as its own tick found it.
pub struct PanelOpen {
    pub id: &'static str,
    pub name: &'static str,
    pub ata: u16,
    pub bus: String,
    /// Where the crew reaches it: the overhead RESET panel, or nothing for a
    /// breaker this catalogue places nowhere the crew can see.
    pub loc: &'static str,
    /// `CIRCUIT TRIP CAUSE`: 0 the crew pulled it, 1 thermal, 2 magnetic.
    pub cause: f64,
}

static PANEL_OPEN: Mutex<Vec<PanelOpen>> = Mutex::new(Vec::new());

/// `crate::breakers::post_systems` publishes its open breakers here each tick.
pub fn set_panel_open(open: Vec<PanelOpen>) {
    if let Ok(mut g) = PANEL_OPEN.lock() {
        *g = open;
    }
}

/// `status_code` in `deep::breakers::live`: 0 closed, 1 open because someone
/// commanded or pulled it, 2-4 a thermal, magnetic or arc-fault trip, 5 the
/// repeated-trip lockout.
fn deep_state(code: f64) -> Option<&'static str> {
    match code.round() as i64 {
        1 => Some("PULLED"),
        2 | 3 => Some("TRIPPED"),
        4 => Some("ARC FAULT"),
        5 => Some("LOCKED OUT"),
        _ => None,
    }
}

fn panel_state(cause: f64) -> &'static str {
    if cause > 0.0 {
        "TRIPPED"
    } else {
        "PULLED"
    }
}

#[derive(Default)]
pub struct SdCb {
    /// The open breakers' keys, most recently opened first.
    order: Vec<String>,
    published: Option<Value>,
}

#[cfg(feature = "js")]
impl SdCb {
    pub fn frame(&mut self, io: &mut dyn Io, out: &mut Vec<(String, Value)>) {
        let mut open: Vec<(String, Value)> = Vec::new();
        if let Ok(panel) = PANEL_OPEN.lock() {
            for p in panel.iter() {
                let line = json!({"name": p.name, "ata": p.ata, "bus": p.bus, "loc": p.loc, "state": panel_state(p.cause)});
                open.push((format!("p:{}", p.id), line));
            }
        }
        if io.get("L:A32NX_BREAKERS_OPEN_COUNT", "number") > 0.0 {
            for d in catalog::all() {
                let Some(state) = deep_state(io.get(&format!("L:A32NX_BKR_{}_STATUS", d.id), "number")) else { continue };
                let loc = format!("{} {}-{}", d.panel.code(), d.position.row, d.position.column);
                let line = json!({"name": d.name, "ata": d.ata, "bus": d.bus.label(), "loc": loc, "state": state});
                open.push((format!("d:{}", d.id), line));
            }
        }
        self.order.retain(|k| open.iter().any(|(n, _)| n == k));
        for (k, _) in &open {
            if !self.order.contains(k) {
                self.order.insert(0, k.clone());
            }
        }
        let cb: Vec<Value> = self.order.iter().filter_map(|k| open.iter().find(|(n, _)| n == k).map(|(_, v)| v.clone())).collect();
        let lost = io.get("L:A32NX_BREAKERS_CB_MONITORING_FAULT", "bool") != 0.0;
        let emer_lost = io.get("L:A32NX_BREAKERS_EMER_CB_MONITORING_FAULT", "bool") != 0.0;
        let value = json!({"avail": !lost, "emer": !emer_lost, "cb": cb});
        if self.published.as_ref() != Some(&value) {
            self.published = Some(value.clone());
            out.push((TOPIC.to_string(), value));
        }
    }
}

#[cfg(all(test, feature = "js"))]
mod tests {
    use super::*;
    use std::collections::HashMap;

    /// Every test here writes the one global `PANEL_OPEN`.
    static ONE_AT_A_TIME: Mutex<()> = Mutex::new(());
    fn alone() -> std::sync::MutexGuard<'static, ()> {
        ONE_AT_A_TIME.lock().unwrap_or_else(|e| e.into_inner())
    }

    #[derive(Default)]
    struct FakeIo(HashMap<String, f64>);

    impl Io for FakeIo {
        fn get(&mut self, name: &str, _unit: &str) -> f64 {
            self.0.get(name).copied().unwrap_or(0.0)
        }
        fn set(&mut self, name: &str, value: f64) {
            self.0.insert(name.to_string(), value);
        }
        fn get_string(&mut self, _name: &str) -> String {
            String::new()
        }
        fn set_string(&mut self, _name: &str, _value: &str) {}
        fn failure(&mut self, _id: u64) -> bool {
            false
        }
        fn key(&mut self, _name: &str, _args: &[f64]) {}
        fn stored(&mut self, _key: &str) -> Option<String> {
            None
        }
        fn nearest_airport(&mut self) -> Option<String> {
            None
        }
    }

    fn open_deep(io: &mut FakeIo, id: &str, code: f64) {
        io.set(&format!("L:A32NX_BKR_{id}_STATUS"), code);
        let n = io.0.iter().filter(|(k, v)| k.starts_with("L:A32NX_BKR_") && **v != 0.0).count() as f64;
        io.set("L:A32NX_BREAKERS_OPEN_COUNT", n);
    }

    fn panel(id: &'static str, name: &'static str, cause: f64) -> PanelOpen {
        PanelOpen { id, name, ata: 27, bus: "DC ESS".into(), loc: "OVHD RESET", cause }
    }

    fn names(out: &[(String, Value)]) -> Vec<String> {
        let v = &out.last().expect("a topic was published").1;
        v["cb"].as_array().expect("an array").iter().map(|l| l["name"].as_str().unwrap_or("").to_string()).collect()
    }

    #[test]
    fn a_healthy_aircraft_publishes_an_empty_list_once() {
        let _g = alone();
        set_panel_open(Vec::new());
        let (mut io, mut sd, mut out) = (FakeIo::default(), SdCb::default(), Vec::new());
        sd.frame(&mut io, &mut out);
        assert_eq!(out.len(), 1);
        assert_eq!(out[0].0, TOPIC);
        assert_eq!(names(&out), Vec::<String>::new());
        assert_eq!(out[0].1["avail"], true);
        sd.frame(&mut io, &mut out);
        assert_eq!(out.len(), 1, "nothing changed, so nothing is published again");
    }

    #[test]
    fn a_pulled_panel_breaker_is_listed_and_is_not_a_trip() {
        let _g = alone();
        // The flaps C/B the crew pulls: `crate::breakers`, not a deep trip unit.
        set_panel_open(vec![panel("flaps-1", "FLAPS 1", 0.0)]);
        let (mut io, mut sd, mut out) = (FakeIo::default(), SdCb::default(), Vec::new());
        sd.frame(&mut io, &mut out);
        assert_eq!(names(&out), ["FLAPS 1"]);
        let line = &out.last().expect("published").1["cb"][0];
        assert_eq!(line["state"], "PULLED");
        assert_eq!(line["ata"], 27);
        set_panel_open(Vec::new());
        sd.frame(&mut io, &mut out);
        assert_eq!(names(&out), Vec::<String>::new(), "pushed back in, it leaves the list");
    }

    #[test]
    fn the_last_breaker_to_open_is_at_the_top() {
        let _g = alone();
        set_panel_open(vec![panel("flaps-1", "FLAPS 1", 0.0)]);
        let (mut io, mut sd, mut out) = (FakeIo::default(), SdCb::default(), Vec::new());
        sd.frame(&mut io, &mut out);
        assert_eq!(names(&out), ["FLAPS 1"]);
        set_panel_open(vec![panel("flaps-1", "FLAPS 1", 0.0), panel("slats-1", "SLATS 1", 1.0)]);
        sd.frame(&mut io, &mut out);
        assert_eq!(names(&out), ["SLATS 1", "FLAPS 1"], "the newest first");
        assert_eq!(out.last().expect("published").1["cb"][0]["state"], "TRIPPED");
    }

    #[test]
    fn a_deep_trip_unit_joins_the_list() {
        let _g = alone();
        set_panel_open(Vec::new());
        let (mut io, mut sd, mut out) = (FakeIo::default(), SdCb::default(), Vec::new());
        let id = catalog::all()[0].id;
        open_deep(&mut io, id, 2.0);
        sd.frame(&mut io, &mut out);
        assert_eq!(names(&out), [catalog::all()[0].name]);
        assert_eq!(out.last().expect("published").1["cb"][0]["state"], "TRIPPED");
    }

    #[test]
    fn monitoring_lost_is_published() {
        let _g = alone();
        set_panel_open(Vec::new());
        let (mut io, mut sd, mut out) = (FakeIo::default(), SdCb::default(), Vec::new());
        io.set("L:A32NX_BREAKERS_CB_MONITORING_FAULT", 1.0);
        io.set("L:A32NX_BREAKERS_EMER_CB_MONITORING_FAULT", 1.0);
        sd.frame(&mut io, &mut out);
        assert_eq!(out[0].1["avail"], false);
        assert_eq!(out[0].1["emer"], false);
    }
}
