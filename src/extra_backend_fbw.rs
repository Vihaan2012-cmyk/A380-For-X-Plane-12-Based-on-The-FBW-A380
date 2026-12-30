//! The rest of FlyByWire's fly-by-wire module glue (fbw_a380
//! FlyByWireInterface.cpp) that prim.rs does not carry, and simulator
//! variables FlyByWire's extras-host reads that the plugin did not feed:
//!
//! - updateFlyByWire (cpp:2886-2905): `A32NX_SIDESTICK_POSITION_X/Y`, the
//!   rudder pedal animation position and `A32NX_FLIGHT_CONTROLS_TRACKING_MODE`
//!   (the rudder pedal position itself is handling.rs's);
//! - updatePerformanceMonitoring (cpp:1046-1071) and handleSimulationRate
//!   (cpp:1073-1132), with SimConnectInterface's SIM_RATE_INCR/DECR limits
//!   (SimConnectInterface.cpp:3692-3722) applied to X-Plane's sim speed;
//! - `ON ANY RUNWAY` from apt.dat's runways, and `E:TIME OF DAY` and
//!   `GLASSCOCKPIT AUTOMATIC BRIGHTNESS` from the sun (LightSync.ts reads all three);
//! - the reverser force `a380_systems_wasm/reversers.rs` applies to MSFS's
//!   object: `VELOCITY BODY Z` += `REVERSER_DELTA_SPEED`, `ROTATION
//!   ACCELERATION BODY Y` += 10x `REVERSER_ANGULAR_ACCELERATION`
//!   (reversers.rs:34, 74-79). Both are already computed every tick by the
//!   unchanged `ReverserForce` (engine/reverser_thrust.rs) inside
//!   `Simulation<A380>`; only the MSFS object write is X-Plane-specific, so
//!   it is ported here the way pushback.rs nudges the aircraft: a delta added
//!   to X-Plane's velocity and yaw rate, gated on either value being nonzero
//!   exactly as reversers.rs's `ObjectWrite::on` gates the write. FlyByWire's
//!   low-speed boost (reversers.rs:29-31, "to overcome magical MSFS static
//!   ground friction in reverse") is an MSFS-only workaround with no
//!   equivalent bug documented for X-Plane's own ground friction, so it is
//!   left out. `engine_commands.rs` zeroes X-Plane's own reverse throttle so
//!   this is the reverse thrust's only source.
//!
//! What X-Plane cannot give FlyByWire here:
//! - Slew and pause for the tracking mode: X-Plane has no slew, and the
//!   plugin's flight loop does not tick while paused, so the tracking mode is
//!   the external override alone.
//! - The ModelConfiguration.ini FlyByWire reads the rate limits from
//!   (cpp:179-220): its defaults are used (minimum 1, maximum 4, limiting by
//!   performance and reduction both on), and the `A32NX_SIMULATION_RATE_LIMIT_*`
//!   variables can change the limits as in MSFS (cpp:1018).

use std::io::{BufRead, BufReader};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};
use std::sync::mpsc::{channel, Receiver};

use systems::simulation::{SimulatorReaderWriter, VariableIdentifier, VariableRegistry};

use crate::extra_backend::XplaneIo;
use crate::prim::SimReadings;

/// FlyByWireInterface.h:37-38.
const MAX_ACCEPTABLE_SAMPLE_TIME: f64 = 1. / 6.;
const LOW_PERFORMANCE_TIMER_THRESHOLD: u32 = 3 * 6;

const SIM_SPEED: &str = "sim/time/sim_speed";
/// X-Plane's ground speed multiplier (Alt-T). It moves the aircraft that many times its own velocity, vertically too.
const GROUND_SPEED: &str = "sim/time/ground_speed";
/// The most at which the autopilot holds an altitude in simulation; at 16 it swings and misses one.
const MAX_GROUND_SPEED: f64 = 8.;
thread_local! {
    /// FlyByWire's own rate event changed the sim speed, not X-Plane's Control-T.
    pub static RATE_KEY: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}
const TRUE_HEADING: &str = "sim/flightmodel/position/psi";
const LOCAL_VX: &str = "sim/flightmodel/position/local_vx";
const LOCAL_VZ: &str = "sim/flightmodel/position/local_vz";
const YAW_RATE: &str = "sim/flightmodel/position/Rrad";
const FT_TO_M: f64 = 0.3048;
/// reversers.rs:34.
const ASYMMETRY_EFFECT_MAGIC_MULTIPLIER: f64 = 10.;

/// MSFS's `E:TIME OF DAY` enum: 0 dawn, 1 day, 2 dusk, 3 night (SDK,
/// Environment Variables). Kept here for the script runtime to answer with.
static TIME_OF_DAY: AtomicU8 = AtomicU8::new(1);

/// Set once apt.dat's runways are loaded and `ON ANY RUNWAY` means something.
pub static RUNWAYS_READY: AtomicBool = AtomicBool::new(false);

/// The latest `E:TIME OF DAY`.
#[allow(dead_code)]
pub fn time_of_day() -> f64 {
    TIME_OF_DAY.load(Ordering::Relaxed) as f64
}

/// `E:TIME OF DAY` from the sun. MSFS does not document its thresholds; the
/// civil twilight definition is used: day with the sun above the horizon,
/// night below -6 degrees, dawn or dusk between, dawn while the sun is in the
/// eastern half of the sky (heading below 180 degrees true), dusk otherwise.
pub fn time_of_day_from_sun(sun_pitch_deg: f64, sun_heading_deg: f64) -> u8 {
    if sun_pitch_deg > 0. {
        1
    } else if sun_pitch_deg < -6. {
        3
    } else if sun_heading_deg.rem_euclid(360.) < 180. {
        0
    } else {
        2
    }
}

