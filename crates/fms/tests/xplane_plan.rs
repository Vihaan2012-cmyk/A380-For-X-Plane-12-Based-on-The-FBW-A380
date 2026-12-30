use fms::navdb::{MemoryNavDb, NavDatabase};
use fms::plan::FlightPlan;
use fms::service::{Command, Fms, PlanRef};
use fms::xplane_plan::{uplink_xplane_plan, PointKind, XplanePlan};

fn db() -> MemoryNavDb {
    MemoryNavDb::from_fixture_json(include_str!("fixtures/navdb.json")).expect("fixture")
}

/// As Little Navmap writes it.
const PLAN: &str = "I
1100 Version
CYCLE 2612
ADEP EGLL
DEPRWY RW09L
SID BPK5K
ADES KJFK
DESRWY RW04R
STAR CAMRN4
APP D04R
NUMENR 11
1 EGLL ADEP 83.000000 51.477500 -0.461389
3 CPT DRCT 35000.000000 51.491572 -1.219692
11 IPNOX DRCT 35000.000000 54.227778 -2.706111
11 OLPOP UN57 35000.000000 54.092222 -2.535556
11 SETEL UN57 35000.000000 54.012400 -2.435753
28 +55.000_-010.000 DRCT 35000.000000 55.000000 -10.000000
11 GONZZ DRCT 35000.000000 43.089444 -76.686667
11 PUPPY Q822 35000.000000 43.057350 -75.294250
11 PAYGE Q822 35000.000000 43.014022 -74.253544
3 ENE DRCT 35000.000000 43.425672 -70.613525
1 KJFK ADES 13.000000 40.639801 -73.778900
";

fn load(text: &str) -> (Fms, Vec<String>) {
    let mut fms = Fms::new();
    let skipped = uplink_xplane_plan(&mut fms, &db(), &XplanePlan::parse(text).expect("parse")).expect("uplink");
    (fms, skipped)
}

fn uplink(fms: &Fms) -> &FlightPlan {
    fms.plan(PlanRef::Uplink).expect("uplink plan")
}

/// Leg idents in order, `--` for a discontinuity.
fn legs(p: &FlightPlan) -> Vec<String> {
    (0..p.leg_count()).filter_map(|i| p.element_at(i)).map(|e| e.leg().map_or("--".into(), |l| l.ident.clone())).collect()
}

fn in_order(all: &[String], wanted: &[&str]) {
    let mut rest = all.iter();
    for w in wanted {
        assert!(rest.any(|l| l == w), "{w} missing or out of order in {all:?}");
    }
}

#[test]
fn reads_the_header_and_points() {
    let p = XplanePlan::parse(PLAN).unwrap();
    assert_eq!((p.origin.as_str(), p.destination.as_str()), ("EGLL", "KJFK"));
    assert_eq!(p.departure_runway.as_deref(), Some("09L"));
    assert_eq!(p.approach.as_deref(), Some("D04R"));
    assert_eq!(p.route.len(), 9, "the airports are not route points");
    assert_eq!(p.route[2].airway.as_deref(), Some("UN57"));
    assert_eq!(p.route[0].airway, None);
    assert_eq!(p.route[4].kind, PointKind::LatLong);
    let windows = XplanePlan::parse(&format!("\u{feff}{}", PLAN.replace('\n', "\r\n"))).unwrap();
    assert_eq!(windows, p);
}

#[test]
fn reads_version_3() {
    let p = XplanePlan::parse("I\n3 version\n1\n2\n1 EGLL 0.0 51.4775 -0.4614\n3 CPT 0.0 51.491572 -1.219692\n1 KJFK 0.0 40.6398 -73.7789\n").unwrap();
    assert_eq!((p.origin.as_str(), p.destination.as_str(), p.route.len()), ("EGLL", "KJFK", 1));
}

#[test]
fn refuses_what_it_cannot_fly() {
    for bad in [
        "",
        "hello",
        "I\n9 version\n",
        "I\n1100 Version\nCYCLE 2612\nADEP EGLL\nNUMENR 0\n",
        "I\n1100 Version\nDEP CPT\nADES KJFK\n",
        "I\n1100 Version\nADEP EGLL\nADES KJFK\n3 CPT DRCT 0 north west\n",
        "I\n1100 Version\nADEP EGLL\nADES KJFK\n3 CPT DRCT 0 NaN 1.0\n",
    ] {
        assert!(XplanePlan::parse(bad).is_err(), "{bad:?}");
    }
    let unknown = XplanePlan::parse(&PLAN.replace("KJFK", "ZZZZ")).unwrap();
    let mut fms = Fms::new();
    assert!(uplink_xplane_plan(&mut fms, &db(), &unknown).unwrap_err().to_string().contains("ZZZZ"));
    assert!(fms.plan(PlanRef::Uplink).is_none(), "nothing half loaded is left to insert");
}

#[test]
fn the_whole_plan_loads_and_inserts() {
    let (mut fms, skipped) = load(PLAN);
    assert_eq!(skipped, Vec::<String>::new());
    let p = uplink(&fms);
    in_order(&legs(p), &["BPK", "CPT", "IPNOX", "OLPOP", "SETEL", "N55W010", "GONZZ", "PUPPY", "PAYGE", "ENE"]);
    assert_eq!(legs(p).iter().filter(|l| *l == "OLPOP").count(), 1);
    assert_eq!(p.origin_runway.as_ref().unwrap().fix.ident, "EGLL09L");
    assert_eq!(p.departure.get().unwrap().ident, "BPK5K");
    assert_eq!(p.destination_runway.as_ref().unwrap().fix.ident, "KJFK04R");
    assert_eq!(p.approach.as_ref().unwrap().ident, "D04R");
    assert_eq!(p.arrival.get().unwrap().ident, "CAMRN4");
    let before = legs(p);
    fms.execute(&db(), Command::UplinkInsert).unwrap();
    assert_eq!(legs(fms.active().unwrap()), before);
}

