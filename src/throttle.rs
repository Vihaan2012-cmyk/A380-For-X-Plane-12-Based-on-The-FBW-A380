//! The thrust levers: FlyByWire's throttle axis mapping, ported from their
//! C++ (`fbw-common/src/wasm/fbw_common/src/ThrottleAxisMapping.cpp` and
//! `InterpolatingLookupTable.cpp`), and the A380 set-up of it in
//! `fbw-a380x/src/wasm/fbw_a380/src/FlyByWireInterface.cpp`.
//!
//! In MSFS a throttle axis sends a value from -1 to 1; FlyByWire maps it
//! through detent bands to a thrust lever angle (reverse -20, reverse idle
//! -6, idle 0, CLB 25, FLX/MCT 35, TOGA 45 degrees), writes it to
//! `A32NX_AUTOTHRUST_TLA:n`, and drives the 3D lever from the angle through
//! a second table. Engines 1 and 4 have no reverser.
//!
//! Here the axis comes from X-Plane's throttle, which the pilot's hardware
//! moves: X-Plane's -1..0 reverse range is laid over FlyByWire's reverse
//! band and its 0..1 forward range over the band from idle to TOGA, so every
//! detent sits where FlyByWire's default configuration puts it. A lever
//! dragged in the cockpit sets the angle directly, as FlyByWire's drag code
//! does, and X-Plane's throttle follows it.

use std::sync::atomic::{AtomicBool, AtomicU8, Ordering};

use crate::xp::{CommandRef, DataRef, Xplm};

static REVERSE_TOGGLED: AtomicU8 = AtomicU8::new(0);
static REVERSE_HELD: AtomicU8 = AtomicU8::new(0);
static TOGA_REQUESTED: AtomicBool = AtomicBool::new(false);
/// A hardware lever or throttle axis moving by more than this ends the TOGA latch.
const TOGA_RELEASE_MOVE: f64 = 0.01;

/// AUTO_THROTTLE_TO_GA: all four levers to TOGA until the hardware next moves.
pub fn request_toga() {
    TOGA_REQUESTED.store(true, Ordering::Relaxed);
}

#[cfg(test)]
pub(crate) fn toga_requested() -> bool {
    TOGA_REQUESTED.load(Ordering::Relaxed)
}

fn toga_released(latched: &[f64; 8], now: &[f64; 8]) -> bool {
    latched.iter().zip(now).any(|(a, b)| (a - b).abs() > TOGA_RELEASE_MOVE)
}
const HOLD: usize = 0x100;

unsafe extern "C" fn reverse_command(_: CommandRef, phase: std::ffi::c_int, refcon: *mut std::ffi::c_void) -> std::ffi::c_int {
    let code = refcon as usize;
    let mask = (code & 0xff) as u8;
    if code & HOLD != 0 {
        match phase {
            0 => {
                REVERSE_HELD.fetch_or(mask, Ordering::Relaxed);
            }
            2 => {
                REVERSE_HELD.fetch_and(!mask, Ordering::Relaxed);
            }
            _ => {}
        }
    } else if phase == 0 {
        REVERSE_TOGGLED.fetch_xor(mask, Ordering::Relaxed);
    }
    0
}

fn reverse_commands() -> Vec<(String, usize)> {
    let mut out = vec![("sim/engines/thrust_reverse_toggle".to_string(), 0x0f), ("sim/engines/thrust_reverse_hold".to_string(), HOLD | 0x0f)];
    for n in 1..=4 {
        out.push((format!("sim/engines/thrust_reverse_toggle_{n}"), 1 << (n - 1)));
        out.push((format!("sim/engines/thrust_reverse_hold_{n}"), HOLD | 1 << (n - 1)));
    }
    out
}

/// The thrust lever angle with X-Plane's reverser command engaged: the
/// lever's forward travel runs from reverse idle to full reverse on an
/// engine with a reverser, and an engine without one stays at idle.
pub fn reverse_angle(forward: f64, has_reverser: bool) -> f64 {
    if has_reverser {
        TLA_REVERSE_IDLE + (forward.max(0.) / TLA_TOGA).min(1.) * (TLA_REVERSE - TLA_REVERSE_IDLE)
    } else {
        TLA_IDLE
    }
}

/// A lever within this of the bottom of its forward travel is at idle.
const LEVER_IDLE: f64 = 0.02;
/// Pushing a lever forward by this much ends the idle hold after a stow.
const STOW_RELEASE_PUSH: f64 = 0.05;

/// One engine's side of X-Plane's reverse commands.
///
/// While an engine reverses, `engine_commands.rs` sets its `ENGN_propmode` to
/// 3, and X-Plane then reports that engine's lever with its sign turned:
/// forward travel 0.7 reads -0.7. Taken as a lever in the reverse range, that
/// kept the engine in reverse after the command let go, which kept the
/// propmode at 3, which kept the sign: the reversers opened and would not
/// stow until the lever came back to idle.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct ReverseCommand {
    commanded: bool,
    /// The sign may be the command's doing, until the ratio reads forward again.
    turned: bool,
    /// Stowed on the ground with the lever still forward: idle until it moves. Its lowest travel since.
    idle_hold: Option<f64>,
}

impl ReverseCommand {
    /// X-Plane's ratio with the sign the command gave it taken off again.
    fn ratio(&mut self, ratio: f64, commanded: bool) -> f64 {
        // A lever already in reverse before the command is there by the pilot's hand.
        if commanded && !self.commanded && ratio >= 0. {
            self.turned = true;
        } else if !commanded && ratio >= 0. {
            self.turned = false;
        }
        if self.turned {
            ratio.abs()
        } else {
            ratio
        }
    }

    /// Whether the lever stays at idle this tick, `ratio` being the corrected
    /// one. The command let go with the lever still forward would otherwise
    /// swing the engine from reverse to forward thrust on the runway. Pulling
    /// the lever to idle, or pushing it forward, hands it back.
    fn holds_idle(&mut self, ratio: f64, commanded: bool, on_ground: bool) -> bool {
        if self.commanded && !commanded && on_ground {
            self.idle_hold = Some(ratio);
        }
        self.commanded = commanded;
        self.idle_hold = match self.idle_hold {
            Some(lowest) if !commanded && on_ground && ratio > LEVER_IDLE && ratio <= lowest + STOW_RELEASE_PUSH => Some(lowest.min(ratio)),
            _ => None,
        };
        self.idle_hold.is_some()
    }
}