pub fn automatic_brightness_from_sun(sun_pitch_deg: f64) -> f64 {
    ((sun_pitch_deg + 6.) / 12. * 100.).clamp(0., 100.)
}

pub fn sun_known(sun_pitch_deg: f64, sun_heading_deg: f64) -> bool {
    sun_pitch_deg != 0. || sun_heading_deg != 0.
}

const LIGHT_SYNC_INIT: &str = "this.initLighting();";

pub fn source_patches() -> Vec<crate::source_patch::SourcePatch> {
    vec![crate::source_patch::SourcePatch {
        path: "/Pages/VCockpit/Instruments/A380X/ExtrasHost/index.js".to_string(),
        find: LIGHT_SYNC_INIT.to_string(),
        replace: "{ const lightSyncStart = Date.now(); let lightSyncLast = -1; let lightSyncSteady = Date.now(); const lightSyncInit = () => { const v = Vars.read(\"fbw/GLASSCOCKPIT_AUTOMATIC_BRIGHTNESS\", \"percent\"); if (Math.abs(v - lightSyncLast) > 1) { lightSyncLast = v; lightSyncSteady = Date.now(); } if (v > 0 && Date.now() - lightSyncSteady > 5000) this.initLighting(); else if (Date.now() - lightSyncStart < 180000) setTimeout(lightSyncInit, 250); }; lightSyncInit(); }".to_string(),
        reason: "LightSync sets the display knobs only from an automatic brightness that has held for 5 s: while X-Plane is still setting the time of day the sun reads low and FlyByWire clamped that to its 15 % floor for the whole flight; without a value the displays keep the plugin's full brightness".to_string(),
    },
    crate::source_patch::SourcePatch {
        path: "/Pages/VCockpit/Instruments/A380X/ExtrasHost/index.js".to_string(),
        find: "this.setPotentiometer(85, autoBrightness)".to_string(),
        replace: "this.setPotentiometer(85, autoBrightness < 50 ? 1.5 * autoBrightness : 0)".to_string(),
        reason: "the main panel's integral lighting (85) follows the glareshield's (84): LightSync turned 84 off in daylight and 85 to full, so half the panel lettering glowed white beside the other half".to_string(),
    }]
}

/// One runway: its ends and width.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Runway {
    pub ends: [(f64, f64); 2],
    pub width_m: f64,
    /// Each end's number ("04L"), padded with spaces, and how far in its threshold is displaced.
    pub idents: [[u8; 3]; 2],
    pub displaced_m: [f64; 2],
}

/// Where the aircraft is over the runway it points along, feet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Alignment {
    pub ident: [u8; 3],
    /// True.
    pub course_deg: f64,
    /// Right of the centreline.
    pub offset_ft: f64,
    /// Beyond the landing threshold, a displaced one included.
    pub past_threshold_ft: f64,
    /// From the landing threshold to the far end.
    pub length_ft: f64,
}

impl Runway {
    /// Along this runway from the end the aircraft would land over, if it points down it and is within 100 m of its
    /// centreline and no more than 2 km short of it.
    pub fn alignment(&self, lat: f64, lon: f64, heading_true_deg: f64) -> Option<Alignment> {
        const FT: f64 = 1. / 0.3048;
        let m = 111_319.49;
        let k = self.ends[0].0.to_radians().cos();
        (0..2).find_map(|i| {
            let (from, to) = (self.ends[i], self.ends[1 - i]);
            let (x, y) = ((to.1 - from.1) * m * k, (to.0 - from.0) * m);
            let (px, py) = ((lon - from.1) * m * k, (lat - from.0) * m);
            let length = x.hypot(y);
            let course = x.atan2(y).to_degrees().rem_euclid(360.);
            let off = (heading_true_deg - course + 180.).rem_euclid(360.) - 180.;
            if length < 1. || off.abs() > 30. {
                return None;
            }
            let (along, right) = ((px * x + py * y) / length, (px * y - py * x) / length);
            (right.abs() < 100. && (-2_000. ..length + 100.).contains(&along)).then(|| Alignment {
                ident: self.idents[i],
                course_deg: course,
                offset_ft: right * FT,
                past_threshold_ft: (along - self.displaced_m[i]) * FT,
                length_ft: (length - self.displaced_m[i]) * FT,
            })
        })
    }

    /// The beam a localizer at (`lat`, `lon`) on true course `course_deg` sends when it stands on this runway's extended
    /// centreline: its place on that line and the line's true course there. `None` when it serves another runway
    /// (more than 30 m beside the line, before the far threshold or over 1.5 km past it) or is an offset one (over 1 degree).
    pub fn centred_beam(&self, lat: f64, lon: f64, course_deg: f64) -> Option<(f64, f64, f64)> {
        let m = 111_319.49;
        let k = self.ends[0].0.to_radians().cos();
        (0..2).find_map(|i| {
            let (from, to) = (self.ends[i], self.ends[1 - i]);
            let (x, y) = ((to.1 - from.1) * m * k, (to.0 - from.0) * m);
            let (px, py) = ((lon - from.1) * m * k, (lat - from.0) * m);
            let length = x.hypot(y);
            let (along, right) = ((px * x + py * y) / length, (px * y - py * x) / length);
            if length < 1. || right.abs() > 30. || !(0. ..1_500.).contains(&(along - length)) {
                return None;
            }
            let (la, lo) = (from.0 + y / length * along / m, from.1 + x / length * along / (m * k));
            let course = (crate::sensors::course_deviation_deg(from.0, from.1, la, lo, 0.)).rem_euclid(360.);
            ((course - course_deg + 180.).rem_euclid(360.) - 180.).abs().le(&1.).then_some((la, lo, course))
        })
    }

