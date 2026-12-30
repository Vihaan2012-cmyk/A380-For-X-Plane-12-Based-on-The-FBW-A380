//! Lines in `Log.txt` for diagnosing a flight afterwards: what the crew did, what disconnected, the take-off, the landing
//! and the rollout. Written on change or in short windows only, so a flight of several hours adds well under a megabyte.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::Instant;

use systems::simulation::{SimulatorReaderWriter, VariableIdentifier, VariableRegistry};

use crate::afs_events::EventInputs;
use crate::xp::{DataRef, Xplm};
use crate::Vars;

/// X-Plane's UTC, in tenths of a second.
static ZULU: AtomicU64 = AtomicU64::new(0);

/// Logs with the simulator's UTC, so that lines from different places can be put side by side.
pub fn say(message: &str) {
    let z = ZULU.load(Ordering::Relaxed);
    crate::log(&format!("{message} | {:02}:{:02}:{:02}.{}Z", z / 36_000, z / 600 % 60, z / 10 % 60, z % 10));
}

/// The installation folder without the account's name.
pub fn without_user(path: &str) -> String {
    for home in ["/home/", "/Users/", "\\Users\\"] {
        if let Some((before, after)) = path.split_once(home) {
            let rest = after.find(['/', '\\']).map_or("", |i| &after[i..]);
            return format!("{before}{home}...{rest}");
        }
    }
    path.to_owned()
}

/// One tick's values.
#[derive(Clone, Copy, Debug, Default)]
struct Frame {
    phase: f64,
    ap: [bool; 2],
    athr: f64,
    tla: [f64; 4],
    stick: [f64; 2],
    /// Selected altitude, speed (-1 managed), heading (-1 managed), vertical speed, flight path angle; altimeter setting,
    /// inHg (0 in STD).
    fcu: [f64; 6],
    gear_handle: f64,
    speedbrake: f64,
    spoilers_armed: f64,
    autobrake: [f64; 2],
    parking_brake: f64,
    flaps: f64,
    /// Spoiler 4 left and right.
    spoilers: [f64; 2],
    reversers: [f64; 2],
    /// Tyre deflection, m: nose, wing left, wing right, body left, body right.
    tyres: [f32; 5],
    height_ft: f64,
    altitude_ft: f64,
    vs: f64,
    pitch: f64,
    pitch_rate: f64,
    bank: f64,
    heading: f64,
    track: f64,
    g: f64,
    ias: f64,
    ground_speed: f64,
    target: f64,
    elevator: f64,
    trim: f64,
    n1: [f64; 4],
    fma: [f64; 2],
    weight_t: f64,
    cg: f64,
    fuel_t: f64,
    speeds: [f64; 3],
    /// Localizer received, its deviation, glide slope received, its deviation, degrees; frequency, 10 kHz.
    ils: [f64; 5],
    wind: [f64; 2],
    sat: f64,
    position: [f64; 2],
    paused: bool,
    sim_rate: f64,
    gpws: bool,
}

impl Frame {
    fn main_gear_down(&self) -> bool {
        self.tyres[1..].iter().any(|d| *d > 0.005)
    }

    fn state(&self) -> String {
        format!(
            "weight {:.1} t, CG {:.1} %, fuel {:.1} t, flaps {:.0}, trim {:.2} | wind {:.0}/{:.0} kt, {:.0} C, {} | at {:.4} {:.4}",
            self.weight_t, self.cg, self.fuel_t, self.flaps, self.trim, self.wind[0], self.wind[1], self.sat, altimeter(self.fcu[5]), self.position[0], self.position[1]
        )
    }