/// FlyByWire's default detent configuration (ThrottleAxisMapping.h).
pub const REV_LO: f64 = -1.00;
pub const REV_HI: f64 = -0.95;
pub const REV_IDLE_LO: f64 = -0.85;
pub const REV_IDLE_HI: f64 = -0.75;
pub const IDLE_LO: f64 = -0.55;
pub const IDLE_HI: f64 = -0.45;
pub const CLB_LO: f64 = -0.05;
pub const CLB_HI: f64 = 0.05;
pub const FLX_LO: f64 = 0.45;
pub const FLX_HI: f64 = 0.55;
pub const TOGA_LO: f64 = 0.95;
pub const TOGA_HI: f64 = 1.00;

pub const TLA_REVERSE: f64 = -20.0;
pub const TLA_REVERSE_IDLE: f64 = -6.0;
pub const TLA_IDLE: f64 = 0.0;
pub const TLA_CLIMB: f64 = 25.0;
pub const TLA_FLEX_MCT: f64 = 35.0;
pub const TLA_TOGA: f64 = 45.0;

/// FlyByWire's interpolating lookup table, quirks included: a value off the
/// table reads 0, and two points sharing an x return that x.
pub struct LookupTable {
    table: Vec<(f64, f64)>,
    minimum: f64,
    maximum: f64,
}

impl LookupTable {
    pub fn new(table: Vec<(f64, f64)>, minimum: f64, maximum: f64) -> Self {
        Self { table, minimum, maximum }
    }

    pub fn get(&self, value: f64) -> f64 {
        if self.table.is_empty() {
            return 0.;
        }
        for pair in self.table.windows(2) {
            let ((x0, y0), (x1, y1)) = (pair[0], pair[1]);
            if x0 <= value && x1 >= value {
                let diff_x = value - x0;
                let diff_n = x1 - x0;
                let mut result = x0;
                if diff_n != 0. {
                    result = y0 + (y1 - y0) * diff_x / diff_n;
                }
                return result.clamp(self.minimum, self.maximum);
            }
        }
        0.
    }
}

/// The axis to thrust lever angle table with reverse and TOGA on the axis,
/// FlyByWire's default.
pub fn thrust_lever_angle_table() -> LookupTable {
    LookupTable::new(
        vec![
            (REV_LO, TLA_REVERSE),
            (REV_HI, TLA_REVERSE),
            (REV_IDLE_LO, TLA_REVERSE_IDLE),
            (REV_IDLE_HI, TLA_REVERSE_IDLE),
            (IDLE_LO, TLA_IDLE),
            (IDLE_HI, TLA_IDLE),
            (CLB_LO, TLA_CLIMB),
            (CLB_HI, TLA_CLIMB),
            (FLX_LO, TLA_FLEX_MCT),
            (FLX_HI, TLA_FLEX_MCT),
            (TOGA_LO, TLA_TOGA),
            (TOGA_HI, TLA_TOGA),
        ],
        TLA_REVERSE,
        TLA_TOGA,
    )
}

/// The thrust lever angle to 3D lever position table (FlyByWireInterface).
pub fn lever_3d_table() -> LookupTable {
    LookupTable::new(vec![(-20.0, 0.0), (0.0, 0.0), (25.0, 55.0), (35.0, 78.0), (45.0, 100.0)], 0., 100.)
}

/// One lever's mapping (ThrottleAxisMapping::setCurrentValue with reverse
/// and TOGA on the axis).
pub fn angle_for_axis(table: &LookupTable, value: f64, has_reverser: bool) -> f64 {
    let tla = table.get(value);
    if has_reverser {
        tla
    } else {
        tla.max(TLA_IDLE)
    }
}

/// A plain throttle's forward travel at idle, CLB, FLX/MCT and TOGA: manual thrust gets the first 70 %.
const XPLANE_FORWARD: [(f64, f64); 4] = [(0., IDLE_HI), (0.70, (CLB_LO + CLB_HI) / 2.), (0.85, (FLX_LO + FLX_HI) / 2.), (1., TOGA_HI)];

fn piecewise(points: &[(f64, f64)], x: f64, forward: bool) -> f64 {
    let pts: Vec<(f64, f64)> = points.iter().map(|p| if forward { (p.0, p.1) } else { (p.1, p.0) }).collect();
    let x = x.clamp(pts[0].0, pts[pts.len() - 1].0);
    for w in pts.windows(2) {
        if x <= w[1].0 {
            return w[0].1 + (x - w[0].0) / (w[1].0 - w[0].0) * (w[1].1 - w[0].1);
        }
    }
    pts[pts.len() - 1].1
}

/// X-Plane's throttle, -1 full reverse to 1 full forward, as FlyByWire's axis.
pub fn axis_for_xplane(ratio: f64) -> f64 {
    let r = ratio.clamp(-1., 1.);
    if r >= 0. {
        piecewise(&XPLANE_FORWARD, r, true)
    } else {
        IDLE_LO + (-r) * (REV_LO - IDLE_LO)
    }
}

/// The inverse: FlyByWire's axis as X-Plane's throttle.
pub fn xplane_for_axis(axis: f64) -> f64 {
    if axis >= IDLE_HI {
        piecewise(&XPLANE_FORWARD, axis, false).clamp(0., 1.)
    } else if axis <= IDLE_LO {
        -((axis - IDLE_LO) / (REV_LO - IDLE_LO)).clamp(0., 1.)
    } else {
        0.
    }
}

