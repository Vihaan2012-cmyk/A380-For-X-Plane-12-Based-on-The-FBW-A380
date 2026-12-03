//! Offline EFB pages for the website renders: `cargo test --lib efb_native::site_renders -- --ignored`, driven by env vars.

use super::engine::Efb;
use super::tests::FileBackend;

fn env_list(name: &str) -> Vec<String> {
    std::env::var(name).unwrap_or_default().split(';').map(str::trim).filter(|s| !s.is_empty()).map(str::to_string).collect()
}

fn breaker_number(def: &crate::breakers::BreakerDef) -> usize {
    if let Some(n) = def.panel_node.and_then(crate::circuits::panel_cb_number) {
        return n;
    }
    crate::breakers::catalog().iter().filter(|d| d.panel_node.is_none()).position(|d| d.id == def.id).map_or(crate::breakers::EXTRA_BASE, |i| crate::breakers::EXTRA_BASE + i)
}

fn set_var(name: &str, value: f64) {
    let mut s = crate::snapshot().lock().unwrap();
    if let Some(i) = s.find(name) {
        s.values[i] = value;
        return;
    }
    let i = s.names.len();
    s.names.push(name.to_string());
    s.values.push(value);
    s.sources.push(crate::FROM_SYSTEMS);
    s.datarefs.push(String::new());
    s.index.insert(name.to_string(), i);
    s.generation += 1;
}

#[test]
#[ignore]
fn families() {
    let _g = crate::failures::tests::serial();
    let v: serde_json::Value = serde_json::from_str(&crate::study::web::failures_json()).unwrap();
    let list: Vec<efb_pages::failures::Failure> = serde_json::from_value(v["failures"].clone()).unwrap();
    let model = efb_pages::failures::FailuresModel::from_list(list, Vec::new());
    let out: Vec<serde_json::Value> = model
        .families
        .iter()
        .map(|f| serde_json::json!({ "key": f.key, "chapter": f.chapter, "title": f.title, "modes": f.modes.iter().map(|(m, us)| serde_json::json!({ "mode": m, "units": us.iter().map(|u| format!("{} {}", u.id, u.name)).collect::<Vec<_>>() })).collect::<Vec<_>>() }))
        .collect();
    std::fs::write(std::env::var("EFB_SITE_OUT").unwrap() + "/families.json", serde_json::to_string_pretty(&out).unwrap()).unwrap();
    let cbs: Vec<String> = crate::breakers::catalog().iter().map(|d| format!("{} {:?}", d.id, d.panel_node)).collect();
    std::fs::write(std::env::var("EFB_SITE_OUT").unwrap() + "/breakers.txt", cbs.join("
")).unwrap();
}

/// `EFB_SITE_FAILURES` ids and `EFB_SITE_BREAKERS` `id` or `id:thermal`, then for each `EFB_SITE_PAGES` entry
/// `name=act,act,...` the page after those actions, written to `EFB_SITE_OUT/<name>.html`.
#[test]
#[ignore]
fn pages() {
    let _g = crate::failures::tests::serial();
    let out = std::env::var("EFB_SITE_OUT").unwrap();
    for id in env_list("EFB_SITE_FAILURES") {
        crate::failures::set_active(id.parse().unwrap(), true);
    }
    for spec in env_list("EFB_SITE_BREAKERS") {
        let (id, trip) = spec.split_once(':').unwrap_or((&spec, ""));
        let def = crate::breakers::catalog().iter().find(|d| d.id == id).unwrap_or_else(|| panic!("no breaker {id}"));
        let n = breaker_number(def);
        set_var(&format!("CIRCUIT BREAKER CLOSED:{n}"), 0.);
        set_var(&format!("CIRCUIT TRIP CAUSE:{n}"), if trip == "thermal" { 1. } else if trip == "magnetic" { 2. } else { 0. });
    }
    for page in env_list("EFB_SITE_PAGES") {
        let (name, acts) = page.split_once('=').unwrap_or((&page, ""));
        let mut efb = Efb::new(FileBackend::new(&format!("site-{name}")));
        efb.locked = false;
        efb.bg_url = "../../../plugins/fbw_a380_systems/bg/gate.png".into();
        let mut html = String::new();
        for act in acts.split(',').filter(|a| !a.is_empty()) {
            efb.tick(1.0);
            if let Some(h) = efb.document() {
                html = h.to_string();
            }
            efb.activate(act);
        }
        for _ in 0..5 {
            efb.tick(1.0);
            if let Some(h) = efb.document() {
                html = h.to_string();
            }
        }
        std::fs::write(format!("{out}/{name}.html"), html).unwrap();
    }
}
