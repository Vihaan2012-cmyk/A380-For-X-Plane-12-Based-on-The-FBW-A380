//! The EFB's Performance page and the FMS: what FROM MFD reads from the active plan, and the
//! entries SEND TO MFD makes. Entries are checked here as the MFD's own fields check them, so
//! the EFB can say what was refused; all of them go or none does.

use fms::navdb::{Fix, Runway};
use fms::plan::FlightPlan;
use fms_data::{Command, Entry, EntryContext, PerformanceData, TakeoffAntiIce, TakeoffPacks, TakeoffPowerSetting};

use crate::command::HostCommand;
use crate::core::Snapshot;
use crate::FlightPhase;

const ACTIVE: usize = 0;
const TEMPORARY: usize = 1;
const HPA_PER_INHG: f64 = 33.8639;
const NO_PLAN: &str = "The MFD has no flight plan yet";

/// Airports are ICAO codes, runways are idents without the airport (`22R`).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct TakeoffInputs {
    pub airport: String,
    pub runway: Option<String>,
    pub shift_m: Option<f64>,
    pub weight_kg: Option<f64>,
    pub cg_percent: Option<f64>,
    pub packs: Option<TakeoffPacks>,
    pub anti_ice: Option<TakeoffAntiIce>,
}

/// The wind direction is magnetic, as on the PERF page.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct LandingInputs {
    pub airport: String,
    pub runway: Option<String>,
    pub weight_kg: Option<f64>,
    pub cg_percent: Option<f64>,
    pub wind_direction: Option<f64>,
    pub wind_speed_kt: Option<f64>,
    pub temperature_c: Option<f64>,
    pub qnh_hpa: Option<f64>,
    pub conf3: bool,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TakeoffResult {
    pub airport: String,
    pub runway: String,
    pub v1: f64,
    pub vr: f64,
    pub v2: f64,
    pub flaps: u8,
    /// `None` is TOGA.
    pub flex_c: Option<f64>,
    pub cg_percent: f64,
    pub packs: TakeoffPacks,
    pub anti_ice: TakeoffAntiIce,
}

#[derive(Clone, Debug, PartialEq)]
pub struct LandingResult {
    pub airport: String,
    pub runway: String,
    /// Direction and speed. Weather that is not known is `None` and leaves the FMS's own alone.
    pub wind: Option<(f64, f64)>,
    pub temperature_c: Option<f64>,
    pub qnh_hpa: Option<f64>,
    pub conf3: bool,
    pub vapp: f64,
}

/// The active plan. A temporary one replaces it, performance data included, once it is inserted.
fn active(s: &Snapshot) -> Result<&FlightPlan, String> {
    let plan = |i: usize| s.plans.get(i).and_then(Option::as_ref);
    if plan(TEMPORARY).is_some() {
        return Err("Insert or erase the temporary flight plan on the MFD first".into());
    }
    plan(ACTIVE).ok_or_else(|| NO_PLAN.into())
}

fn runway_id(airport: &str, r: Option<&Runway>) -> Option<String> {
    r.map(|r| r.ident().strip_prefix(airport).unwrap_or(r.ident()).trim().to_string())
}

fn positive(v: Option<f64>) -> Option<f64> {
    v.filter(|v| v.is_finite() && *v > 0.)
}

/// ZFW + block - taxi, or the gross weight less the taxi fuel when those are not entered.
fn takeoff_weight_kg(s: &Snapshot, pd: &PerformanceData) -> Option<f64> {
    let taxi = pd.taxi_fuel() * 1000.;
    positive(pd.zero_fuel_weight)
        .zip(positive(pd.block_fuel))
        .map(|(zfw, block)| (zfw + block) * 1000. - taxi)
        .or_else(|| positive(s.perf_live.gross_weight_kg).map(|gw| gw - taxi))
}

fn qnh_is_inhg(q: f64) -> bool {
    q < 100.
}

pub fn takeoff_inputs(s: &Snapshot) -> Result<TakeoffInputs, String> {
    let plan = active(s)?;
    let airport = plan.origin_airport.as_ref().ok_or(NO_PLAN)?.ident.clone();
    let pd = s.perf.get(&ACTIVE).cloned().unwrap_or_default();
    Ok(TakeoffInputs {
        runway: runway_id(&airport, plan.origin_runway.as_ref()),
        airport,
        shift_m: positive(pd.takeoff_shift),
        weight_kg: takeoff_weight_kg(s, &pd),
        cg_percent: positive(s.perf_live.cg_percent),
        packs: pd.takeoff_packs,
        anti_ice: pd.takeoff_anti_ice,
    })
}