/// The axis value that gives this angle, for a lever set by angle (a cockpit
/// drag). Detents are bands; the middle of the band is used.
pub fn axis_for_angle(angle: f64) -> f64 {
    let bands = [
        (REV_LO, REV_HI, TLA_REVERSE),
        (REV_IDLE_LO, REV_IDLE_HI, TLA_REVERSE_IDLE),
        (IDLE_LO, IDLE_HI, TLA_IDLE),
        (CLB_LO, CLB_HI, TLA_CLIMB),
        (FLX_LO, FLX_HI, TLA_FLEX_MCT),
        (TOGA_LO, TOGA_HI, TLA_TOGA),
    ];
    let angle = angle.clamp(TLA_REVERSE, TLA_TOGA);
    for (lo, hi, at) in bands {
        if (angle - at).abs() < 1e-9 {
            return (lo + hi) / 2.;
        }
    }
    // Between two detents: invert the linear segment joining them.
    for pair in bands.windows(2) {
        let (_, hi_a, tla_a) = pair[0];
        let (lo_b, _, tla_b) = pair[1];
        if angle > tla_a && angle < tla_b {
            return hi_a + (angle - tla_a) / (tla_b - tla_a) * (lo_b - hi_a);
        }
    }
    (IDLE_LO + IDLE_HI) / 2.
}

/// The angle a 3D lever position (0..100) stands for: FlyByWire's lever
/// table inverted. Position 0 is idle; reverse is on the separate lever.
pub fn angle_for_lever_3d(position: f64) -> f64 {
    let points = [(0.0, 0.0), (25.0, 55.0), (35.0, 78.0), (45.0, 100.0)];
    let p = position.clamp(0., 100.);
    for pair in points.windows(2) {
        let ((a0, p0), (a1, p1)) = (pair[0], pair[1]);
        if p >= p0 && p <= p1 {
            return a0 + (p - p0) / (p1 - p0) * (a1 - a0);
        }
    }
    0.
}

pub const DETENT_NAMES: [&str; 6] = ["Reverse", "Reverse idle", "Idle", "CLB", "FLX/MCT", "TOGA"];
const DETENT_TLA: [f64; 6] = [TLA_REVERSE, TLA_REVERSE_IDLE, TLA_IDLE, TLA_CLIMB, TLA_FLEX_MCT, TLA_TOGA];

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Detent {
    pub center: f64,
    pub band: f64,
}

#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Calibration {
    pub enabled: bool,
    pub reverse_on_axis: bool,
    pub detents: [Detent; 6],
}

const CALIBRATION_DEFAULT: Calibration = Calibration {
    enabled: false,
    reverse_on_axis: true,
    detents: [
        Detent { center: (REV_LO + REV_HI) / 2., band: (REV_HI - REV_LO) / 2. },
        Detent { center: (REV_IDLE_LO + REV_IDLE_HI) / 2., band: (REV_IDLE_HI - REV_IDLE_LO) / 2. },
        Detent { center: (IDLE_LO + IDLE_HI) / 2., band: (IDLE_HI - IDLE_LO) / 2. },
        Detent { center: (CLB_LO + CLB_HI) / 2., band: (CLB_HI - CLB_LO) / 2. },
        Detent { center: (FLX_LO + FLX_HI) / 2., band: (FLX_HI - FLX_LO) / 2. },
        Detent { center: (TOGA_LO + TOGA_HI) / 2., band: (TOGA_HI - TOGA_LO) / 2. },
    ],
};

impl Default for Calibration {
    fn default() -> Self {
        CALIBRATION_DEFAULT
    }
}

impl Calibration {
    fn inverted(&self) -> bool {
        self.detents[5].center < self.detents[2].center
    }

    pub fn axis(&self, raw: f64) -> f64 {
        let a = raw * 2. - 1.;
        if self.inverted() {
            -a
        } else {
            a
        }
    }

    pub fn table(&self) -> Result<LookupTable, String> {
        let sign = if self.inverted() { -1. } else { 1. };
        let first = if self.reverse_on_axis { 0 } else { 2 };
        let mut points: Vec<(f64, f64)> = Vec::new();
        for i in first..6 {
            let d = self.detents[i];
            if !(d.center.is_finite() && d.band.is_finite()) || d.band < 0. || d.band > 0.5 {
                return Err(format!("{}: band must be between 0 and 0.5", DETENT_NAMES[i]));
            }
            let c = d.center * sign;
            let (mut lo, hi) = (c - d.band, c + d.band);
            if i == first {
                lo = -1.;
            }
            if let Some(&(prev, _)) = points.last() {
                if lo <= prev {
                    return Err(format!("{} overlaps {}: set the detents in lever order", DETENT_NAMES[i], DETENT_NAMES[i - 1]));
                }
            }
            points.push((lo, DETENT_TLA[i]));
            points.push((hi.max(lo), DETENT_TLA[i]));
        }
        if let Some(last) = points.last_mut() {
            last.0 = last.0.max(1.);
        }
        Ok(LookupTable::new(points, DETENT_TLA[first], TLA_TOGA))
    }

    fn to_json(self) -> serde_json::Value {
        serde_json::json!({
            "enabled": self.enabled,
            "reverseOnAxis": self.reverse_on_axis,
            "detents": self.detents.iter().map(|d| serde_json::json!({ "center": d.center, "band": d.band })).collect::<Vec<_>>(),
        })
    }

    pub fn from_json(v: &serde_json::Value) -> Result<Self, String> {
        let mut c = Self::default();
        if let Some(b) = v.get("enabled").and_then(serde_json::Value::as_bool) {
            c.enabled = b;
        }
        if let Some(b) = v.get("reverseOnAxis").and_then(serde_json::Value::as_bool) {
            c.reverse_on_axis = b;
        }
        if let Some(list) = v.get("detents").and_then(serde_json::Value::as_array) {
            if list.len() != 6 {
                return Err("six detents expected".into());
            }
            for (d, j) in c.detents.iter_mut().zip(list) {
                let f = |k: &str| j.get(k).and_then(serde_json::Value::as_f64).ok_or(format!("detent {k} missing"));
                *d = Detent { center: f("center")?, band: f("band")? };
            }
        }
        c.table()?;
        Ok(c)
    }
}

struct Shared {
    calibration: Calibration,
    generation: u64,
    raw: [Option<f64>; 4],
    angle: [f64; 4],
}

static SHARED: std::sync::Mutex<Shared> = std::sync::Mutex::new(Shared { calibration: CALIBRATION_DEFAULT, generation: 0, raw: [None; 4], angle: [0.; 4] });