    fn motion(&self) -> String {
        format!(
            "{:.1} ft, VS {:.0}, pitch {:.2} rate {:.2}, bank {:.1}, G {:.2} | IAS {:.1} target {:.0} GS {:.0} | elev {:.1} trim {:.2} | TLA {:.0}/{:.0}/{:.0}/{:.0} N1 {:.0}/{:.0}/{:.0}/{:.0} | fma {:.0}/{:.0} | spoilers {:.2}/{:.2} reversers {:.2}/{:.2} | tyres n {:.2} l {:.2}/{:.2} r {:.2}/{:.2} m",
            self.height_ft, self.vs, self.pitch, self.pitch_rate, self.bank, self.g, self.ias, self.target, self.ground_speed, self.elevator, self.trim,
            self.tla[0], self.tla[1], self.tla[2], self.tla[3], self.n1[0], self.n1[1], self.n1[2], self.n1[3], self.fma[0], self.fma[1],
            self.spoilers[0], self.spoilers[1], self.reversers[0], self.reversers[1],
            self.tyres[0], self.tyres[1], self.tyres[3], self.tyres[2], self.tyres[4]
        )
    }
}

fn altimeter(inhg: f64) -> String {
    if inhg == 0. { "STD".to_owned() } else { format!("{:.0} hPa/{inhg:.2}", inhg * 33.863_9) }
}

/// Values that are logged once they have stopped moving, so that a turned knob or moved lever gives one line.
#[derive(Default)]
struct Settled {
    shown: Option<Vec<f64>>,
    moving: Vec<f64>,
    still_s: f64,
}

impl Settled {
    fn step(&mut self, dt: f64, settle_s: f64, values: &[(&str, f64)]) -> Option<String> {
        let now: Vec<f64> = values.iter().map(|v| v.1).collect();
        if self.moving != now {
            self.moving = now;
            self.still_s = 0.;
            return None;
        }
        self.still_s += dt;
        if self.still_s < settle_s || self.shown.as_ref() == Some(&self.moving) {
            return None;
        }
        let before = self.shown.replace(self.moving.clone())?;
        let changed: Vec<String> = values.iter().zip(before).filter(|((_, v), b)| v != b).map(|((name, v), b)| format!("{name} {b} -> {v}")).collect();
        Some(changed.join(", "))
    }
}

struct Contact {
    /// The last tick in the air.
    before: Frame,
    peak_g: f64,
    age_s: f64,
}