    /// Whether a point is on the paved rectangle between the thresholds
    /// (apt.dat row 100's end coordinates, which include displaced
    /// thresholds but not blast pads).
    pub fn contains(&self, lat: f64, lon: f64) -> bool {
        let (lat0, lon0) = self.ends[0];
        let k = lat0.to_radians().cos();
        let m = 111_319.49;
        let (x1, y1) = ((self.ends[1].1 - lon0) * m * k, (self.ends[1].0 - lat0) * m);
        let (px, py) = ((lon - lon0) * m * k, (lat - lat0) * m);
        let len2 = x1 * x1 + y1 * y1;
        if len2 <= 0. {
            return false;
        }
        let t = (px * x1 + py * y1) / len2;
        let along = (0. ..=1.).contains(&t);
        let cross = (px * y1 - py * x1).abs() / len2.sqrt();
        along && cross <= self.width_m / 2.
    }
}

/// apt.dat 1200 row 100 (land runway): width at field 1, the ends'
/// number, latitude, longitude and displaced threshold at fields 8-11 and 17-20.
pub fn parse_runway(line: &str) -> Option<Runway> {
    let f: Vec<&str> = line.split_whitespace().collect();
    if f.first() != Some(&"100") || f.len() < 20 {
        return None;
    }
    let n = |i: usize| f[i].parse::<f64>().ok();
    let ident = |i: usize| {
        let mut id = [b' '; 3];
        id.iter_mut().zip(f[i].bytes()).for_each(|(to, from)| *to = from);
        id
    };
    let displaced = |i: usize| f.get(i).and_then(|v| v.parse::<f64>().ok()).unwrap_or(0.);
    Some(Runway { width_m: n(1)?, ends: [(n(9)?, n(10)?), (n(18)?, n(19)?)], idents: [ident(8), ident(17)], displaced_m: [displaced(11), displaced(20)] })
}

/// Runways by whole-degree cell of their first end.
#[derive(Default)]
pub struct Runways {
    cells: std::collections::HashMap<(i32, i32), Vec<Runway>>,
}

impl Runways {
    pub fn add(&mut self, r: Runway) {
        let cell = (r.ends[0].0.floor() as i32, r.ends[0].1.floor() as i32);
        self.cells.entry(cell).or_default().push(r);
    }

    /// The runway the aircraft points along. Custom Scenery is read after the global airports and wins over them.
    pub fn alignment(&self, lat: f64, lon: f64, heading_true_deg: f64) -> Option<Alignment> {
        let (la, lo) = (lat.floor() as i32, lon.floor() as i32);
        let near = (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (la + dy, lo + dx)));
        near.filter_map(|cell| self.cells.get(&cell)).flatten().filter_map(|r| r.alignment(lat, lon, heading_true_deg)).last()
    }

    /// [`Runway::centred_beam`] for the runway a localizer serves; the last one read wins, as in [`Self::alignment`].
    pub fn centred_beam(&self, lat: f64, lon: f64, course_deg: f64) -> Option<(f64, f64, f64)> {
        let (la, lo) = (lat.floor() as i32, lon.floor() as i32);
        let near = (-1..=1).flat_map(|dy| (-1..=1).map(move |dx| (la + dy, lo + dx)));
        near.filter_map(|cell| self.cells.get(&cell)).flatten().filter_map(|r| r.centred_beam(lat, lon, course_deg)).last()
    }

    /// Every runway in the aircraft's one-degree cell and those around it.
    pub fn around(&self, lat: f64, lon: f64) -> impl Iterator<Item = &Runway> {
        let (la, lo) = (lat.floor() as i32, lon.floor() as i32);
        let near = (-1..=1).flat_map(move |dy| (-1..=1).map(move |dx| (la + dy, lo + dx)));
        near.filter_map(|cell| self.cells.get(&cell)).flatten()
    }

    pub fn on_any(&self, lat: f64, lon: f64) -> bool {
        let (la, lo) = (lat.floor() as i32, lon.floor() as i32);
        (-1..=1).any(|dy| (-1..=1).any(|dx| self.cells.get(&(la + dy, lo + dx)).is_some_and(|v| v.iter().any(|r| r.contains(lat, lon)))))
    }

    pub fn read(&mut self, path: &Path) -> std::io::Result<()> {
        let reader = BufReader::with_capacity(1 << 20, std::fs::File::open(path)?);
        for line in reader.split(b'\n') {
            let line = line?;
            if line.starts_with(b"100 ") {
                if let Some(r) = parse_runway(&String::from_utf8_lossy(&line)) {
                    self.add(r);
                }
            }
        }
        Ok(())
    }
}

/// X-Plane's apt.dat files, relative to X-Plane's folder (the plugin's
/// working directory, as fuel.rs's paths assume): Global Airports and every
/// custom scenery pack that has one.
fn apt_dat_files() -> Vec<PathBuf> {
    let mut files = vec![PathBuf::from("Global Scenery/Global Airports/Earth nav data/apt.dat")];
    if let Ok(dirs) = std::fs::read_dir("Custom Scenery") {
        files.extend(dirs.flatten().map(|d| d.path().join("Earth nav data").join("apt.dat")).filter(|p| p.is_file()));
    }
    files
}