fn shared<R>(f: impl FnOnce(&mut Shared) -> R) -> R {
    f(&mut SHARED.lock().unwrap_or_else(std::sync::PoisonError::into_inner))
}

fn calibration_path() -> Option<std::path::PathBuf> {
    crate::xp::system_path().map(|root| root.join("Output").join("preferences").join("fbw_a380x_throttle.json"))
}

pub fn load_calibration() {
    let Some(path) = calibration_path() else { return };
    let Ok(text) = std::fs::read_to_string(&path) else { return };
    match serde_json::from_str::<serde_json::Value>(&text).map_err(|e| e.to_string()).and_then(|v| Calibration::from_json(&v)) {
        Ok(c) => shared(|s| {
            s.calibration = c;
            s.generation += 1;
        }),
        Err(e) => crate::log(&format!("throttle: {} ignored: {e}", path.display())),
    }
}

pub fn save_calibration(v: &serde_json::Value) -> Result<(), String> {
    let c = Calibration::from_json(v)?;
    if let Some(path) = calibration_path() {
        state_snapshot::codec::write_atomic(&path, serde_json::to_string_pretty(&c.to_json()).unwrap_or_default().as_bytes()).map_err(|e| e.to_string())?;
    }
    shared(|s| {
        s.calibration = c;
        s.generation += 1;
    });
    Ok(())
}

pub fn state_json() -> String {
    shared(|s| {
        let c = s.calibration;
        serde_json::json!({
            "calibration": c.to_json(),
            "defaults": Calibration::default().to_json(),
            "names": DETENT_NAMES,
            "raw": s.raw,
            "axis": s.raw.map(|r| r.map(|r| c.axis(r))),
            "angle": s.angle,
        })
        .to_string()
    })
}

/// A cockpit dataref another plugin owns, looked for until it exists.
pub(crate) struct Cockpit {
    name: &'static str,
    pub(crate) dataref: Option<DataRef>,
    /// What this plugin last wrote, to tell a pilot's drag from our own echo.
    last_written: Option<f32>,
}

impl Cockpit {
    pub(crate) const fn new(name: &'static str) -> Self {
        Self { name, dataref: None, last_written: None }
    }

    fn find(&mut self, xplm: &Xplm) -> Option<DataRef> {
        if self.dataref.is_none() {
            self.dataref = xplm.find(self.name);
        }
        self.dataref
    }

    /// A value the pilot set, if it differs from what was last written.
    pub(crate) fn moved(&mut self, xplm: &Xplm) -> Option<f32> {
        let d = self.find(xplm)?;
        let value = xplm.get_f(d);
        match self.last_written {
            Some(w) if (w - value).abs() < 1e-4 => None,
            None => {
                self.last_written = Some(value);
                None
            }
            _ => Some(value),
        }
    }

    /// Drives the dataref to `value`, comparing against what it holds rather
    /// than against the last intention.
    ///
    /// Skipping the write whenever the intention had not changed left a value
    /// written by anything else in place for good: `last_written` still
    /// matched the intention, so nothing corrected it, while `moved` went on
    /// reading it as a pilot's drag every tick. A reverser the cockpit had
    /// moved then stayed deployed, ignored the hardware lever and would not
    /// stow on the reverse command (#97).
    pub(crate) fn write(&mut self, xplm: &Xplm, value: f32) {
        if let Some(d) = self.find(xplm) {
            if (xplm.get_f(d) - value).abs() >= 1e-4 {
                xplm.set_f(d, value);
            }
            self.last_written = Some(value);
        }
    }
}

/// What the levers read this tick, per engine.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Levers {
    pub axis: [f64; 4],
    pub angle: [f64; 4],
    pub lever_3d: [f64; 4],
}

/// The four thrust levers.
pub struct Throttles {
    table: LookupTable,
    lever_table: LookupTable,
    xplane_throttle: Option<DataRef>,
    joy_avail: Option<DataRef>,
    joy_value: Option<DataRef>,
    calibrated: Option<LookupTable>,
    reverse_handlers: Vec<(CommandRef, usize)>,
    calibration: Calibration,
    generation: u64,
    hardware_levers: [bool; 4],
    lever_waking: [crate::WakingAxis; 4],
    levers: [Cockpit; 4],
    reversers: [Cockpit; 2],
    /// The hardware throttles (X-Plane's ratios, then the raw axes) when TOGA was latched.
    toga_latch: Option<[f64; 8]>,
    /// What drove each lever last tick, logged on change (a lever "stuck in CL" shows its source).
    source: [&'static str; 4],
    source_quiet: [f64; 4],
    /// Seconds each reverser has been selecting reverse from its own read-back alone.
    held_by_lever: [f64; 2],
    reverse_commands: [ReverseCommand; 4],
    /// The reverse command last tick, logged on change.
    reverse: u8,
    on_ground: Option<DataRef>,
    /// Seconds until the cockpit datarefs are looked for again.
    retry: f64,
}

/// Engines 1 and 4 have no reverser.
pub const HAS_REVERSER: [bool; 4] = [false, true, true, false];

/// Reverse on either inner engine holds the outer ones (no reverser) at idle, as all four levers come back together.
fn with_outer_engines(reverse: u8) -> u8 {
    let reverser_bits: u8 = (0..4).filter(|&i| HAS_REVERSER[i]).map(|i| 1 << i).sum();
    if reverse & reverser_bits != 0 {
        reverse | !reverser_bits & 0x0f
    } else {
        reverse
    }
}

impl Throttles {
    pub fn new(xplm: &Xplm) -> Self {
        load_calibration();
        Self {
            table: thrust_lever_angle_table(),
            lever_table: lever_3d_table(),
            xplane_throttle: xplm.find("sim/cockpit2/engine/actuators/throttle_jet_rev_ratio"),
            joy_avail: xplm.find("sim/joystick/joy_mapped_axis_avail"),
            joy_value: xplm.find("sim/joystick/joy_mapped_axis_value"),
            calibrated: None,
            reverse_handlers: {
                REVERSE_TOGGLED.store(0, Ordering::Relaxed);
                REVERSE_HELD.store(0, Ordering::Relaxed);
                reverse_commands()
                    .into_iter()
                    .filter_map(|(name, code)| {
                        let command = crate::xp::find_command(&name)?;
                        crate::xp::add_command_handler(command, reverse_command, true, code as *mut std::ffi::c_void);
                        Some((command, code))
                    })
                    .collect()
            },
            calibration: Calibration::default(),
            generation: u64::MAX,
            hardware_levers: [false; 4],
            lever_waking: [crate::WakingAxis::default(); 4],
            levers: [
                Cockpit::new("fbw/cockpit/throttle_lever_1"),
                Cockpit::new("fbw/cockpit/throttle_lever_2"),
                Cockpit::new("fbw/cockpit/throttle_lever_3"),
                Cockpit::new("fbw/cockpit/throttle_lever_4"),
            ],
            reversers: [
                Cockpit::new("fbw/cockpit/LEVER_THROTTLE_2_REVERSE"),
                Cockpit::new("fbw/cockpit/LEVER_THROTTLE_3_REVERSE"),
            ],
            toga_latch: None,
            source: [""; 4],
            source_quiet: [0.; 4],
            retry: 0.,
            held_by_lever: [0.; 2],
            reverse_commands: [ReverseCommand::default(); 4],
            reverse: 0,
            on_ground: xplm.find("sim/flightmodel/failures/onground_any"),
        }
    }