/// Turns ticks into lines.
#[derive(Default)]
struct Recorder {
    clock: f64,
    last: Option<Frame>,
    /// The latest AP and A/THR buttons, and when.
    ap_button: Option<(&'static str, f64)>,
    athr_button: Option<(&'static str, f64)>,
    fcu: Settled,
    levers: Settled,
    /// Above 500 ft since the last stop, so a contact is a landing.
    flown: bool,
    airborne: bool,
    no_contact_s: f64,
    contact: Option<Contact>,
    contacts: u32,
    since_touchdown_s: f64,
    period_s: f64,
    state_s: f64,
}

impl Recorder {
    fn buttons(&mut self, events: &EventInputs) -> Option<String> {
        let (ap, afs) = (&events.autopilot, &events.afs);
        let mut pressed = Vec::new();
        for (on, name) in [(ap.ap_1_push, "AP1 button"), (ap.ap_2_push, "AP2 button"), (ap.ap_disconnect, "AP disconnect")] {
            if on {
                self.ap_button = Some((name, self.clock));
                pressed.push(name);
            }
        }
        for (on, name) in [(events.throttles.athr_push, "A/THR button"), (events.throttles.athr_disconnect, "A/THR disconnect")] {
            if on {
                self.athr_button = Some((name, self.clock));
                pressed.push(name);
            }
        }
        for (on, name) in [
            (afs.spd_knob.pushed, "SPD pushed"),
            (afs.spd_knob.pulled, "SPD pulled"),
            (afs.hdg_trk_knob.pushed, "HDG pushed"),
            (afs.hdg_trk_knob.pulled, "HDG pulled"),
            (afs.alt_knob.pushed, "ALT pushed"),
            (afs.alt_knob.pulled, "ALT pulled"),
            (afs.vs_fpa_knob.pushed, "V/S pushed"),
            (afs.vs_fpa_knob.pulled, "V/S pulled"),
            (afs.loc_button_pressed, "LOC button"),
            (afs.appr_button_pressed, "APPR button"),
            (afs.alt_button_pressed, "ALT button"),
        ] {
            if on != 0 {
                pressed.push(name);
            }
        }
        (!pressed.is_empty()).then(|| format!("crew: {}", pressed.join(", ")))
    }

    fn cause(&self, button: Option<(&'static str, f64)>) -> &'static str {
        button.filter(|b| self.clock - b.1 < 1.).map_or("no button", |b| b.0)
    }

    fn step(&mut self, f: &Frame, dt: f64) -> Vec<String> {
        let mut out = Vec::new();
        self.clock += dt;
        let last = self.last.replace(*f).unwrap_or(*f);
        if last.ap != f.ap {
            out.push(format!(
                "ap: AP1 {} AP2 {} ({}; sidestick {:.2}/{:.2}, bank {:.1}, pitch {:.1}, IAS {:.0}, {:.0} ft)",
                on_off(f.ap[0]), on_off(f.ap[1]), self.cause(self.ap_button), f.stick[0], f.stick[1], f.bank, f.pitch, f.ias, f.altitude_ft
            ));
        }
        if last.athr != f.athr {
            let status = |s: f64| ["off", "armed", "active"].get(s as usize).copied().unwrap_or("?");
            out.push(format!("athr: {} -> {} ({}; TLA {:.0?}, {:.0} ft)", status(last.athr), status(f.athr), self.cause(self.athr_button), f.tla, f.altitude_ft));
        }
        if last.gpws != f.gpws {
            out.push(format!("gpws: warning {} at {:.0} ft above ground, VS {:.0}, gear {:.0}, flaps {:.0}", on_off(f.gpws), f.height_ft, f.vs, f.gear_handle, f.flaps));
        }
        if last.paused != f.paused || last.sim_rate != f.sim_rate {
            out.push(format!("sim: {}, rate {:.0}x", if f.paused { "paused" } else { "running" }, f.sim_rate));
        }
        let tenth = |v: f64| (v * 10.).round() / 10.;
        let fcu = [
            ("ALT", f.fcu[0].round()),
            ("SPD", (f.fcu[1] * 100.).round() / 100.),
            ("HDG", f.fcu[2].round()),
            ("V/S", f.fcu[3].round()),
            ("FPA", tenth(f.fcu[4])),
            ("altimeter inHg (0 is STD)", (f.fcu[5] * 100.).round() / 100.),
        ];
        out.extend(self.fcu.step(dt, 2., &fcu).map(|c| format!("fcu: {c}")));
        let levers = [
            ("gear lever", f.gear_handle),
            ("speedbrake", tenth(f.speedbrake)),
            ("ground spoilers armed", f.spoilers_armed),
            ("autobrake mode", f.autobrake[0]),
            ("autobrake active", f.autobrake[1]),
            ("parking brake", f.parking_brake.round()),
            ("TLA 1", f.tla[0].round()),
            ("TLA 2", f.tla[1].round()),
            ("TLA 3", f.tla[2].round()),
            ("TLA 4", f.tla[3].round()),
            ("spoilers out", f64::from(f.spoilers[0].min(f.spoilers[1]) > 0.3)),
            ("reverser 2", (f.reversers[0] * 2.).round() / 2.),
            ("reverser 3", (f.reversers[1] * 2.).round() / 2.),
        ];
        out.extend(self.levers.step(dt, 0.5, &levers).map(|c| format!("levers: {c} ({:.0} kt, {:.0} ft above ground)", f.ias, f.height_ft)));
        self.runway(f, &last, dt, &mut out);

        // Where the aircraft was, in what weather and at what weight.
        self.state_s += dt;
        let period = match f.phase as i32 {
            2 | 4 | 5 => 60.,
            3 => 300.,
            _ => f64::INFINITY,
        };
        if self.state_s >= period {
            self.state_s = 0.;
            out.push(format!("state: {:.0} ft, {:.0} kt, heading {:.0}, track {:.0} | {}", f.altitude_ft, f.ias, f.heading, f.track, f.state()));
        }
        out
    }

    /// Take-off, approach, touchdowns and rollout.
    fn runway(&mut self, f: &Frame, last: &Frame, dt: f64, out: &mut Vec<String>) {
        self.period_s += dt;
        let down = f.main_gear_down();
        self.no_contact_s = if down { 0. } else { self.no_contact_s + dt };
        if !self.airborne && self.no_contact_s > 0.3 {
            self.airborne = true;
            if !self.flown && f.height_ft < 200. {
                out.push(format!("liftoff: IAS {:.0} GS {:.0}, pitch {:.1}, V1 {:.0} VR {:.0} V2 {:.0}, TLA {:.0?}, N1 {:.0?} | {}", f.ias, f.ground_speed, f.pitch, f.speeds[0], f.speeds[1], f.speeds[2], f.tla, f.n1, f.state()));
            }
        }
        if down && self.airborne {
            self.airborne = false;
            if self.flown {
                self.contacts += 1;
                if self.contacts == 1 {
                    self.since_touchdown_s = 0.;
                }
                self.contact = Some(Contact { before: *last, peak_g: f.g, age_s: 0. });
            }
        }
        if let Some(c) = &mut self.contact {
            c.peak_g = c.peak_g.max(f.g);
            c.age_s += dt;
            if c.age_s >= 0.4 {
                let b = &c.before;
                out.push(format!(
                    "touchdown: number {}, VS {:.0}, pitch {:.1} rate {:.2}, bank {:.1}, peak G {:.2}, IAS {:.0} GS {:.0}, heading {:.1} track {:.1}, localizer {:.3} deg, TLA {:.0?}, N1 {:.0?} | {}",
                    self.contacts, b.vs, b.pitch, b.pitch_rate, b.bank, c.peak_g, b.ias, b.ground_speed, b.heading, b.track, b.ils[1], b.tla, b.n1, b.state()
                ));
                self.contact = None;
            }
        }
        self.since_touchdown_s += dt;
        if f.height_ft > 500. {
            self.flown = true;
            self.contacts = 0;
        } else if !self.airborne && f.ground_speed < 30. {
            self.flown = false;
        }
        let landed = self.contacts > 0;
        let every = if self.flown && f.height_ft < 100. && f.phase >= 4. {
            Some(("landing", if landed && self.since_touchdown_s > 10. { 1. } else { 0.25 }))
        } else if !self.flown && f.phase == 1. && f.ground_speed > 20. {
            Some(("takeoff", 1.))
        } else if f.phase == 5. && f.height_ft < 2500. && !landed {
            Some(("ils", 5.))
        } else {
            None
        };
        let Some((kind, every)) = every.filter(|e| self.period_s >= e.1) else { return };
        // At most one line a tick: at a low frame rate the times slip instead of the lines piling up.
        self.period_s = if self.period_s > 2. * every { 0. } else { self.period_s - every };
        out.push(match kind {
            "ils" => format!(
                "ils: {:.2} MHz, localizer {} {:.3} deg, glide slope {} {:.3} deg | {:.0} ft above ground, VS {:.0}, pitch {:.1}, bank {:.1}, heading {:.1} track {:.1}, IAS {:.0} | wind {:.0}/{:.0} kt",
                f.ils[4] / 100., received(f.ils[0]), f.ils[1], received(f.ils[2]), f.ils[3], f.height_ft, f.vs, f.pitch, f.bank, f.heading, f.track, f.ias, f.wind[0], f.wind[1]
            ),
            _ => format!("{kind}: {}", f.motion()),
        });
    }
}

fn on_off(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

fn received(valid: f64) -> &'static str {
    if valid != 0. { "received" } else { "not received" }
}

const VARS: [&str; 45] = [
    "FMGC_FLIGHT_PHASE", "AUTOPILOT_1_ACTIVE", "AUTOPILOT_2_ACTIVE", "AUTOTHRUST_STATUS",
    "AUTOTHRUST_TLA:1", "AUTOTHRUST_TLA:2", "AUTOTHRUST_TLA:3", "AUTOTHRUST_TLA:4",
    "SIDESTICK_POSITION_X", "SIDESTICK_POSITION_Y",
    "PRIM_1_SELECTED_ALTITUDE", "AUTOPILOT_SPEED_SELECTED", "AUTOPILOT_HEADING_SELECTED", "AUTOPILOT_VS_SELECTED", "AUTOPILOT_FPA_SELECTED",
    "KOHLSMAN SETTING HG:1", "KOHLSMAN SETTING STD:1",
    "GEAR HANDLE POSITION", "SPOILERS_HANDLE_POSITION", "SPOILERS_ARMED", "AUTOBRAKES_ARMED_MODE", "AUTOBRAKES_ACTIVE", "PARK_BRAKE_LEVER_POS", "FLAPS_HANDLE_INDEX",
    "HYD_SPOILER_4_LEFT_DEFLECTION", "HYD_SPOILER_4_RIGHT_DEFLECTION", "REVERSER_2_POSITION", "REVERSER_3_POSITION",
    "PLANE ALTITUDE", "PRIM_1_PFD_SELECTED_SPEED", "LEFT_OUTBOARD_ELEV_GREEN_COMMANDED_POSITION", "HYD_FINAL_THS_DEFLECTION",
    "ENGINE_N1:1", "ENGINE_N1:2", "ENGINE_N1:3", "ENGINE_N1:4", "FMA_LATERAL_MODE", "FMA_VERTICAL_MODE",
    "AIRFRAME_GW_CG_PERCENT_MAC", "GPWS_Warning_Active",
    "NAV HAS LOCALIZER:3", "NAV RADIAL ERROR:3", "NAV HAS GLIDE SLOPE:3", "NAV GLIDE SLOPE ERROR:3", "AMBIENT TEMPERATURE",
];

const SPEEDS: [&str; 3] = ["AIRLINER_V1_SPEED", "AIRLINER_VR_SPEED", "AIRLINER_V2_SPEED"];

const DATAREFS: [&str; 15] = [
    "sim/flightmodel/position/y_agl",
    "sim/flightmodel/position/vh_ind_fpm",
    "sim/flightmodel/position/theta",
    "sim/flightmodel/position/Q",
    "sim/flightmodel/position/phi",
    "sim/flightmodel/position/psi",
    "sim/flightmodel/position/hpath",
    "sim/flightmodel/forces/g_nrml",
    "sim/flightmodel/position/indicated_airspeed",
    "sim/flightmodel/position/groundspeed",
    "sim/flightmodel/weight/m_total",
    "sim/flightmodel/weight/m_fuel_total",
    "sim/cockpit2/gauges/indicators/wind_heading_deg_mag",
    "sim/cockpit2/gauges/indicators/wind_speed_kts",
    "sim/time/zulu_time_sec",
];

struct Refs {
    vars: [VariableIdentifier; 45],
    speeds: [VariableIdentifier; 3],
    floats: [Option<DataRef>; 15],
    position: [Option<DataRef>; 2],
    tyres: Option<DataRef>,
    frequency: Option<DataRef>,
    paused: Option<DataRef>,
    sim_rate: Option<DataRef>,
}

impl Refs {
    fn new(vars: &mut Vars, xplm: &Xplm) -> Self {
        Self {
            vars: VARS.map(|n| vars.get(n.to_owned())),
            speeds: SPEEDS.map(|n| vars.get_unprefixed(n.to_owned())),
            floats: DATAREFS.map(|n| xplm.find(n)),
            position: ["sim/flightmodel/position/latitude", "sim/flightmodel/position/longitude"].map(|n| xplm.find(n)),
            tyres: xplm.find("sim/flightmodel2/gear/tire_vertical_deflection_mtr"),
            frequency: xplm.find("sim/cockpit2/radios/actuators/nav_frequency_hz"),
            paused: xplm.find("sim/time/paused"),
            sim_rate: xplm.find("sim/time/sim_speed"),
        }
    }

    fn read(&self, vars: &mut Vars, xplm: &Xplm) -> (Frame, f64) {
        let mut ids = self.vars.iter();
        let mut v = || ids.next().map_or(0., |id| vars.read(id));
        let word = |value: f64| f64::from(crate::prim::from_simvar(value).Data);
        let mut f = Frame { phase: v(), ap: [v() != 0., v() != 0.], athr: v(), ..Frame::default() };
        f.tla = [v(), v(), v(), v()];
        f.stick = [v(), v()];
        f.fcu = [word(v()), v(), v(), v(), v(), v()];
        if v() != 0. {
            f.fcu[5] = 0.;
        }
        (f.gear_handle, f.speedbrake, f.spoilers_armed) = (v(), v(), v());
        f.autobrake = [v(), v()];
        (f.parking_brake, f.flaps) = (v(), v());
        f.spoilers = [v(), v()];
        f.reversers = [v(), v()];
        (f.altitude_ft, f.target, f.elevator, f.trim) = (v(), word(v()), v(), v());
        f.n1 = [v(), v(), v(), v()];
        f.fma = [v(), v()];
        (f.cg, f.gpws) = (v(), v() != 0.);
        f.ils = [v(), v(), v(), v(), 0.];
        f.sat = v();
        f.speeds = self.speeds.map(|id| vars.read(&id));
        let x = self.floats.map(|d| d.map_or(0., |d| f64::from(xplm.get_f(d))));
        f.height_ft = x[0] * 3.280_84;
        [f.vs, f.pitch, f.pitch_rate, f.bank, f.heading, f.track, f.g, f.ias] = [x[1], x[2], x[3], x[4], x[5], x[6], x[7], x[8]];
        f.ground_speed = x[9] * 1.943_844;
        (f.weight_t, f.fuel_t) = (x[10] / 1000., x[11] / 1000.);
        f.wind = [x[12], x[13]];
        f.position = self.position.map(|d| d.map_or(0., |d| xplm.get_d(d)));
        if let Some(d) = self.tyres {
            xplm.get_vf(d, &mut f.tyres);
        }
        if let Some(d) = self.frequency {
            let mut nav = [0; 3];
            xplm.get_vi(d, &mut nav);
            f.ils[4] = f64::from(nav[2]);
        }
        f.paused = self.paused.is_some_and(|d| xplm.get_i(d) != 0);
        f.sim_rate = self.sim_rate.map_or(1., |d| f64::from(xplm.get_i(d)));
        (f, x[14])
    }
}

#[derive(Default)]
pub struct FlightEvents {
    refs: Option<Refs>,
    recorder: Recorder,
    tick: Option<Instant>,
    stall_logged_s: Option<f64>,
}

impl FlightEvents {
    /// What the crew pressed this tick.
    pub fn buttons(&mut self, events: &EventInputs) {
        if let Some(line) = self.recorder.buttons(events) {
            say(&line);
        }
    }

    pub fn update(&mut self, vars: &mut Vars, xplm: &Xplm, dt: f64) {
        let refs = self.refs.get_or_insert_with(|| Refs::new(vars, xplm));
        let (frame, zulu) = refs.read(vars, xplm);
        ZULU.store((zulu.max(0.) * 10.) as u64, Ordering::Relaxed);
        // A freeze: the simulator's clock then falls behind, and the autopilot sees one long step.
        let now = Instant::now();
        let gap = self.tick.replace(now).map_or(0., |t| (now - t).as_secs_f64());
        let clock = self.recorder.clock;
        if gap > 0.5 && !frame.paused && self.stall_logged_s.is_none_or(|t| clock - t > 10.) {
            self.stall_logged_s = Some(clock);
            say(&format!("sim: {gap:.1} s without a frame at {:.0} ft", frame.altitude_ft));
        }
        for line in self.recorder.step(&frame, if frame.paused { 0. } else { dt }) {
            say(&line);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DT: f64 = 0.04;

    fn run(r: &mut Recorder, f: &Frame, seconds: f64) -> Vec<String> {
        (0..(seconds / DT).round() as usize).flat_map(|_| r.step(f, DT)).collect()
    }

    fn air(height_ft: f64) -> Frame {
        Frame { phase: 5., height_ft, vs: -700., g: 1., ias: 140., ground_speed: 138., ..Frame::default() }
    }

    fn ground(g: f64) -> Frame {
        Frame { g, vs: -50., height_ft: 0., tyres: [0., 0.1, 0.1, 0.1, 0.1], ..air(0.) }
    }

    fn count(lines: &[String], kind: &str) -> usize {
        lines.iter().filter(|l| l.starts_with(kind)).count()
    }

    #[test]
    fn a_bounced_landing_gives_two_touchdowns_and_a_dense_but_short_record() {
        let mut r = Recorder::default();
        let mut lines = run(&mut r, &air(2_000.), 60.);
        assert_eq!(count(&lines, "ils: "), 12);
        lines = run(&mut r, &air(90.), 8.);
        lines.extend(run(&mut r, &ground(1.4), 1.));
        lines.extend(run(&mut r, &Frame { vs: -300., ..air(4.) }, 1.));
        lines.extend(run(&mut r, &ground(1.2), 20.));
        assert_eq!(count(&lines, "touchdown: number 1, VS -700"), 1, "{lines:#?}");
        assert_eq!(count(&lines, "touchdown: number 2, VS -300"), 1);
        assert!(lines.iter().any(|l| l.contains("peak G 1.40")));
        assert!((70..95).contains(&count(&lines, "landing: ")), "{}", count(&lines, "landing: "));
        lines = run(&mut r, &Frame { ground_speed: 10., ..ground(1.) }, 60.);
        assert_eq!(count(&lines, "landing: "), 0, "nothing while taxiing");
    }

    #[test]
    fn the_takeoff_is_recorded_until_the_climb() {
        let mut r = Recorder::default();
        let roll = Frame { phase: 1., ..ground(1.) };
        assert_eq!(count(&run(&mut r, &roll, 30.), "takeoff: "), 30);
        let lines = run(&mut r, &Frame { phase: 1., ..air(50.) }, 5.);
        assert_eq!((count(&lines, "liftoff: "), count(&lines, "touchdown: "), count(&lines, "takeoff: ")), (1, 0, 5));
        let climb = run(&mut r, &Frame { phase: 2., ..air(3_000.) }, 119.);
        assert!(climb.len() <= 2 && climb.iter().all(|l| l.starts_with("state: ")), "{climb:#?}");
    }

    #[test]
    fn a_disconnect_names_the_button_or_says_there_was_none() {
        let on = Frame { ap: [true, false], athr: 2., ..air(3_000.) };
        let mut events = EventInputs::default();
        events.autopilot.ap_disconnect = true;
        let mut r = Recorder::default();
        run(&mut r, &on, 5.);
        assert_eq!(r.buttons(&events).as_deref(), Some("crew: AP disconnect"));
        assert!(run(&mut r, &Frame { ap: [false; 2], ..on }, 0.2)[0].starts_with("ap: AP1 off AP2 off (AP disconnect;"));
        run(&mut r, &on, 5.);
        assert!(run(&mut r, &Frame { ap: [false; 2], ..on }, 0.2)[0].starts_with("ap: AP1 off AP2 off (no button;"));
        assert!(run(&mut r, &Frame { ap: [false; 2], athr: 0., ..on }, 0.2)[0].starts_with("athr: active -> off (no button;"));
    }

    #[test]
    fn a_turned_knob_gives_one_line() {
        let mut r = Recorder::default();
        let set = |alt: f64| Frame { fcu: [alt, -1., -1., 0., 0., 29.92], ..air(3_000.) };
        run(&mut r, &set(3_500.), 5.);
        let mut lines = Vec::new();
        for i in 1..=15 {
            lines.extend(run(&mut r, &set(3_500. - f64::from(i) * 100.), 0.2));
        }
        lines.extend(run(&mut r, &set(2_000.), 5.));
        lines.retain(|l| l.starts_with("fcu: "));
        assert_eq!(lines, ["fcu: ALT 3500 -> 2000"]);
    }

    #[test]
    fn the_account_name_stays_out_of_the_log() {
        assert_eq!(without_user("/home/someone/X-Plane 12/"), "/home/.../X-Plane 12/");
        assert_eq!(without_user("C:\\Users\\someone\\X-Plane 12\\"), "C:\\Users\\...\\X-Plane 12\\");
        assert_eq!(without_user("/opt/X-Plane 12/"), "/opt/X-Plane 12/");
    }
}