pub struct FlyByWireGlue {
    ids: Ids,
    runways: Option<Runways>,
    loading: Option<Receiver<Runways>>,
    low_performance_timer: u32,
    target_rate: Option<f64>,
    last_rate: f64,
    /// The rate that performance or attitude last forced, until time is normal again.
    ceiling: f64,
}

struct Ids {
    sidestick_x: VariableIdentifier,
    sidestick_y: VariableIdentifier,
    pedal_animation: VariableIdentifier,
    rudder_trim_actual: VariableIdentifier,
    tracking_mode: VariableIdentifier,
    external_override: VariableIdentifier,
    performance_warning: VariableIdentifier,
    min_rate: VariableIdentifier,
    max_rate: VariableIdentifier,
    autopilots: [VariableIdentifier; 2],
    vertical_mode: VariableIdentifier,
    on_any_runway: VariableIdentifier,
    automatic_brightness: VariableIdentifier,
    on_ground: VariableIdentifier,
    latitude: VariableIdentifier,
    reverser_delta_speed: VariableIdentifier,
    reverser_angular_accel: VariableIdentifier,
}

/// What the glue reads from X-Plane each tick.
#[derive(Clone, Copy, Debug, Default)]
pub struct Readings {
    pub sim: SimReadings,
    pub longitude: f64,
    /// X-Plane's pitch and bank, positive nose up and right wing down.
    pub theta_deg: f64,
    pub phi_deg: f64,
    pub sun_pitch_deg: f64,
    pub sun_heading_deg: f64,
}

impl FlyByWireGlue {
    pub fn runways(&self) -> Option<&Runways> {
        self.runways.as_ref()
    }

    pub fn new<V: VariableRegistry + SimulatorReaderWriter>(vars: &mut V, load_runways: bool) -> Self {
        let g = |vars: &mut V, n: &str| vars.get(n.to_string());
        let ids = Ids {
            sidestick_x: g(vars, "SIDESTICK_POSITION_X"),
            sidestick_y: g(vars, "SIDESTICK_POSITION_Y"),
            pedal_animation: g(vars, "RUDDER_PEDAL_ANIMATION_POSITION"),
            rudder_trim_actual: g(vars, "RUDDER_TRIM_ACTUAL_POSITION"),
            tracking_mode: g(vars, "FLIGHT_CONTROLS_TRACKING_MODE"),
            external_override: g(vars, "EXTERNAL_OVERRIDE"),
            performance_warning: g(vars, "PERFORMANCE_WARNING_ACTIVE"),
            min_rate: g(vars, "SIMULATION_RATE_LIMIT_MINIMUM"),
            max_rate: g(vars, "SIMULATION_RATE_LIMIT_MAXIMUM"),
            autopilots: ["AUTOPILOT_1_ACTIVE", "AUTOPILOT_2_ACTIVE"].map(|n| g(vars, n)),
            vertical_mode: g(vars, "FMA_VERTICAL_MODE"),
            on_any_runway: vars.get_unprefixed("ON ANY RUNWAY".to_string()),
            automatic_brightness: vars.get_unprefixed("GLASSCOCKPIT AUTOMATIC BRIGHTNESS".to_string()),
            on_ground: vars.get_unprefixed("SIM ON GROUND".to_string()),
            latitude: vars.get_unprefixed("PLANE LATITUDE".to_string()),
            // The same identifiers `ReverserForce` (engine/reverser_thrust.rs,
            // already running inside `Simulation<A380>`) registers, so these
            // resolve to what it wrote this tick.
            reverser_delta_speed: g(vars, "REVERSER_DELTA_SPEED"),
            reverser_angular_accel: g(vars, "REVERSER_ANGULAR_ACCELERATION"),
        };
        // ModelConfiguration.ini defaults (cpp:211-212).
        vars.write(&ids.min_rate, 1.);
        vars.write(&ids.max_rate, 4.);
        let loading = load_runways.then(|| {
            let (tx, rx) = channel();
            let spawned = std::thread::Builder::new().name("fbw-runways".into()).spawn(move || {
                let mut runways = Runways::default();
                for f in apt_dat_files() {
                    // A quit while the scenery is still being read (issue #87).
                    if crate::shutdown::stopping() {
                        return;
                    }
                    if let Err(e) = runways.read(&f) {
                        crate::log(&format!("runways: {}: {e}", f.display()));
                    }
                }
                let _ = tx.send(runways);
            });
            if let Ok(handle) = spawned {
                crate::shutdown::register(handle);
            }
            rx
        });
        Self { ids, runways: None, loading, low_performance_timer: 0, target_rate: None, last_rate: 1., ceiling: f64::INFINITY }
    }