pub fn landing_inputs(s: &Snapshot) -> Result<LandingInputs, String> {
    let plan = active(s)?;
    let airport = plan.destination_airport.as_ref().ok_or(NO_PLAN)?.ident.clone();
    let pd = s.perf.get(&ACTIVE).cloned().unwrap_or_default();
    // Before engine start the FMS has no landing weight of its own.
    let planned = || takeoff_weight_kg(s, &pd).zip(positive(s.perf_live.trip_fuel_kg)).map(|(tow, trip)| tow - trip);
    Ok(LandingInputs {
        runway: runway_id(&airport, plan.destination_runway.as_ref()),
        airport,
        weight_kg: positive(s.perf_live.landing_weight_kg).or_else(planned),
        cg_percent: positive(s.perf_live.cg_percent),
        wind_direction: pd.approach_wind_direction,
        wind_speed_kt: pd.approach_wind_magnitude,
        temperature_c: pd.approach_temperature,
        // A tenth keeps an inHg entry's hundredths.
        qnh_hpa: pd.approach_qnh.map(|q| if qnh_is_inhg(q) { (q * HPA_PER_INHG * 10.).round() / 10. } else { q }),
        conf3: pd.approach_flaps_three_selected,
    })
}

/// The result is for the runway the FMS has, or nothing is sent.
fn same_runway(what: &str, airport: &str, runway: &str, fms_airport: Option<&Fix>, fms_runway: Option<&Runway>) -> Result<(), String> {
    let fms_airport = fms_airport.ok_or(NO_PLAN)?.ident.as_str();
    let Some(fms_runway) = runway_id(fms_airport, fms_runway) else {
        return Err(format!("Not sent: select the {what} runway on the MFD first"));
    };
    if (fms_airport, fms_runway.as_str()) != (airport, runway) {
        return Err(format!("Not sent: the MFD has {fms_airport} {fms_runway}, this result is for {airport} {runway}"));
    }
    Ok(())
}

/// The entries that change something. One that changes nothing could still raise CHECK T.O. DATA.
fn commands(s: &Snapshot, plan: &FlightPlan, entries: Vec<(&str, Entry)>) -> Result<Vec<HostCommand>, String> {
    let ctx = EntryContext { active_or_copy: true, active: true, has_destination: plan.destination_airport.is_some(), ..Default::default() };
    let mut pd = s.perf.get(&ACTIVE).cloned().unwrap_or_default();
    let mut out = Vec::new();
    for (name, entry) in entries {
        let before = pd.clone();
        fms_data::apply(&mut pd, &ctx, entry.clone()).map_err(|_| format!("Not sent: {name} is outside the MFD's limits"))?;
        if pd != before {
            out.push(HostCommand::Perf(Command::Enter { plan: ACTIVE, entry }));
        }
    }
    Ok(out)
}

pub fn send_takeoff(s: &Snapshot, r: &TakeoffResult) -> Result<Vec<HostCommand>, String> {
    let plan = active(s)?;
    if s.phase >= FlightPhase::Takeoff as u8 {
        return Err("Not sent: the MFD takes takeoff data only before takeoff".into());
    }
    same_runway("takeoff", &r.airport, &r.runway, plan.origin_airport.as_ref(), plan.origin_runway.as_ref())?;
    let mut entries = vec![
        ("V1", Entry::V1(Some(r.v1))),
        ("VR", Entry::Vr(Some(r.vr))),
        ("V2", Entry::V2(Some(r.v2))),
        ("flaps", Entry::TakeoffFlaps(Some(r.flaps))),
        ("CG", Entry::ThsFor(Some((r.cg_percent * 10.).round() / 10.))),
        ("packs", Entry::TakeoffPacks(r.packs)),
        ("anti-ice", Entry::TakeoffAntiIce(r.anti_ice)),
        ("thrust", Entry::TakeoffPowerSetting(if r.flex_c.is_some() { TakeoffPowerSetting::Flex } else { TakeoffPowerSetting::Toga })),
    ];
    if r.flex_c.is_some() {
        entries.push(("FLEX", Entry::FlexTemperature(r.flex_c)));
    }
    commands(s, plan, entries)
}