#[test]
fn a_missing_waypoint_leaves_a_gap_and_is_reported() {
    let (fms, skipped) = load(&PLAN.replace("3 ENE DRCT", "3 NOPE DRCT"));
    assert_eq!(skipped, ["WAYPOINT NOPE"]);
    in_order(&legs(uplink(&fms)), &["PAYGE", "--"]);
}

#[test]
fn a_same_named_fix_far_away_is_not_used() {
    let (fms, skipped) = load(&PLAN.replace("3 ENE DRCT 35000.000000 43.425672 -70.613525", "3 ENE DRCT 35000.000000 20.000000 30.000000"));
    assert_eq!(skipped, ["WAYPOINT ENE"]);
    assert!(!legs(uplink(&fms)).iter().any(|l| l == "ENE"));
}

#[test]
fn a_missing_airway_keeps_its_waypoints() {
    let (fms, skipped) = load(&PLAN.replace("UN57", "UZ999"));
    assert_eq!(skipped, ["AIRWAY UZ999"]);
    in_order(&legs(uplink(&fms)), &["IPNOX", "OLPOP", "SETEL", "N55W010"]);
}

#[test]
fn missing_procedures_are_reported_and_the_rest_loads() {
    let text = PLAN.replace("SID BPK5K", "SID NOSID1\nSIDTRANS ABC").replace("STAR CAMRN4", "STAR NOSTAR").replace("APP D04R", "APP I99");
    let (fms, skipped) = load(&text);
    assert_eq!(skipped, ["SID NOSID1", "APPR I99", "STAR NOSTAR"]);
    let p = uplink(&fms);
    assert_eq!(p.origin_runway.as_ref().unwrap().fix.ident, "EGLL09L");
    assert_eq!(p.destination_runway.as_ref().unwrap().fix.ident, "KJFK04R", "DESRWY still applies without the approach");
    in_order(&legs(p), &["CPT", "ENE"]);
}

#[test]
fn a_plan_without_procedures_loads_as_a_bare_route() {
    let text: String = PLAN.lines().filter(|l| !["DEPRWY", "SID", "DESRWY", "STAR", "APP"].iter().any(|k| l.starts_with(k))).map(|l| format!("{l}\n")).collect();
    let (fms, skipped) = load(&text);
    assert!(skipped.is_empty(), "{skipped:?}");
    assert!(uplink(&fms).origin_runway.is_none());
    assert_eq!(db().airport("EGLL").unwrap().ident, "EGLL");
}

#[test]
fn the_highest_point_is_the_cruise_level() {
    let (mut fms, _) = load(PLAN);
    assert_eq!(uplink(&fms).performance.cruise_flight_level, Some(350.));
    fms.execute(&db(), Command::UplinkInsert).unwrap();
    fms.sync_perf();
    assert_eq!(fms.perf.get(0).unwrap().cruise_flight_level, Some(350.), "INIT and PERF show it after INSERT*");

    // A climb and descent profile, then a low flight.
    let profile = PLAN.replacen("35000.000000", "12000.000000", 2);
    assert_eq!(XplanePlan::parse(&profile).unwrap().cruise_flight_level(), Some(350.));
    let low = PLAN.replace("35000.000000", "3500.000000");
    assert_eq!(XplanePlan::parse(&low).unwrap().cruise_flight_level(), Some(35.));
}

#[test]
fn a_plan_without_a_usable_altitude_leaves_the_cruise_level_to_the_crew() {
    for altitude in ["0.000000", "60000.000000"] {
        let (fms, skipped) = load(&PLAN.replace("35000.000000", altitude));
        assert!(skipped.is_empty(), "{skipped:?}");
        assert_eq!(uplink(&fms).performance.cruise_flight_level, None);
    }
}

fn gaps(p: &FlightPlan) -> Vec<(String, String)> {
    let all = legs(p);
    (1..all.len() - 1).filter(|&i| all[i] == "--").map(|i| (all[i - 1].clone(), all[i + 1].clone())).collect()
}

#[test]
fn the_route_joins_the_sid_and_the_star() {
    let (fms, skipped) = load(PLAN);
    assert_eq!(skipped, Vec::<String>::new());
    let all = legs(uplink(&fms));
    in_order(&all, &["BPK", "CPT"]);
    in_order(&all, &["ENE", "CAMRN"]);
    assert!(!gaps(uplink(&fms)).iter().any(|(a, b)| b == "CPT" || a == "ENE"), "{all:?}");
}

#[test]
fn a_gap_stays_where_the_database_lacks_a_part_of_the_plan() {
    let (fms, _) = load(&PLAN.replace("STAR CAMRN4", "STAR CAMRN4\nSTARTRANS NOSUCH").replace("SID BPK5K", "SID BPK5K\nSIDTRANS NOSUCH"));
    let gaps = gaps(uplink(&fms));
    assert!(gaps.iter().any(|(_, b)| b == "CPT") && gaps.iter().any(|(a, _)| a == "ENE"), "{gaps:?}");

    let (fms, _) = load(&PLAN.replace("3 ENE DRCT", "3 QQQQQ DRCT").replace("3 CPT DRCT", "3 QQQQQ DRCT"));
    let all = legs(uplink(&fms));
    in_order(&all, &["PAYGE", "--", "CAMRN"]);
}