    /// Read the levers: a cockpit drag wins over the hardware for that tick
    /// and moves X-Plane's throttle to match.
    pub fn update(&mut self, xplm: &Xplm, delta: f64) -> Levers {
        let mut ratio = [0f32; 4];
        if let Some(d) = self.xplane_throttle {
            xplm.get_vf(d, &mut ratio);
        }
        let (generation, calibration) = shared(|s| (s.generation, s.calibration));
        if generation != self.generation {
            self.generation = generation;
            self.calibration = calibration;
            self.calibrated = calibration.table().ok();
        }
        let mut raw_axes = [0f32; AXIS_THROTTLE_1 + 4];
        if let Some(d) = self.joy_value {
            xplm.get_vf(d, &mut raw_axes);
        }
        if let Some(d) = self.joy_avail {
            let mut avail = [0 as std::os::raw::c_int; AXIS_THROTTLE_1 + 4];
            xplm.get_vi(d, &mut avail);
            crate::latch_axes(&mut self.hardware_levers, &avail[AXIS_THROTTLE_1..]);
            ratio = spread_two_levers(ratio, self.hardware_levers);
        }
        let raw = raw_levers(&raw_axes[AXIS_THROTTLE_1..], self.hardware_levers);
        let reverse = with_outer_engines(REVERSE_TOGGLED.load(Ordering::Relaxed) | REVERSE_HELD.load(Ordering::Relaxed));
        let on_ground = self.on_ground.is_some_and(|d| xplm.get_i(d) != 0);
        if reverse != self.reverse {
            crate::log(&format!("throttle: reverse command {:04b} -> {reverse:04b}, X-Plane ratios {ratio:.3?}, on ground {on_ground}", self.reverse));
            self.reverse = reverse;
        }
        let mut idle_hold = [false; 4];
        for i in 0..4 {
            let commanded = reverse & (1 << i) != 0;
            let r = self.reverse_commands[i].ratio(ratio[i] as f64, commanded);
            idle_hold[i] = self.reverse_commands[i].holds_idle(r, commanded, on_ground);
            ratio[i] = r as f32;
        }
        let hardware: [f64; 8] = std::array::from_fn(|i| if i < 4 { ratio[i] as f64 } else { raw_axes[AXIS_THROTTLE_1 + i - 4] as f64 });
        if TOGA_REQUESTED.swap(false, Ordering::Relaxed) {
            self.toga_latch = Some(hardware);
        } else if self.toga_latch.is_some_and(|latched| toga_released(&latched, &hardware)) {
            self.toga_latch = None;
        }
        let toga = self.toga_latch.is_some();

        // The cockpit's datarefs belong to the cockpit plugin, which may load
        // after this one; look for missing ones about once a second.
        self.retry -= delta;
        let look = self.retry <= 0.;
        if look {
            self.retry = 1.;
        }

        let mut out = Levers::default();
        for i in 0..4 {
            let mut angle: Option<f64> = None;
            if look || self.levers[i].dataref.is_some() {
                if let Some(v) = self.levers[i].moved(xplm) {
                    angle = Some(angle_for_lever_3d(v as f64 * 100.));
                }
            }
            if let Some(r) = reverser_slot(i) {
                if look || self.reversers[r].dataref.is_some() {
                    if let Some(v) = self.reversers[r].moved(xplm) {
                        if v > 0.001 {
                            angle = Some(TLA_REVERSE * (v as f64).clamp(0., 1.));
                            // A deployed reverser lever selects reverse from its own position. With
                            // the reverse command let go, that is the only thing still asking for it
                            // and nothing can stow it: the tester's "they open but do not close".
                            if reverse & (1 << i) == 0 {
                                self.held_by_lever[r] += delta;
                                if self.held_by_lever[r] >= 2. {
                                    self.held_by_lever[r] = 0.;
                                    let written = self.reversers[r].last_written;
                                    crate::log(&format!("throttle: engine {} held in reverse by its own lever ({v:.3}, written {written:?}) with no reverse command", i + 1));
                                }
                            } else {
                                self.held_by_lever[r] = 0.;
                            }
                        } else if angle.is_none() {
                            angle = Some(TLA_IDLE);
                        }
                    } else {
                        self.held_by_lever[r] = 0.;
                    }
                }
            }

            let dragged = angle.is_some();
            if dragged {
                self.toga_latch = None;
            }
            let (axis, tla) = match angle {
                Some(a) => {
                    let axis = axis_for_angle(a);
                    let tla = angle_for_axis(&self.table, axis, HAS_REVERSER[i]);
                    if let Some(d) = self.xplane_throttle {
                        let mut r = xplane_for_axis(axis) as f32;
                        if !HAS_REVERSER[i] {
                            r = r.max(0.);
                        }
                        xplm.set_vf_at(d, i, r);
                    }
                    (axis, tla)
                }
                None if toga && reverse & (1 << i) == 0 => ((TOGA_LO + TOGA_HI) / 2., TLA_TOGA),
                None if idle_hold[i] => (axis_for_angle(TLA_IDLE), TLA_IDLE),
                None => match (&self.calibrated, raw[i]) {
                    (Some(table), Some(r)) if self.calibration.enabled && (self.calibration.reverse_on_axis || ratio[i] >= -0.01 || !HAS_REVERSER[i]) => {
                        if self.lever_waking[i].woken(r) {
                            let axis = self.calibration.axis(r);
                            (axis, angle_for_axis(table, axis, HAS_REVERSER[i]))
                        } else {
                            (axis_for_angle(TLA_IDLE), TLA_IDLE)
                        }
                    }
                    _ => {
                        let r = if HAS_REVERSER[i] { ratio[i] as f64 } else { (ratio[i] as f64).max(0.) };
                        let axis = axis_for_xplane(r);
                        (axis, angle_for_axis(&self.table, axis, HAS_REVERSER[i]))
                    }
                },
            };
            let (axis, tla) = if !dragged && reverse & (1 << i) != 0 {
                let r = reverse_angle(tla, HAS_REVERSER[i]);
                (axis_for_angle(r), r)
            } else {
                (axis, tla)
            };
            let source = if dragged { "cockpit drag" } else if toga && reverse & (1 << i) == 0 { "TOGA latch" } else { "hardware" };
            self.source_quiet[i] -= delta;
            if source != self.source[i] && self.source_quiet[i] <= 0. {
                // A mouse drag alternates drag/hardware every tick; one line per 2 s is enough.
                self.source_quiet[i] = 2.;
                crate::log(&format!("throttle: lever {} {} -> {source} at TLA {tla:.1} (X-Plane ratio {:.3})", i + 1, self.source[i], ratio[i]));
                self.source[i] = source;
            }
            let position = self.lever_table.get(tla);
            out.axis[i] = axis;
            out.angle[i] = tla;
            out.lever_3d[i] = position;

            // The cockpit levers follow the angle, as FlyByWire's animation does.
            self.levers[i].write(xplm, (position / 100.) as f32);
            if let Some(r) = reverser_slot(i) {
                let reverse = if tla < 0. { (tla / TLA_REVERSE).clamp(0., 1.) } else { 0. };
                self.reversers[r].write(xplm, reverse as f32);
            }
        }
        shared(|s| {
            s.raw = raw;
            s.angle = out.angle;
        });
        out
    }
}

impl Drop for Throttles {
    fn drop(&mut self) {
        for (command, code) in self.reverse_handlers.drain(..) {
            crate::xp::remove_command_handler(command, reverse_command, true, code as *mut std::ffi::c_void);
        }
    }
}

const AXIS_THROTTLE_1: usize = 20;

pub fn spread_two_levers(ratio: [f32; 4], hardware_levers: [bool; 4]) -> [f32; 4] {
    match hardware_levers {
        [true, true, false, false] => [ratio[0], ratio[0], ratio[1], ratio[1]],
        _ => ratio,
    }
}

pub fn raw_levers(values: &[f32], hardware: [bool; 4]) -> [Option<f64>; 4] {
    let source: [Option<usize>; 4] = match hardware {
        [true, true, false, false] => [Some(0), Some(0), Some(1), Some(1)],
        _ => {
            let first = hardware.iter().position(|&h| h);
            std::array::from_fn(|i| if hardware[i] { Some(i) } else { first })
        }
    };
    source.map(|s| s.and_then(|j| values.get(j)).map(|&v| v as f64))
}

fn reverser_slot(engine: usize) -> Option<usize> {
    match engine {
        1 => Some(0),
        2 => Some(1),
        _ => None,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn close(a: f64, b: f64) -> bool {
        (a - b).abs() < 1e-9
    }

    #[test]
    fn detents_read_as_flybywire_sets_them() {
        let t = thrust_lever_angle_table();
        assert!(close(t.get(-1.0), TLA_REVERSE));
        assert!(close(t.get(-0.8), TLA_REVERSE_IDLE));
        assert!(close(t.get(-0.5), TLA_IDLE));
        assert!(close(t.get(0.0), TLA_CLIMB));
        assert!(close(t.get(0.5), TLA_FLEX_MCT));
        assert!(close(t.get(1.0), TLA_TOGA));
        // Between idle and climb it is linear.
        assert!(close(t.get(-0.25), 12.5));
    }

    #[test]
    fn the_lookup_keeps_flybywires_quirks() {
        let t = LookupTable::new(vec![(0., 10.), (1., 20.)], 0., 100.);
        assert_eq!(t.get(2.), 0.);
        let flat = LookupTable::new(vec![(0.5, 10.), (0.5, 20.)], 0., 100.);
        assert_eq!(flat.get(0.5), 0.5);
    }

    #[test]
    fn toga_latch_holds_until_a_hardware_throttle_moves() {
        let at_latch = [0.5, 0.5, 0.5, 0.5, 0.4, 0.4, 0.4, 0.4];
        assert!(!toga_released(&at_latch, &at_latch));
        let mut jitter = at_latch;
        jitter[2] += 0.004;
        assert!(!toga_released(&at_latch, &jitter));
        let mut moved = at_latch;
        moved[5] -= 0.05;
        assert!(toga_released(&at_latch, &moved));
        request_toga();
        assert!(toga_requested());
    }

    #[test]
    fn engines_without_a_reverser_stop_at_idle() {
        let t = thrust_lever_angle_table();
        assert!(close(angle_for_axis(&t, -1.0, false), TLA_IDLE));
        assert!(close(angle_for_axis(&t, -1.0, true), TLA_REVERSE));
    }

    #[test]
    fn two_hardware_levers_fly_all_four_engines_in_pairs() {
        let ratio = [0.3, 0.8, 0.98, 0.98];
        assert_eq!(spread_two_levers(ratio, [true, true, false, false]), [0.3, 0.3, 0.8, 0.8]);
        assert_eq!(spread_two_levers(ratio, [true, true, true, true]), ratio);
        assert_eq!(spread_two_levers(ratio, [false; 4]), ratio);
    }

    #[test]
    fn two_levers_held_at_toga_keep_all_four_engines_at_toga() {
        let mut seen = [false; 4];
        crate::latch_axes(&mut seen, &[1, 1, 0, 0]);
        crate::latch_axes(&mut seen, &[0, 0, 0, 0]);
        let ratio = spread_two_levers([1., 1., 0., 0.], seen);
        let t = thrust_lever_angle_table();
        for (i, r) in ratio.iter().enumerate() {
            assert!(close(angle_for_axis(&t, axis_for_xplane(*r as f64), HAS_REVERSER[i]), TLA_TOGA), "engine {}", i + 1);
        }
    }

    #[test]
    fn xplane_throttle_covers_idle_to_toga_and_reverse() {
        let t = thrust_lever_angle_table();
        assert!(close(angle_for_axis(&t, axis_for_xplane(0.), true), TLA_IDLE));
        assert!(close(angle_for_axis(&t, axis_for_xplane(1.), true), TLA_TOGA));
        assert!(close(angle_for_axis(&t, axis_for_xplane(-1.), true), TLA_REVERSE));
        for r in [-1.0, -0.4, 0.0, 0.3, 0.8, 1.0] {
            assert!(close(xplane_for_axis(axis_for_xplane(r)), r), "{r}");
        }
    }

    #[test]
    fn a_plain_throttle_reaches_climb_thrust_at_seventy_percent_of_its_travel() {
        let t = thrust_lever_angle_table();
        assert!(close(angle_for_axis(&t, axis_for_xplane(0.70), true), TLA_CLIMB));
        assert!(close(angle_for_axis(&t, axis_for_xplane(0.85), true), TLA_FLEX_MCT));
        assert!(angle_for_axis(&t, axis_for_xplane(0.5), true) < TLA_CLIMB, "half travel is still manual thrust");
    }

    #[test]
    fn an_angle_set_in_the_cockpit_reads_back_as_that_angle() {
        let t = thrust_lever_angle_table();
        for angle in [-20.0, -6.0, 0.0, 10.0, 25.0, 30.0, 35.0, 40.0, 45.0] {
            let back = angle_for_axis(&t, axis_for_angle(angle), true);
            assert!((back - angle).abs() < 1e-6, "{angle} -> {back}");
        }
    }

    #[test]
    fn the_3d_lever_follows_flybywires_table_both_ways() {
        let l = lever_3d_table();
        assert_eq!(l.get(25.), 55.);
        assert_eq!(l.get(-20.), 0.);
        for angle in [0.0, 12.0, 25.0, 30.0, 35.0, 45.0] {
            assert!((angle_for_lever_3d(l.get(angle)) - angle).abs() < 1e-9);
        }
    }

    #[test]
    fn the_default_calibration_is_flybywires_table() {
        let c = Calibration { enabled: true, ..Calibration::default() };
        let t = c.table().unwrap();
        for raw in [0.0, 0.1, 0.25, 0.4, 0.5, 0.7, 0.75, 0.9, 1.0] {
            let a = c.axis(raw);
            assert!(close(t.get(a), thrust_lever_angle_table().get(a)), "raw {raw}");
        }
    }

    #[test]
    fn a_calibrated_axis_puts_each_detent_where_the_pilot_set_it() {
        let mut c = Calibration { enabled: true, reverse_on_axis: false, ..Calibration::default() };
        for (i, center) in [(2, 0.1), (3, 0.5), (4, 0.7), (5, 0.95)] {
            c.detents[i] = Detent { center: center * 2. - 1., band: 0.02 };
        }
        let t = c.table().unwrap();
        assert!(close(t.get(c.axis(0.0)), TLA_IDLE), "fully back is idle without reverse on the axis");
        assert!(close(t.get(c.axis(0.5)), TLA_CLIMB));
        assert!(close(t.get(c.axis(0.7)), TLA_FLEX_MCT));
        assert!(close(t.get(c.axis(1.0)), TLA_TOGA));
    }

    #[test]
    fn an_axis_that_runs_backwards_is_calibrated_too() {
        let mut c = Calibration { enabled: true, reverse_on_axis: false, ..Calibration::default() };
        for (i, raw) in [(2, 0.9), (3, 0.5), (4, 0.3), (5, 0.02)] {
            c.detents[i] = Detent { center: raw * 2. - 1., band: 0.02 };
        }
        let t = c.table().unwrap();
        assert!(close(t.get(c.axis(0.5)), TLA_CLIMB));
        assert!(close(t.get(c.axis(0.0)), TLA_TOGA));
    }

    #[test]
    fn overlapping_detents_are_refused() {
        let mut c = Calibration::default();
        c.detents[3] = Detent { center: -0.5, band: 0.05 };
        assert!(c.table().is_err());
        let json = serde_json::json!({ "enabled": true, "reverseOnAxis": true, "detents": c.detents.iter().map(|d| serde_json::json!({"center": d.center, "band": d.band})).collect::<Vec<_>>() });
        assert!(Calibration::from_json(&json).is_err());
    }

    #[test]
    fn levers_without_an_axis_follow_the_first_one() {
        let v = [0.2, 0.8, 0.0, 0.0];
        let (a, b) = (Some(0.2f32 as f64), Some(0.8f32 as f64));
        assert_eq!(raw_levers(&v, [true, false, false, false]), [a; 4]);
        assert_eq!(raw_levers(&v, [true, true, false, false]), [a, a, b, b]);
        assert_eq!(raw_levers(&v, [false; 4]), [None; 4]);
    }

    /// A tester on 1.0.28: the reversers "open but don't close on retarding" the
    /// hold command. X-Plane sends a command in three phases, and a hold has to
    /// let go on the end one or the reversers never stow.
    #[test]
    fn the_reverse_hold_command_lets_go_on_its_end_phase() {
        let run = |code: usize, phase: std::ffi::c_int| unsafe {
            reverse_command(std::ptr::null_mut(), phase, code as *mut std::ffi::c_void)
        };
        REVERSE_TOGGLED.store(0, Ordering::Relaxed);
        REVERSE_HELD.store(0, Ordering::Relaxed);
        let hold = HOLD | 0x0f;
        run(hold, 0);
        assert_eq!(REVERSE_HELD.load(Ordering::Relaxed), 0x0f, "the press selects reverse");
        run(hold, 1);
        assert_eq!(REVERSE_HELD.load(Ordering::Relaxed), 0x0f, "holding keeps it");
        run(hold, 2);
        assert_eq!(REVERSE_HELD.load(Ordering::Relaxed), 0, "releasing stows them");
        // One engine's own hold leaves the others alone.
        run(HOLD | 0b0100, 0);
        assert_eq!(REVERSE_HELD.load(Ordering::Relaxed), 0b0100);
        run(HOLD | 0b0100, 2);
        assert_eq!(REVERSE_HELD.load(Ordering::Relaxed), 0);
        // The toggle is not a hold: it latches on the press and ignores the rest.
        run(0x0f, 0);
        assert_eq!(REVERSE_TOGGLED.load(Ordering::Relaxed), 0x0f);
        run(0x0f, 2);
        assert_eq!(REVERSE_TOGGLED.load(Ordering::Relaxed), 0x0f, "the end phase does not clear a toggle");
        run(0x0f, 0);
        assert_eq!(REVERSE_TOGGLED.load(Ordering::Relaxed), 0, "pressing again stows");
    }
    /// One engine against X-Plane's side of it: the lever's own travel, and the
    /// propmode the plugin set last tick, which turns the ratio's sign.
    struct Rig {
        engine: usize,
        travel: f64,
        propmode: i32,
        command: ReverseCommand,
        on_ground: bool,
    }

    impl Rig {
        fn new(engine: usize, travel: f64) -> Self {
            Self { engine, travel, propmode: 1, command: ReverseCommand::default(), on_ground: true }
        }

        fn run(&mut self, commanded: bool, fixed: bool) -> f64 {
            let has = HAS_REVERSER[self.engine];
            let mut tla = 0.;
            for _ in 0..20 {
                let mut ratio = if self.propmode == 3 { -self.travel } else { self.travel };
                let mut hold = false;
                if fixed {
                    ratio = self.command.ratio(ratio, commanded);
                    hold = self.command.holds_idle(ratio, commanded, self.on_ground);
                }
                let r = if has { ratio } else { ratio.max(0.) };
                tla = if hold { TLA_IDLE } else { angle_for_axis(&thrust_lever_angle_table(), axis_for_xplane(r), has) };
                if commanded {
                    tla = reverse_angle(tla, has);
                }
                self.propmode = if tla < 0. { 3 } else { 1 };
            }
            tla
        }
    }

    /// A landing with the lever in CLB, reverse toggled on, then off.
    #[test]
    fn the_reversers_stow_when_the_command_lets_go_with_the_lever_forward() {
        let mut old = Rig::new(1, 0.70);
        old.run(true, false);
        assert!(old.run(false, false) < TLA_REVERSE_IDLE, "without the correction X-Plane's turned sign holds reverse");

        for engine in 0..4 {
            let mut rig = Rig::new(engine, 0.70);
            assert!(close(rig.run(false, true), TLA_CLIMB));
            let reversing = rig.run(true, true);
            assert!(close(reversing, reverse_angle(TLA_CLIMB, HAS_REVERSER[engine])), "engine {}: {reversing}", engine + 1);
            assert!(close(rig.run(false, true), TLA_IDLE), "engine {} stows and stays at idle", engine + 1);
            assert_eq!(rig.propmode, 1);
            // Retarding through the travel gives no burst of thrust on the way.
            for travel in [0.6, 0.4, 0.2, 0.0] {
                rig.travel = travel;
                assert!(close(rig.run(false, true), TLA_IDLE), "travel {travel}");
            }
            rig.travel = 0.3;
            assert!(rig.run(false, true) > 0., "from idle the lever works again");
            // And a second landing's worth.
            assert!(rig.run(true, true) <= TLA_IDLE);
            assert!(close(rig.run(false, true), TLA_IDLE));
        }
    }

    #[test]
    fn more_lever_gives_more_reverse_while_the_command_is_on() {
        let mut rig = Rig::new(2, 0.0);
        assert!(close(rig.run(true, true), TLA_REVERSE_IDLE));
        rig.travel = 0.7;
        assert!(close(rig.run(true, true), reverse_angle(TLA_CLIMB, true)));
        rig.travel = 1.0;
        assert!(close(rig.run(true, true), TLA_REVERSE));
    }

    #[test]
    fn after_a_stow_pushing_the_lever_forward_gives_thrust_at_once() {
        let mut rig = Rig::new(1, 0.70);
        rig.run(true, true);
        assert!(close(rig.run(false, true), TLA_IDLE));
        rig.travel = 1.0;
        assert!(close(rig.run(false, true), TLA_TOGA));
    }

    #[test]
    fn a_reverse_command_let_go_in_flight_gives_the_thrust_back() {
        let mut rig = Rig::new(1, 0.70);
        rig.on_ground = false;
        rig.run(true, true);
        assert!(close(rig.run(false, true), TLA_CLIMB));
    }

    #[test]
    fn a_lever_with_its_own_reverse_range_still_reverses() {
        let mut command = ReverseCommand::default();
        for commanded in [false, true, false] {
            assert_eq!(command.ratio(-0.5, commanded), -0.5);
            assert!(!command.holds_idle(-0.5, commanded, true));
        }
    }

    #[test]
    fn x_planes_reverse_command_turns_the_forward_travel_into_reverse() {
        assert!(close(reverse_angle(TLA_IDLE, true), TLA_REVERSE_IDLE));
        assert!(close(reverse_angle(TLA_TOGA, true), TLA_REVERSE));
        assert!(close(reverse_angle(TLA_TOGA, false), TLA_IDLE), "the outer engines have no reverser and stay at idle");
        assert_eq!(with_outer_engines(0b0110), 0b1111, "reverse on engines 2 and 3 alone holds 1 and 4 at idle");
        assert_eq!(with_outer_engines(0b0010), 0b1011);
        assert_eq!(with_outer_engines(0b1001), 0b1001, "the outer engines alone select no reverse");
        assert_eq!(with_outer_engines(0), 0);
        assert!(reverse_angle(22.5, true) < TLA_REVERSE_IDLE);
    }
}