pub fn send_landing(s: &Snapshot, r: &LandingResult) -> Result<Vec<HostCommand>, String> {
    let plan = active(s)?;
    same_runway("landing", &r.airport, &r.runway, plan.destination_airport.as_ref(), plan.destination_runway.as_ref())?;
    let inhg = s.perf.get(&ACTIVE).and_then(|p| p.approach_qnh).is_some_and(qnh_is_inhg);
    let mut entries = Vec::new();
    if let Some((direction, speed)) = r.wind {
        entries.push(("wind direction", Entry::ApproachWindDirection(Some(direction.round().rem_euclid(360.)))));
        entries.push(("wind speed", Entry::ApproachWindMagnitude(Some(speed.round()))));
    }
    if let Some(t) = r.temperature_c {
        entries.push(("OAT", Entry::ApproachTemperature(Some(t.round()))));
    }
    if let Some(q) = r.qnh_hpa {
        entries.push(("QNH", Entry::ApproachQnh(Some(if inhg { (q / HPA_PER_INHG * 100.).round() / 100. } else { q.round() }))));
    }
    entries.push(("flaps", Entry::ApproachFlapsThree(r.conf3)));
    entries.push(("VAPP", Entry::Vapp(Some(r.vapp))));
    commands(s, plan, entries)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{command::Envelope, FmsCore};
    use fms::navdb::MemoryNavDb;
    use fms::service::{Command as Plan, PlanRef};

    struct Fms {
        core: FmsCore,
        db: MemoryNavDb,
    }

    impl Fms {
        /// EGLL 09L to KJFK 04R with weights entered.
        fn new() -> Fms {
            let db = MemoryNavDb::from_fixture_json(include_str!("../../fms/tests/fixtures/navdb.json")).unwrap();
            let mut f = Fms { core: FmsCore::new(), db };
            f.plan(Plan::NewCityPair { from: "EGLL".into(), to: "KJFK".into(), alternate: None, plan: PlanRef::Active });
            f.plan(Plan::SetOriginRunway { runway: "EGLL09L".into(), plan: PlanRef::Active, alternate: false });
            f.plan(Plan::SetDestinationRunway { runway: "KJFK04R".into(), plan: PlanRef::Active, alternate: false });
            f.plan(Plan::TemporaryInsert);
            f.enter(Entry::ZeroFuelWeightKg(Some(350_000.)));
            f.enter(Entry::BlockFuelKg(Some(100_000.)));
            f
        }
        fn send(&mut self, command: HostCommand) {
            self.core.command(&self.db, Envelope { id: 1, command });
        }
        fn plan(&mut self, c: Plan) {
            self.send(HostCommand::Plan(c));
        }
        fn enter(&mut self, entry: Entry) {
            self.send(HostCommand::Perf(Command::Enter { plan: ACTIVE, entry }));
        }
        fn snapshot(&self) -> Snapshot {
            self.core.snapshot()
        }
        fn pd(&self) -> PerformanceData {
            self.snapshot().perf[&ACTIVE].clone()
        }
    }

    fn takeoff() -> TakeoffResult {
        TakeoffResult {
            airport: "EGLL".into(),
            runway: "09L".into(),
            v1: 140.,
            vr: 146.,
            v2: 152.,
            flaps: 2,
            flex_c: Some(48.),
            cg_percent: 35.27,
            packs: TakeoffPacks::On,
            anti_ice: TakeoffAntiIce::EngOnly,
        }
    }

    fn landing() -> LandingResult {
        LandingResult { airport: "KJFK".into(), runway: "04R".into(), wind: Some((360., 12.)), temperature_c: Some(-4.), qnh_hpa: Some(1013.2), conf3: true, vapp: 141. }
    }

    #[test]
    fn takeoff_reads_the_plan_and_takes_the_result() {
        let mut f = Fms::new();
        f.enter(Entry::TakeoffShift(Some(300.)));
        let i = takeoff_inputs(&f.snapshot()).unwrap();
        assert_eq!((i.airport.as_str(), i.runway.as_deref(), i.shift_m), ("EGLL", Some("09L"), Some(300.)));
        assert_eq!(i.weight_kg, Some(448_500.), "ZFW + block - 1.5 t taxi");
        assert_eq!((i.packs, i.anti_ice), (Some(TakeoffPacks::On), Some(TakeoffAntiIce::Off)));

        let sent = send_takeoff(&f.snapshot(), &takeoff()).unwrap();
        assert!(!sent.iter().any(|c| matches!(c, HostCommand::Perf(Command::Enter { entry: Entry::TakeoffPacks(_), .. }))), "unchanged packs are not entered again");
        sent.into_iter().for_each(|c| f.send(c));
        let pd = f.pd();
        assert_eq!((pd.v1, pd.vr, pd.v2), (Some(140.), Some(146.), Some(152.)));
        assert_eq!((pd.takeoff_flaps, pd.takeoff_ths_for, pd.takeoff_anti_ice), (Some(2), Some(35.3), Some(TakeoffAntiIce::EngOnly)));
        assert_eq!(pd.airliner_flex_lvar(), 48.);
        assert!(send_takeoff(&f.snapshot(), &takeoff()).unwrap().is_empty(), "nothing left to change");

        let toga = TakeoffResult { flex_c: None, ..takeoff() };
        send_takeoff(&f.snapshot(), &toga).unwrap().into_iter().for_each(|c| f.send(c));
        assert_eq!(f.pd().airliner_flex_lvar(), 0.);
    }

    #[test]
    fn landing_reads_the_plan_and_takes_the_result() {
        let mut f = Fms::new();
        let mut s = f.snapshot();
        assert_eq!(landing_inputs(&s).unwrap().weight_kg, None);
        s.perf_live.trip_fuel_kg = Some(80_000.);
        assert_eq!(landing_inputs(&s).unwrap().weight_kg, Some(368_500.));
        s.perf_live.landing_weight_kg = Some(371_000.);
        assert_eq!(landing_inputs(&s).unwrap().weight_kg, Some(371_000.));

        send_landing(&f.snapshot(), &landing()).unwrap().into_iter().for_each(|c| f.send(c));
        let i = landing_inputs(&f.snapshot()).unwrap();
        assert_eq!((i.airport.as_str(), i.runway.as_deref()), ("KJFK", Some("04R")));
        assert_eq!((i.wind_direction, i.wind_speed_kt, i.temperature_c), (Some(0.), Some(12.), Some(-4.)));
        assert_eq!((i.qnh_hpa, i.conf3, f.pd().pilot_vapp), (Some(1013.), true, Some(141.)));
    }

    #[test]
    fn unknown_weather_is_left_alone() {
        let mut f = Fms::new();
        f.enter(Entry::ApproachQnh(Some(1021.)));
        let r = LandingResult { wind: None, temperature_c: None, qnh_hpa: None, ..landing() };
        send_landing(&f.snapshot(), &r).unwrap().into_iter().for_each(|c| f.send(c));
        let pd = f.pd();
        assert_eq!((pd.approach_wind_direction, pd.approach_wind_magnitude, pd.approach_temperature, pd.approach_qnh), (None, None, None, Some(1021.)));
        assert_eq!(pd.pilot_vapp, Some(141.));
    }

    #[test]
    fn an_inhg_qnh_comes_back_as_entered() {
        let mut f = Fms::new();
        for hundredths in 2800..=3100 {
            let q = f64::from(hundredths) / 100.;
            f.enter(Entry::ApproachQnh(Some(q)));
            let hpa = landing_inputs(&f.snapshot()).unwrap().qnh_hpa.unwrap();
            send_landing(&f.snapshot(), &LandingResult { qnh_hpa: Some(hpa), ..landing() }).unwrap().into_iter().for_each(|c| f.send(c));
            assert_eq!(f.pd().approach_qnh, Some(q));
        }
    }

    #[test]
    fn a_result_for_another_runway_or_out_of_limits_sends_nothing() {
        let mut f = Fms::new();
        let e = send_takeoff(&f.snapshot(), &TakeoffResult { runway: "27R".into(), ..takeoff() }).unwrap_err();
        assert!(e.contains("EGLL 09L") && e.contains("EGLL 27R"), "{e}");
        assert!(send_landing(&f.snapshot(), &LandingResult { airport: "KEWR".into(), ..landing() }).is_err());
        assert_eq!(send_landing(&f.snapshot(), &LandingResult { qnh_hpa: Some(10130.), ..landing() }).unwrap_err(), "Not sent: QNH is outside the MFD's limits");
        let mut flying = f.snapshot();
        flying.phase = FlightPhase::Takeoff as u8;
        assert!(send_takeoff(&flying, &takeoff()).is_err());
        assert!(send_landing(&flying, &landing()).is_ok());
        f.plan(Plan::SetOriginRunway { runway: "EGLL27R".into(), plan: PlanRef::Active, alternate: false });
        assert!(takeoff_inputs(&f.snapshot()).unwrap_err().contains("temporary"));
        assert!(send_landing(&f.snapshot(), &landing()).unwrap_err().contains("temporary"));
    }

    #[test]
    fn an_empty_fms_says_so() {
        let core = FmsCore::new();
        assert_eq!(takeoff_inputs(&core.snapshot()).unwrap_err(), NO_PLAN);
        assert_eq!(landing_inputs(&core.snapshot()).unwrap_err(), NO_PLAN);
    }
}