    /// Before the PRIMs: updateFlyByWire's outputs and the extras' inputs.
    pub fn update<V: VariableRegistry + SimulatorReaderWriter, X: XplaneIo>(&mut self, vars: &mut V, xplane: &mut X, r: &Readings, delta: f64) {
        let i = &self.ids;
        // cpp:2892-2901.
        vars.write(&i.sidestick_x, -r.sim.inputs[1]);
        vars.write(&i.sidestick_y, -r.sim.inputs[0]);
        let trim = vars.read(&i.rudder_trim_actual);
        vars.write(&i.pedal_animation, (-100. * (r.sim.inputs[2] + trim / 30.)).clamp(-100., 100.));
        let tracking = vars.read(&i.external_override) != 0.;
        vars.write(&i.tracking_mode, tracking as i32 as f64);

        if let Some(runways) = self.loading.as_ref().and_then(|rx| rx.try_recv().ok()) {
            self.runways = Some(runways);
            self.loading = None;
            RUNWAYS_READY.store(true, Ordering::Relaxed);
        }
        let on_ground = vars.read(&i.on_ground) != 0.;
        let lat = vars.read(&i.latitude);
        let on_runway = on_ground && self.runways.as_ref().is_some_and(|rw| rw.on_any(lat, r.longitude));
        vars.write(&i.on_any_runway, on_runway as i32 as f64);
        if sun_known(r.sun_pitch_deg, r.sun_heading_deg) {
            TIME_OF_DAY.store(time_of_day_from_sun(r.sun_pitch_deg, r.sun_heading_deg), Ordering::Relaxed);
            vars.write(&i.automatic_brightness, automatic_brightness_from_sun(r.sun_pitch_deg));
        }

        self.apply_reverser_thrust(vars, xplane, delta);
        self.performance_and_rate(vars, xplane, r, delta);
        self.limit_ground_speed(vars, xplane);
    }

    /// Alt-T in a climb or descent closes on the selected altitude many times faster than the autopilot flies: on
    /// 28 December 2026 it went through 2,000 ft into the ground at 16x. With an autopilot on it needs a held altitude.
    fn limit_ground_speed<V: VariableRegistry + SimulatorReaderWriter, X: XplaneIo>(&self, vars: &mut V, xplane: &mut X) {
        let Some(multiplier) = xplane.get(GROUND_SPEED, None).filter(|m| *m > 1.) else { return };
        if self.ids.autopilots.iter().all(|id| vars.read(id) == 0.) {
            return;
        }
        // ALT and ALT CST.
        let level = [10., 20.].contains(&vars.read(&self.ids.vertical_mode));
        if !level || multiplier > MAX_GROUND_SPEED {
            crate::log(&format!("ground speed {multiplier}x -> 1x ({})", if level { "8x is the most the autopilot can hold" } else { "the autopilot is not holding an altitude" }));
            xplane.set(GROUND_SPEED, None, 1.);
        }
    }

    /// The MSFS object write `a380_systems_wasm/reversers.rs` makes each
    /// frame (`ReverserThrust::write`, reversers.rs:66-79), ported to
    /// X-Plane's velocity and yaw rate the way pushback.rs nudges the
    /// aircraft. `REVERSER_DELTA_SPEED` and `REVERSER_ANGULAR_ACCELERATION`
    /// are this tick's values from `ReverserForce`, already run inside
    /// `Simulation<A380>` before this glue's caller reads them (the same one
    /// tick of lag FlyByWire's own `ExecuteOn::PreTick` read has in MSFS).
    fn apply_reverser_thrust<V: VariableRegistry + SimulatorReaderWriter, X: XplaneIo>(&mut self, vars: &mut V, xplane: &mut X, delta: f64) {
        let delta_speed = vars.read(&self.ids.reverser_delta_speed);
        let dissymetry = vars.read(&self.ids.reverser_angular_accel);
        // reversers.rs:78: `ObjectWrite::on(values[1].abs() > 0. || values[3].abs() > 0.)`.
        if delta_speed == 0. && dissymetry == 0. {
            return;
        }
        let heading = xplane.get(TRUE_HEADING, None).unwrap_or(0.).to_radians();
        let dv = delta_speed * FT_TO_M;
        let vx = xplane.get(LOCAL_VX, None).unwrap_or(0.) + dv * heading.sin();
        let vz = xplane.get(LOCAL_VZ, None).unwrap_or(0.) - dv * heading.cos();
        xplane.set(LOCAL_VX, None, vx);
        xplane.set(LOCAL_VZ, None, vz);
        // ROTATION ACCELERATION BODY Y, integrated over this tick as X-Plane
        // has no writable rotation acceleration to hand it to directly.
        let r = xplane.get(YAW_RATE, None).unwrap_or(0.) + ASYMMETRY_EFFECT_MAGIC_MULTIPLIER * dissymetry * delta;
        xplane.set(YAW_RATE, None, r);
    }

