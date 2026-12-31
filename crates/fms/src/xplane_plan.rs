//! X-Plane `.fms` flight plans (versions 1100 and 3), as X-Plane and Little Navmap save them.
//!
//! The route goes into the uplink plan through the same steps as the SimBrief import, then
//! the runways and procedures are selected with the commands the MFD's F-PLN pages send.
//! The format has no cost index, alternate or flight number. It has no cruise level either, but
//! an altitude for every point, and the highest of those is taken as the cruise level.

use crate::geo::Coordinates;
use crate::navdb::{Fix, NavDatabase, Procedure, Transition};
use crate::plan::{FlightPlan, FmsError, FmsResult, SegmentClass};
use crate::service::{Command, Fms, PlanRef};
use crate::uplink::{insert_route, pick_airway, pick_fix, RouteChunk};

/// A fix this far from the file's position is another fix with the same name.
const MAX_FIX_OFFSET_NM: f64 = 10.;
/// The A380's highest cruise level.
const MAX_CRUISE_FL: f64 = 430.;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum PointKind {
    Airport,
    Ndb,
    Vor,
    Fix,
    LatLong,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RoutePoint {
    pub kind: PointKind,
    pub ident: String,
    /// The airway flown to this point, `None` when direct.
    pub airway: Option<String>,
    /// Feet, 0 when the plan sets none.
    pub altitude: f64,
    pub lat: f64,
    pub long: f64,
}

impl RoutePoint {
    fn position(&self) -> Coordinates {
        Coordinates::new(self.lat, self.long)
    }
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct XplanePlan {
    pub cycle: Option<String>,
    pub origin: String,
    pub destination: String,
    /// Runways as `05L`, without the file's `RW`.
    pub departure_runway: Option<String>,
    pub sid: Option<String>,
    pub sid_transition: Option<String>,
    pub destination_runway: Option<String>,
    pub star: Option<String>,
    pub star_transition: Option<String>,
    pub approach: Option<String>,
    pub approach_transition: Option<String>,
    /// The points between the two airports.
    pub route: Vec<RoutePoint>,
}

/// `RW5L` and `RW05L` are both runway 05L.
fn runway(text: &str) -> String {
    let r = text.strip_prefix("RW").unwrap_or(text);
    if r.bytes().take_while(u8::is_ascii_digit).count() == 1 {
        format!("0{r}")
    } else {
        r.to_string()
    }
}

fn point(words: &[&str], has_via: bool) -> Option<RoutePoint> {
    let kind = match *words.first()? {
        "1" => PointKind::Airport,
        "2" => PointKind::Ndb,
        "3" => PointKind::Vor,
        "11" => PointKind::Fix,
        "28" => PointKind::LatLong,
        _ => return None,
    };
    let at = if has_via { 4 } else { 3 };
    let altitude = words.get(at - 1)?.parse().ok().filter(|a: &f64| a.is_finite()).unwrap_or(0.);
    let lat: f64 = words.get(at)?.parse().ok()?;
    let long: f64 = words.get(at + 1)?.parse().ok()?;
    if !(-90. ..=90.).contains(&lat) || !(-180. ..=180.).contains(&long) {
        return None;
    }
    let airway = if has_via { words.get(2).filter(|v| !matches!(**v, "DRCT" | "DIRECT" | "ADEP" | "DEP" | "ADES" | "DES")).map(|v| v.to_string()) } else { None };
    Some(RoutePoint { kind, ident: words.get(1)?.to_string(), airway, altitude, lat, long })
}

impl XplanePlan {
    pub fn parse(text: &str) -> Result<XplanePlan, String> {
        let mut lines = text.trim_start_matches('\u{feff}').lines().map(str::trim).enumerate().filter(|(_, l)| !l.is_empty());
        if !lines.next().is_some_and(|(_, l)| l == "I" || l == "A") {
            return Err("not an X-Plane flight plan".into());
        }
        let version = lines.next().and_then(|(_, l)| l.split_whitespace().next()).unwrap_or_default();
        let has_via = match version {
            "1100" => true,
            "3" => false,
            v => return Err(format!("unsupported .fms version '{v}'")),
        };
        let mut plan = XplanePlan::default();
        let mut points = Vec::new();
        for (n, line) in lines {
            let words: Vec<&str> = line.split_whitespace().collect();
            if words[0].starts_with(|c: char| c.is_ascii_digit()) {
                // Version 3 heads its points with two bare counts.
                if words.len() == 1 && !has_via {
                    continue;
                }
                points.push(point(&words, has_via).ok_or_else(|| format!("line {} is not a waypoint: {line}", n + 1))?);
                continue;
            }
            let Some(value) = words.get(1).map(|v| v.to_string()) else { continue };
            match words[0] {
                "CYCLE" => plan.cycle = Some(value),
                "ADEP" => plan.origin = value,
                "ADES" => plan.destination = value,
                "DEP" | "DES" => return Err(format!("the plan must start and end at an airport, not at {value}")),
                "DEPRWY" => plan.departure_runway = Some(runway(&value)),
                "SID" => plan.sid = Some(value),
                "SIDTRANS" => plan.sid_transition = Some(value),
                "DESRWY" => plan.destination_runway = Some(runway(&value)),
                "STAR" => plan.star = Some(value),
                "STARTRANS" => plan.star_transition = Some(value),
                "APP" => plan.approach = Some(value),
                "APPTRANS" => plan.approach_transition = Some(value),
                _ => {}
            }
        }
        if !has_via {
            let ident = |p: Option<&RoutePoint>| p.filter(|p| p.kind == PointKind::Airport).map(|p| p.ident.clone()).unwrap_or_default();
            plan.origin = ident(points.first());
            plan.destination = if points.len() > 1 { ident(points.last()) } else { String::new() };
        }
        if plan.origin.is_empty() || plan.destination.is_empty() {
            return Err("the plan has no departure or destination airport".into());
        }
        // The airports are listed among the points too.
        if points.first().is_some_and(|p| p.kind == PointKind::Airport && p.ident == plan.origin) {
            points.remove(0);
        }
        if points.last().is_some_and(|p| p.kind == PointKind::Airport && p.ident == plan.destination) {
            points.pop();
        }
        plan.route = points;
        Ok(plan)
    }

    /// The highest altitude between the airports, `None` when the plan has no usable one.
    pub fn cruise_flight_level(&self) -> Option<f64> {
        let fl = (self.route.iter().map(|p| p.altitude).fold(0., f64::max) / 100.).round();
        (fl > 0. && fl <= MAX_CRUISE_FL).then_some(fl)
    }
}

/// The database's fix for a point, if it has one near the file's position.
fn resolve(db: &dyn NavDatabase, p: &RoutePoint) -> Option<Fix> {
    if matches!(p.kind, PointKind::LatLong | PointKind::Airport) {
        return None;
    }
    let fixes = db.search_fix(&p.ident);
    if fixes.is_empty() {
        return None;
    }
    let fix = pick_fix(&fixes, &p.position());
    (fix.location.coordinates().distance_to(&p.position()) <= MAX_FIX_OFFSET_NM).then_some(fix)
}

/// Whether the database's airway joins the two fixes, so that the route can follow it.
fn airway_joins(db: &dyn NavDatabase, airway: &str, from: &Fix, first: &RoutePoint, to: &Fix) -> bool {
    let airways = db.search_airway(airway, from);
    if airways.is_empty() {
        return false;
    }
    let on = |f: &Fix, x: &Fix| x.ident == f.ident && x.icao_code == f.icao_code;
    let picked = pick_airway(&airways, &first.position());
    picked.fixes.iter().any(|x| on(from, x)) && picked.fixes.iter().any(|x| on(to, x))
}

fn push_point(db: &dyn NavDatabase, p: &RoutePoint, out: &mut Vec<RouteChunk>, skipped: &mut Vec<String>) {
    match p.kind {
        PointKind::LatLong | PointKind::Airport => out.push(RouteChunk::LatLong { lat: p.lat, long: p.long }),
        _ if resolve(db, p).is_some() => out.push(RouteChunk::Waypoint { ident: p.ident.clone(), hint: p.position() }),
        _ => {
            skipped.push(format!("WAYPOINT {}", p.ident));
            out.push(RouteChunk::Missing);
        }
    }
}

fn chunks(db: &dyn NavDatabase, route: &[RoutePoint], skipped: &mut Vec<String>) -> Vec<RouteChunk> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < route.len() {
        let Some(airway) = &route[i].airway else {
            push_point(db, &route[i], &mut out, skipped);
            i += 1;
            continue;
        };
        let end = i + route[i..].iter().take_while(|p| p.airway.as_ref() == Some(airway)).count();
        let run = &route[i..end];
        let from = i.checked_sub(1).and_then(|b| resolve(db, &route[b]));
        let to = resolve(db, &run[run.len() - 1]);
        match (from, to) {
            (Some(from), Some(to)) if airway_joins(db, airway, &from, &run[0], &to) => {
                let last = &run[run.len() - 1];
                out.push(RouteChunk::Airway { ident: airway.clone(), hint: run[0].position() });
                out.push(RouteChunk::AirwayTermination { ident: last.ident.clone(), hint: last.position() });
            }
            // The first point of a plan with a SID joins its airway inside the SID.
            (from, _) => {
                if i > 0 && from.is_some() {
                    skipped.push(format!("AIRWAY {airway}"));
                }
                for p in run {
                    push_point(db, p, &mut out, skipped);
                }
            }
        }
        i = end;
    }
    out
}

fn procedure_id(list: &[Procedure], ident: &str) -> Option<String> {
    list.iter().find(|p| p.ident == ident).map(|p| p.database_id.clone())
}

fn transition_id(list: &[Transition], ident: &str) -> Option<String> {
    list.iter().find(|t| t.ident == ident).map(|t| t.database_id.clone())
}

/// An approach by its ARINC ident (`I04LZ`). The database keeps one letter for each kind of
/// approach, so an RNP `H04R` is its `R04R`.
fn approach_id(list: &[Procedure], ident: &str) -> Option<String> {
    procedure_id(list, ident).or_else(|| {
        let kind = match ident.chars().next()? {
            'G' => 'I',
            'S' => 'D',
            'H' | 'F' => 'R',
            _ => return None,
        };
        procedure_id(list, &format!("{kind}{}", &ident[1..]))
    })
}

/// Selects one runway or procedure, or notes that it was skipped.
fn select(fms: &mut Fms, db: &dyn NavDatabase, what: &str, ident: &str, command: Option<Command>, skipped: &mut Vec<String>) -> bool {
    let done = command.is_some_and(|c| fms.execute(db, c).is_ok());
    if !done {
        skipped.push(format!("{what} {ident}"));
    }
    done
}

/// Closes the discontinuity between two parts of the plan. The file's route runs on from the SID
/// and into the STAR, so the gap that selecting a procedure leaves there is not part of it.
/// A gap after a leg that ends in vectors stays.
fn join(fms: &mut Fms, db: &dyn NavDatabase, from: SegmentClass, to: SegmentClass) -> FmsResult<()> {
    let up = PlanRef::Uplink;
    let gap = fms.plan(up).and_then(|p| {
        let fix_in = |i: usize, class: SegmentClass| {
            p.leg_at(i).is_some_and(|l| l.is_xf()) && p.segment_position(i).is_some_and(|(s, _)| p.segments[s].kind.class() == class)
        };
        (1..p.leg_count()).find(|&i| p.element_at(i).is_some_and(|e| e.is_disco()) && fix_in(i - 1, from) && fix_in(i + 1, to))
    });
    match gap {
        Some(index) => fms.execute(db, Command::DeleteElementAt { index, insert_discontinuity: false, plan: up }),
        None => Ok(()),
    }
}

/// Puts the plan in the uplink slot, ready for INSERT*. Returns what the navigation database
/// did not have, one short line each.
pub fn uplink_xplane_plan(fms: &mut Fms, db: &dyn NavDatabase, file: &XplanePlan) -> FmsResult<Vec<String>> {
    let up = PlanRef::Uplink;
    for icao in [&file.origin, &file.destination] {
        if db.airport(icao).is_none() {
            return Err(FmsError(format!("airport {icao} is not in the navigation database")));
        }
    }
    fms.execute(db, Command::NewCityPair { from: file.origin.clone(), to: file.destination.clone(), alternate: None, plan: up })?;
    fms.plan_mut(up)?.performance.cruise_flight_level = file.cruise_flight_level();

    let mut skipped = Vec::new();
    let (mut sid_loaded, mut star_loaded) = (false, false);
    let route = chunks(db, &file.route, &mut skipped);
    insert_route(fms, db, route, &mut Vec::new())?;

    fn plan(fms: &Fms) -> Option<&FlightPlan> {
        fms.plan(PlanRef::Uplink)
    }
    if let Some(r) = &file.departure_runway {
        let command = Command::SetOriginRunway { runway: format!("{}{r}", file.origin), plan: up, alternate: false };
        select(fms, db, "DEP RWY", r, Some(command), &mut skipped);
    }
    if let Some(sid) = &file.sid {
        let id = plan(fms).and_then(|p| procedure_id(&p.available_departures, sid));
        let set = select(fms, db, "SID", sid, id.map(|id| Command::SetDeparture { id: Some(id), plan: up, alternate: false }), &mut skipped);
        sid_loaded = set;
        if let (true, Some(t)) = (set, &file.sid_transition) {
            let id = plan(fms).and_then(|p| p.departure.get()).and_then(|d| transition_id(&d.enroute_transitions, t));
            sid_loaded = select(fms, db, "SID TRANS", t, id.map(|id| Command::SetDepartureEnrouteTransition { id: Some(id), plan: up, alternate: false }), &mut skipped);
        }
    }

    // The approach sets the runway and clears the STAR, so it goes in before the STAR.
    let approach_set = file.approach.as_ref().is_some_and(|a| {
        let id = plan(fms).and_then(|p| approach_id(&p.available_approaches, a));
        select(fms, db, "APPR", a, id.map(|id| Command::SetApproach { id: Some(id), plan: up, alternate: false }), &mut skipped)
    });
    if let (false, Some(r)) = (approach_set, &file.destination_runway) {
        let command = Command::SetDestinationRunway { runway: format!("{}{r}", file.destination), plan: up, alternate: false };
        select(fms, db, "ARR RWY", r, Some(command), &mut skipped);
    }
    if let Some(star) = &file.star {
        let id = plan(fms).and_then(|p| procedure_id(&p.available_arrivals, star));
        let set = select(fms, db, "STAR", star, id.map(|id| Command::SetArrival { id: Some(id), plan: up, alternate: false }), &mut skipped);
        star_loaded = set;
        if let (true, Some(t)) = (set, &file.star_transition) {
            let id = plan(fms).and_then(|p| p.arrival.get()).and_then(|a| transition_id(&a.enroute_transitions, t));
            star_loaded = select(fms, db, "STAR TRANS", t, id.map(|id| Command::SetArrivalEnrouteTransition { id: Some(id), plan: up, alternate: false }), &mut skipped);
        }
    }
    if let (true, Some(t)) = (approach_set, &file.approach_transition) {
        let id = plan(fms).and_then(|p| p.approach.as_ref()).and_then(|a| transition_id(&a.enroute_transitions, t));
        select(fms, db, "VIA", t, id.map(|id| Command::SetApproachVia { id: Some(id), plan: up, alternate: false }), &mut skipped);
    }

    // Only where everything around the gap is as the file has it.
    let known = |p: Option<&RoutePoint>| p.is_some_and(|p| matches!(p.kind, PointKind::LatLong | PointKind::Airport) || resolve(db, p).is_some());
    if sid_loaded && known(file.route.first()) {
        join(fms, db, SegmentClass::Departure, SegmentClass::Enroute)?;
    }
    if star_loaded && known(file.route.last()) {
        join(fms, db, SegmentClass::Enroute, SegmentClass::Arrival)?;
    }
    let events = fms.sync_perf();
    fms.perf_events.extend(events);
    Ok(skipped)
}