    /// updatePerformanceMonitoring, the SIM_RATE_INCR limit and
    /// handleSimulationRate. X-Plane changes its sim speed itself, so the
    /// limits are applied to the change once it has happened.
    fn performance_and_rate<V: VariableRegistry + SimulatorReaderWriter, X: XplaneIo>(&mut self, vars: &mut V, xplane: &mut X, r: &Readings, delta: f64) {
        let Some(rate) = xplane.get(SIM_SPEED, None) else { return };
        // `delta` is already simulation time, FlyByWire's sample time
        // (cpp:1035; lib.rs `sim_delta` scales by the sim speed); `frame` is
        // the real frame it took.
        let sample_time = delta.max(0.002);
        let frame = delta / rate.max(1.);
        // cpp:1048-1067.
        if sample_time > MAX_ACCEPTABLE_SAMPLE_TIME && self.low_performance_timer < LOW_PERFORMANCE_TIMER_THRESHOLD {
            self.low_performance_timer += 1;
        } else if sample_time < MAX_ACCEPTABLE_SAMPLE_TIME {
            self.low_performance_timer = 0;
        }
        let warning = self.low_performance_timer >= LOW_PERFORMANCE_TIMER_THRESHOLD;
        vars.write(&self.ids.performance_warning, warning as i32 as f64);

        let (min_rate, max_rate) = (vars.read(&self.ids.min_rate), vars.read(&self.ids.max_rate));
        let set = |xplane: &mut X, to: f64, why: &str| {
            crate::log(&format!("simulation rate {rate} -> {to} ({why})"));
            xplane.set(SIM_SPEED, None, to);
        };
        // SIM_RATE_INCR (SimConnectInterface.cpp:3692-3708), with the frames per second of flight at twice the previous
        // rate. FlyByWire's figure counts the rate twice and would refuse 4x below 48 fps.
        if rate > self.last_rate && self.last_rate >= 1. {
            let theoretical_fps = 1. / (frame * self.last_rate * 2.).max(0.002);
            if !(self.last_rate < max_rate && rate <= max_rate.min(self.ceiling) && theoretical_fps >= 6.) {
                // Control-T only goes up and then round to 1x: put back to the last rate, it could never get there.
                let to = if RATE_KEY.take() { self.last_rate } else { 1. };
                set(xplane, to, "limited by max sim rate or theoretical fps");
                self.last_rate = to;
                self.target_rate = None;
                return;
            }
        }
        // SIM_RATE_DECR (cpp:3710-3721).
        if rate < self.last_rate && rate < min_rate && self.last_rate >= min_rate {
            set(xplane, self.last_rate, "limited by min sim rate");
            return;
        }
        self.last_rate = rate;
        RATE_KEY.set(false);

        // handleSimulationRate (cpp:1077-1128).
        if let Some(target) = self.target_rate {
            if rate != target {
                return;
            }
        }
        self.target_rate = None;
        if rate <= 1. {
            self.ceiling = f64::INFINITY;
            return;
        }
        let halved = (rate / 2.).max(1.).floor();
        if rate > max_rate {
            self.target_rate = Some(halved);
            set(xplane, halved, "maximum allowed exceeded");
            return;
        }
        // MSFS's Theta is positive nose down (cpp:1176 negates it for use).
        let msfs_theta = -r.theta_deg;
        if warning || r.phi_deg.abs() > 33. || msfs_theta < -20. || msfs_theta > 10. {
            self.target_rate = Some(halved);
            self.ceiling = halved;
            self.low_performance_timer = 0;
            set(xplane, halved, "performance issues or abnormal situation");
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::aspects::test_vars::TestVars;
    use crate::extra_backend::sim::test_xplane::FakeXplane;

    #[test]
    fn a_position_is_measured_from_the_landing_threshold_and_the_centreline() {
        // 3,000 m due east; the threshold of 09 is 300 m in.
        let degrees = 3_000. / 111_319.49;
        let line = format!("100 45.00 1 0 0.25 0 2 1 09 0.0 10.0 300.0 0.0 3 0 0 1 27 0.0 {} 0.0 0.0 3 0 0 1", 10. + degrees);
        let mut all = Runways::default();
        all.add(parse_runway(&line).unwrap());
        let at = |east_m: f64, north_m: f64, heading: f64| all.alignment(north_m / 111_319.49, 10. + east_m / 111_319.49, heading);
        let a = at(600., -5., 92.).unwrap();
        assert_eq!((&a.ident, a.course_deg.round()), (b"09 ", 90.));
        assert!((a.offset_ft - 16.4).abs() < 0.1 && (a.past_threshold_ft - 984.3).abs() < 0.5 && (a.length_ft - 8_858.).abs() < 1., "{a:?}");
        let b = at(2_800., -5., 268.).unwrap();
        assert_eq!(&b.ident, b"27 ");
        assert!((b.offset_ft + 16.4).abs() < 0.1 && (b.past_threshold_ft - 656.2).abs() < 0.5, "{b:?}");
        assert_eq!(at(600., 0., 0.), None);
        assert_eq!(at(600., 200., 90.), None);
    }

    /// KEWR 04L on 27 December 2026: the localizer read zero 13 ft right of the centreline.
    #[test]
    fn a_localizer_beside_the_centreline_is_moved_onto_it() {
        use crate::sensors::course_deviation_deg;
        let (m, antenna) = (111_319.49, (40.705053, -74.160587));
        let k = f64::cos(40.69f64.to_radians());
        // The runway's far end 300 m before the antenna and 4 m left of its beam, the near end 3,350 m further back.
        let (sin, cos) = 25.74f64.to_radians().sin_cos();
        let at = |back_m: f64, right_m: f64| (antenna.0 + (-back_m * cos - right_m * sin) / m, antenna.1 + (-back_m * sin + right_m * cos) / (m * k));
        let (near, far) = (at(3_650., -4.), at(300., -4.));
        let line = |ends: [(f64, f64); 2]| format!("100 45.7 1 0 0.25 1 3 0 04L {:.8} {:.8} 0.0 0.0 3 7 0 1 22R {:.8} {:.8} 0.0 0.0 3 11 0 1", ends[0].0, ends[0].1, ends[1].0, ends[1].1);
        let mut all = Runways::default();
        all.add(parse_runway(&line([near, far])).unwrap());
        // The parallel runway, 290 m to the right.
        all.add(parse_runway(&line([at(3_650., 290.), at(300., 290.)])).unwrap());
        let (lat, lon, course) = all.centred_beam(antenna.0, antenna.1, 25.74).unwrap();
        let mut worst = [0f64; 2];
        for back_m in [500., 1_500., 2_500., 3_650.] {
            let p = at(back_m, -4.);
            for (w, d) in worst.iter_mut().zip([course_deviation_deg(p.0, p.1, antenna.0, antenna.1, 25.74), course_deviation_deg(p.0, p.1, lat, lon, course)]) {
                *w = w.max((d.to_radians().sin() * back_m / 0.3048).abs());
            }
        }
        println!("off the centreline by {:.1} ft before, {:.1} ft after", worst[0], worst[1]);
        assert!(worst[0] > 12. && worst[1] < 1., "{worst:?}");
        // An offset localizer, the back of the runway and one 60 m aside keep their own beams.
        assert!(all.centred_beam(antenna.0, antenna.1, 28.).is_none());
        assert!(all.centred_beam(antenna.0, antenna.1, 205.74).is_none());
        let aside = at(0., 60.);
        assert!(all.centred_beam(aside.0, aside.1, 25.74).is_none());
    }

    #[test]
    fn apt_dat_runways_contain_the_centreline_and_not_beside_it() {
        // EDDF 07C/25C (apt.dat 1200 row 100).
        let line = "100 45.11 1 0 0.25 1 3 0 07C 50.03253400 008.53454300 0.00 0.00 3 7 0 1 25C 50.04503300 008.58693500 0.00 0.00 3 11 0 1";
        let r = parse_runway(line).unwrap();
        assert_eq!(r.width_m, 45.11);
        let mid = ((r.ends[0].0 + r.ends[1].0) / 2., (r.ends[0].1 + r.ends[1].1) / 2.);
        assert!(r.contains(mid.0, mid.1));
        // 100 m north of the centreline.
        assert!(!r.contains(mid.0 + 100. / 111_319.49, mid.1));
        let mut all = Runways::default();
        all.add(r);
        assert!(all.on_any(mid.0, mid.1));
        assert!(!parse_runway("101 49 1 06 47.1 -122.5 24 47.2 -122.4").is_some());
    }

    #[test]
    fn time_of_day_follows_civil_twilight() {
        assert_eq!(time_of_day_from_sun(20., 150.), 1);
        assert_eq!(time_of_day_from_sun(-3., 90.), 0);
        assert_eq!(time_of_day_from_sun(-3., 270.), 2);
        assert_eq!(time_of_day_from_sun(-12., 0.), 3);
    }

    #[test]
    fn light_sync_waits_for_the_automatic_brightness_and_the_sun_must_be_known_first() {
        let text = "x.then(([keyEventManager]) => {\n        this.keyInterceptManager = keyEventManager;\n        this.initLighting();\n".to_string();
        let out = crate::source_patch::apply(&source_patches(), "/Pages/VCockpit/Instruments/A380X/ExtrasHost/index.js", text, |_, _| {});
        assert!(out.contains("fbw/GLASSCOCKPIT_AUTOMATIC_BRIGHTNESS") && out.contains("lightSyncInit();") && out.contains("this.initLighting()"));
        assert!(!out.contains("> 10000) ? this.initLighting()"), "a missing brightness must not initialise the knobs");
        assert!(out.contains("lightSyncSteady > 5000"), "the brightness must hold before the knobs are set");
        let text = "this.setPotentiometer(84, autoBrightness < 50 ? 1.5 * autoBrightness : 0);\n    this.setPotentiometer(85, autoBrightness);".to_string();
        let out = crate::source_patch::apply(&source_patches(), "/Pages/VCockpit/Instruments/A380X/ExtrasHost/index.js", text, |_, _| {});
        assert_eq!(out.matches("autoBrightness < 50 ? 1.5 * autoBrightness : 0").count(), 2, "the main-panel legends follow the glareshield's: {out}");
        assert!(!sun_known(0., 0.));
        assert!(sun_known(-3., 0.) && sun_known(0., 120.));
    }

    #[test]
    fn the_displays_automatic_brightness_is_full_by_day_and_at_lightsyncs_floor_at_night() {
        assert!(automatic_brightness_from_sun(38.8) >= 85.);
        assert!(automatic_brightness_from_sun(-12.) <= 15.);
        let dusk = automatic_brightness_from_sun(0.);
        assert!(dusk > 15. && dusk < 85.);
        let mut vars = TestVars::default();
        let mut xp = FakeXplane::default();
        xp.values.insert(SIM_SPEED.into(), 1.);
        let mut g = FlyByWireGlue::new(&mut vars, false);
        let r = Readings { sun_pitch_deg: 38.8, ..Default::default() };
        g.update(&mut vars, &mut xp, &r, 0.02);
        assert_eq!(vars.value("GLASSCOCKPIT AUTOMATIC BRIGHTNESS"), 100.);
    }

    #[test]
    fn fly_by_wire_outputs_follow_the_sidestick_and_pedals() {
        let mut vars = TestVars::default();
        let mut xp = FakeXplane::default();
        let mut g = FlyByWireGlue::new(&mut vars, false);
        let mut r = Readings::default();
        r.sim.inputs = [0.5, -0.25, 0.1];
        xp.values.insert(SIM_SPEED.into(), 1.);
        vars.set("A32NX_RUDDER_TRIM_ACTUAL_POSITION", 3.);
        g.update(&mut vars, &mut xp, &r, 0.02);
        assert_eq!(vars.value("A32NX_SIDESTICK_POSITION_X"), 0.25);
        assert_eq!(vars.value("A32NX_SIDESTICK_POSITION_Y"), -0.5);
        assert!((vars.value("A32NX_RUDDER_PEDAL_ANIMATION_POSITION") + 20.).abs() < 1e-9);
        assert_eq!(vars.value("A32NX_FLIGHT_CONTROLS_TRACKING_MODE"), 0.);
        vars.set("A32NX_EXTERNAL_OVERRIDE", 1.);
        g.update(&mut vars, &mut xp, &r, 0.02);
        assert_eq!(vars.value("A32NX_FLIGHT_CONTROLS_TRACKING_MODE"), 1.);
    }

    #[test]
    fn simulation_rate_is_limited_as_flybywire_limits_it() {
        let mut vars = TestVars::default();
        let mut xp = FakeXplane::default();
        let mut g = FlyByWireGlue::new(&mut vars, false);
        let r = Readings::default();
        xp.values.insert(SIM_SPEED.into(), 1.);
        g.update(&mut vars, &mut xp, &r, 0.02);
        // 1x -> 2x at 50 fps: allowed (theoretical 25 fps).
        xp.values.insert(SIM_SPEED.into(), 2.);
        g.update(&mut vars, &mut xp, &r, 0.02);
        assert_eq!(xp.values[SIM_SPEED], 2.);
        // 2x -> 4x at 5 fps: refused.
        xp.values.insert(SIM_SPEED.into(), 4.);
        RATE_KEY.set(true);
        g.update(&mut vars, &mut xp, &r, 0.2);
        assert_eq!(xp.values[SIM_SPEED], 2.);
        // Bank beyond 33 degrees at 2x: halved.
        let steep = Readings { phi_deg: 40., ..Default::default() };
        g.update(&mut vars, &mut xp, &steep, 0.02);
        assert_eq!(xp.values[SIM_SPEED], 1.);
    }

    /// 28 December 2026: 2x, 4x refused, 2x, 4x refused, until the simulator was paused.
    #[test]
    fn control_t_always_comes_round_to_normal_time() {
        for (frame, rates) in [(0.018, [2., 4., 1., 2., 4., 1.]), (0.03, [2., 4., 1., 2., 4., 1.]), (0.07, [2., 1., 2., 1., 2., 1.]), (0.1, [1.; 6])] {
            let mut vars = TestVars::default();
            let mut xp = FakeXplane::default();
            let mut g = FlyByWireGlue::new(&mut vars, false);
            xp.values.insert(SIM_SPEED.into(), 1.);
            let mut run = |xp: &mut FakeXplane| {
                for _ in 0..60 {
                    let delta = (frame * xp.values[SIM_SPEED]).min(0.2);
                    g.update(&mut vars, xp, &Readings::default(), delta);
                }
                xp.values[SIM_SPEED]
            };
            run(&mut xp);
            let seen = rates.map(|_| {
                let next = if xp.values[SIM_SPEED] >= 16. { 1. } else { xp.values[SIM_SPEED] * 2. };
                xp.values.insert(SIM_SPEED.into(), next);
                run(&mut xp)
            });
            assert_eq!(seen, rates, "{frame} s a frame");
        }
    }

    #[test]
    fn the_ground_speed_multiplier_needs_a_held_altitude() {
        let mut vars = TestVars::default();
        let mut xp = FakeXplane::default();
        let mut g = FlyByWireGlue::new(&mut vars, false);
        xp.values.insert(SIM_SPEED.into(), 1.);
        for (autopilot, mode, set, kept) in [(1., 10., 8., 8.), (1., 10., 16., 1.), (1., 20., 4., 4.), (1., 23., 2., 1.), (1., 11., 8., 1.), (0., 0., 16., 16.)] {
            vars.set("A32NX_AUTOPILOT_1_ACTIVE", autopilot);
            vars.set("A32NX_FMA_VERTICAL_MODE", mode);
            xp.values.insert(GROUND_SPEED.into(), set);
            g.update(&mut vars, &mut xp, &Readings::default(), 0.02);
            assert_eq!(xp.values[GROUND_SPEED], kept, "mode {mode} at {set}x");
        }
    }

    #[test]
    fn reverser_thrust_nudges_velocity_and_yaw_only_when_active() {
        let mut vars = TestVars::default();
        let mut xp = FakeXplane::default();
        let mut g = FlyByWireGlue::new(&mut vars, false);
        let r = Readings::default();
        xp.values.insert(SIM_SPEED.into(), 1.);
        xp.values.insert(TRUE_HEADING.into(), 0.);
        // No reverser force: X-Plane's velocity and yaw rate are untouched.
        g.update(&mut vars, &mut xp, &r, 0.02);
        assert!(!xp.values.contains_key(LOCAL_VZ));
        assert!(!xp.values.contains_key(YAW_RATE));
        // Reversing decelerates (negative REVERSER_DELTA_SPEED) and yaws with
        // an asymmetric reverser (REVERSER_ANGULAR_ACCELERATION).
        vars.set("A32NX_REVERSER_DELTA_SPEED", -10.);
        vars.set("A32NX_REVERSER_ANGULAR_ACCELERATION", 0.5);
        g.update(&mut vars, &mut xp, &r, 0.02);
        assert!((xp.values[LOCAL_VZ] - 3.048).abs() < 1e-6, "{}", xp.values[LOCAL_VZ]);
        assert_eq!(xp.values[LOCAL_VX], 0.);
        assert!((xp.values[YAW_RATE] - 0.1).abs() < 1e-9, "{}", xp.values[YAW_RATE]);
    }
}
