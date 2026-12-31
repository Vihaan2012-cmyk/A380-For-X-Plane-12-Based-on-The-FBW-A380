//! Mirrors FlyByWire's own computed state onto X-Plane's *standard*
//! datarefs (`sim/cockpit2/...`, `sim/cockpit/...`) so that X-Plane's own
//! features and any third-party add-on that only knows X-Plane's SDK — ATC,
//! weather radar plugins, Ground Equipment scripts, VR, sound mods, SimBrief
//! loaders, streaming overlays, AviTab, flight trackers — see the FlyByWire
//! A380X the way they would see any other X-Plane aircraft.
//!
//! **Scope.** This module only *adds* coverage: every dataref below was
//! confirmed absent from the rest of `src` (`grep` across the tree) before
//! being added here, and every one is confirmed writable in `DataRefs.txt`
//! (`D:/Steam Games/steamapps/common/X-Plane 12/Resources/plugins/
//! DataRefs.txt`, the `y`/`n` "Writable" column). A large part of the brief
//! ([`sim/cockpit2/switches`] lights, gear/flap/speedbrake/parking-brake
//! handles, door ratios, com/nav/transponder actuators) is already owned by
//! `lights.rs`, `handling.rs`, `flight_controls.rs`, `doors.rs`, `radios.rs`
//! and `key_events.rs`; this module does not touch any dataref one of those
//! already reads or writes, to avoid a feedback loop. See "Skipped" below.
//!
//! **The altitude dial goes both ways.** Panel hardware that only knows
//! X-Plane writes the new altitude straight into the dial instead of sending
//! `sim/autopilot/altitude_up`. [`AltitudeDial`] therefore writes the dial only
//! when the FCU's altitude changes and hands a value somebody else put there to
//! the FCU. It is the one piece of state here, kept in a `Plugin` field.
//!
//! **No other persistent module state.** Unlike most of this plugin's modules,
//! the rest is not a `Plugin` field: [`update`] is a free function called
//! once per tick from `lib.rs` (its whole footprint there is the `mod`
//! declaration and one call in `tick`). The X-Plane dataref handles are
//! looked up once into a process-wide [`std::sync::OnceLock`] the same way
//! `xp.rs`'s own `probe_terrain_y` caches its probe handle and its
//! `XPLMProbeTerrainXYZ` pointer, and `magnetic_variation` caches its
//! `XPLMGetMagneticVariation` pointer — raw pointers are kept as `usize` so
//! the `OnceLock` itself stays `Sync`. FlyByWire's own variable identifiers
//! are *not* cached: `Vars::get`
//! is a cheap hash-map lookup (`lib.rs`'s `Vars::add`), so this module just
//! asks for each name fresh every tick rather than adding another persistent
//! cache to keep in sync.
//!
//! ## Dataref table
//!
//! | X-Plane dataref | FlyByWire variable | Notes |
//! |---|---|---|
//! | `sim/cockpit2/engine/indicators/N1_percent:n` | `ENGINE_N1:n` | direct, percent |
//! | `sim/cockpit2/engine/indicators/N2_percent:n` | `ENGINE_N3:n` | A380's HP spool (N3) feeds X-Plane's generic "N2" slot, the same convention `engine_commands.rs` already uses for `ENGN_N2_` |
//! | `sim/cockpit2/engine/indicators/EGT_deg_cel:n` | `ENGINE_EGT:n` | direct, deg C |
//! | `sim/cockpit2/engine/indicators/fuel_flow_kg_sec:n` | `ENGINE_FUEL_DEMAND_KG_S:n` | already kg/s (unlike `ENGINE_FF:n`, which is kg/h) |
//! | `sim/cockpit2/autopilot/heading_dial_deg_mag_pilot` | `A32NX_AUTOPILOT_HEADING_SELECTED` | skipped while dashed (-1 sentinel) |
//! | `sim/cockpit2/autopilot/altitude_dial_ft` | `A32NX_FCU_AFS_DISPLAY_ALT_VALUE` | feet, written on change; a value from outside goes to the FCU ([`AltitudeDial`]) |
//! | `sim/aircraft/autopilot/alt_step_ft` | `XP_FCU_ALT_INCREMENT_FT` | 100 or 1000, written on change |
//! | `sim/cockpit2/autopilot/airspeed_dial_kts_mach` | `A32NX_AUTOPILOT_SPEED_SELECTED` | skipped while dashed (-1 sentinel) |
//! | `sim/cockpit2/autopilot/airspeed_is_mach` | `A32NX_FCU_AFS_DISPLAY_MACH_MODE` | direct, bool |
//! | `sim/cockpit2/autopilot/vvi_dial_fpm` | `A32NX_AUTOPILOT_VS_SELECTED` | 0 while in FPA mode (FlyByWire's own convention) |
//! | `sim/cockpit2/autopilot/fpa` | `A32NX_AUTOPILOT_FPA_SELECTED` | 0 while in VS mode |
//! | `sim/cockpit2/autopilot/trk_fpa` | `A32NX_TRK_FPA_MODE_ACTIVE` | direct, 0=HDG/VS 1=TRK/FPA (X-Plane's own enum matches FlyByWire's) |
//! | `sim/cockpit2/autopilot/flight_director_mode` | `A32NX_AUTOPILOT_1/2_ACTIVE`, `A32NX_FCU_FD_LIGHT_ON` | [`flight_director_mode`]: 1 with AP or FD, 0 otherwise (2 would engage X-Plane's own autopilot) |
//! | `sim/cockpit2/autopilot/autothrottle_enabled` | `A32NX_AUTOTHRUST_STATUS` | [`autothrottle_enum`]: -1 off, 0 armed or engaged (X-Plane's 1 would engage its own autothrottle and freeze the hardware throttle) |
//! | `sim/cockpit2/annunciators/plugin_master_warning` | `A32NX_MASTER_WARNING` | the SDK's plugin-owned trigger path, not the read-only `master_warning` itself |
//! | `sim/cockpit2/annunciators/plugin_master_caution` | `A32NX_MASTER_CAUTION` | ditto |
//!
//! One entry is not an X-Plane dataref: `XMLVAR_AirSpeedIsInMach` (an
//! MSFS/`Simplane`-shim local, `src/js/msfs/environment.js`) is written the
//! same way, from the same `A32NX_FCU_AFS_DISPLAY_MACH_MODE` read, for the
//! installed MFD/ND bundles' `Simplane.getAutoPilotMachModeActive()` calls
//! -- see [`update`].
//!
//! ## Skipped
//! - `sim/cockpit2/switches/*` (beacon/strobe/nav/landing/taxi lights, wiper
//!   switch), `sim/cockpit2/controls/gear_handle_down`,
//!   `flap_handle_request_ratio`, `speedbrake_ratio`,
//!   `sim/flight_controls/park_brake_*`, `sim/cockpit2/switches/door_open*`,
//!   `sim/cockpit2/radios/actuators/*` (com/nav frequencies, and the
//!   transponder code via `key_events.rs`'s `XPNDR_SET`): each already owned
//!   and actively read/written by `lights.rs`, `handling.rs`,
//!   `flight_controls.rs`, `key_events.rs`, `doors.rs` or `radios.rs`.
//!   Touching any of these here would race that module's own gating (e.g.
//!   `lights.rs`'s `GatedSwitch`) for no benefit — the state is already
//!   correct on those datarefs.
//! - `sim/cockpit2/fuel/fuel_quantity` and the other `fuel_*` indicators are
//!   marked **not writable** in `DataRefs.txt`; X-Plane derives them itself
//!   each frame from `sim/flightmodel/weight/m_fuel`, which `fuel.rs`
//!   already drives every tick. Writing here would be a no-op at best.
//! - `sim/cockpit2/autopilot/autopilot_on`, `autothrottle_on`,
//!   `autothrottle_arm`: all marked **not writable** — X-Plane computes them
//!   from its own (unused, since FlyByWire replaces it) autopilot state
//!   machine. Making X-Plane's own autopilot ever report "on" would need
//!   `sim/operation/override/override_autopilot`, a much bigger claim over
//!   X-Plane's own AP than a mirror module should take; flagged for the
//!   Study/AP-owning module to pick up if a specific add-on needs it.
//! - `sim/flightmodel2/lights/*`: all but two entries are **not writable**
//!   (X-Plane derives them from the exterior light switches, which
//!   `lights.rs` already drives correctly per its own module doc). The two
//!   writable ones (`beacon_brightness_ratio`, `strobe_brightness_ratio`)
//!   need `override_beacons_and_strobes`, which would hand this module (not
//!   `lights.rs`) the strobe flash timing X-Plane otherwise animates itself
//!   — a bigger claim than a mirror should take; left to `lights.rs` if it
//!   ever wants custom flash timing.
//! - `sim/cockpit2/electrical/GPU_generator_on/_amps/_volts`: already an
//!   input `efb.rs` reads (`efb.rs`'s `gpu_on`) as part of its own ground
//!   power start-state logic; writing it here would race that read.
//! - `sim/cockpit2/electrical/APU_generator_amps`: no FlyByWire simulator
//!   variable for APU generator current was found (only
//!   `ELEC_APU_GEN_n_SHAFT_POWER_DEMAND`, a power, and `_POTENTIAL`, a
//!   voltage); writing a value derived from those without a real load model
//!   would be exactly the faked value the debug brief forbids, so it is left
//!   unwritten.
//! - Legacy `sim/cockpit/warnings/annunciators/master_warning`/
//!   `master_caution` and `sim/cockpit/electrical/*`: X-Plane 12 keeps these
//!   pre-`cockpit2` aliases writable independently of `cockpit2`'s
//!   equivalents, but `plugin_master_warning`/`plugin_master_caution` above
//!   are the SDK-documented "writeable without override" path for exactly
//!   this purpose (`DataRefs.txt`'s own wording); driving the legacy family
//!   too would need `sim/operation/override/override_annunciators`, which
//!   claims *every* annunciator on the aircraft, not just these two.
//!
//! `on_ground`-only third-party tools (SimBrief loaders, flight trackers)
//! already work off `lib.rs`'s `mapping()` table (`TOTAL WEIGHT`,
//! `AIRSPEED INDICATED`, `SIM ON GROUND`, ...), which is why they are not
//! repeated here.

use std::sync::OnceLock;

use systems::simulation::{SimulatorReaderWriter, VariableRegistry};

use crate::xp::{DataRef, Xplm};
use crate::Vars;

/// X-Plane's dataref handles, looked up once. Kept as `usize` (not
/// [`DataRef`]/`*mut c_void`) purely so `OnceLock<Refs>` is `Sync`, the same
/// trick `xp.rs`'s `probe_terrain_y` uses for its probe handle.
struct Refs {
    n1_percent: Option<usize>,
    n2_percent: Option<usize>,
    egt_deg_cel: Option<usize>,
    fuel_flow_kg_sec: Option<usize>,
    heading_dial: Option<usize>,
    altitude_dial: Option<usize>,
    altitude_step: Option<usize>,
    airspeed_dial_mach: Option<usize>,
    airspeed_is_mach: Option<usize>,
    vvi_dial: Option<usize>,
    fpa: Option<usize>,
    trk_fpa: Option<usize>,
    flight_director_mode: Option<usize>,
    autothrottle_enabled: Option<usize>,
    plugin_master_warning: Option<usize>,
    plugin_master_caution: Option<usize>,
}

impl Refs {
    fn new(xplm: &Xplm) -> Self {
        let f = |n: &str| xplm.find(n).map(|d| d as usize);
        Self {
            n1_percent: f("sim/cockpit2/engine/indicators/N1_percent"),
            n2_percent: f("sim/cockpit2/engine/indicators/N2_percent"),
            egt_deg_cel: f("sim/cockpit2/engine/indicators/EGT_deg_cel"),
            fuel_flow_kg_sec: f("sim/cockpit2/engine/indicators/fuel_flow_kg_sec"),
            heading_dial: f("sim/cockpit2/autopilot/heading_dial_deg_mag_pilot"),
            altitude_dial: f("sim/cockpit2/autopilot/altitude_dial_ft"),
            altitude_step: f("sim/aircraft/autopilot/alt_step_ft"),
            airspeed_dial_mach: f("sim/cockpit2/autopilot/airspeed_dial_kts_mach"),
            airspeed_is_mach: f("sim/cockpit2/autopilot/airspeed_is_mach"),
            vvi_dial: f("sim/cockpit2/autopilot/vvi_dial_fpm"),
            fpa: f("sim/cockpit2/autopilot/fpa"),
            trk_fpa: f("sim/cockpit2/autopilot/trk_fpa"),
            flight_director_mode: f("sim/cockpit2/autopilot/flight_director_mode"),
            autothrottle_enabled: f("sim/cockpit2/autopilot/autothrottle_enabled"),
            plugin_master_warning: f("sim/cockpit2/annunciators/plugin_master_warning"),
            plugin_master_caution: f("sim/cockpit2/annunciators/plugin_master_caution"),
        }
    }
}

/// `Option<usize>` back to the raw dataref handle X-Plane's API wants.
fn dr(v: Option<usize>) -> Option<DataRef> {
    v.map(|p| p as DataRef)
}

/// A FlyByWire simulator variable by its full name, registering it if this
/// is the first read this tick (`Vars::get`/`Vars::add` are hash-map
/// lookups, so nothing here is cached across ticks).
fn v(vars: &mut Vars, name: impl Into<String>) -> f64 {
    let id = vars.get(name.into());
    vars.read(&id)
}

fn set_scalar(xplm: &Xplm, d: Option<DataRef>, value: f64) {
    if let Some(d) = d {
        xplm.set_f(d, value as f32);
    }
}

fn set_scalar_i(xplm: &Xplm, d: Option<DataRef>, value: i32) {
    if let Some(d) = d {
        xplm.set_i(d, value);
    }
}

fn set_at(xplm: &Xplm, d: Option<DataRef>, i: usize, value: f64) {
    if let Some(d) = d {
        xplm.set_vf_at(d, i, value as f32);
    }
}

fn set_at_i(xplm: &Xplm, d: Option<DataRef>, i: usize, value: i32) {
    if let Some(d) = d {
        xplm.set_vi_at(d, i, value);
    }
}


/// Two altitudes closer than this are the same setting: the dial is a `float`.
const SAME_ALTITUDE_FT: f64 = 0.5;

/// How many ticks the FCU gets to show an altitude it was handed before the
/// dial is put back to what it does show. The altitude goes PRIM, bus, FCU,
/// which takes a few ticks.
pub(crate) const FCU_ANSWER_TICKS: u8 = 10;

/// What [`AltitudeDial::step`] wants done this tick.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
struct AltitudeStep {
    /// Write this to X-Plane's dial.
    write: Option<f64>,
    /// Hand this to the FCU, as if it had been dialled there.
    select: Option<f64>,
}

/// Keeps X-Plane's altitude dial and the FCU's selected altitude on the same
/// value, whichever of the two was turned.
#[derive(Debug, Default)]
pub struct AltitudeDial {
    /// What the dial held after our last look; `None` until the first write.
    dial: Option<f64>,
    /// Ticks left for the FCU to answer an altitude handed to it.
    waiting: u8,
    /// The [`crate::spawn::epoch`] this state belongs to.
    epoch: u64,
    /// The last step written to `alt_step_ft`.
    increment: Option<f64>,
}

impl AltitudeDial {
    fn step(&mut self, fcu: f64, dial: f64, epoch: u64) -> AltitudeStep {
        let differ = |a: f64, b: f64| (a - b).abs() > SAME_ALTITUDE_FT;
        if self.epoch != epoch {
            // X-Plane sets the dial itself on a new flight; that is nobody turning it.
            *self = Self { epoch, ..Self::default() };
        }
        let mut out = AltitudeStep::default();
        match self.dial {
            Some(last) if dial.is_finite() && dial >= 0. && differ(dial, last) => {
                self.dial = Some(dial);
                self.waiting = FCU_ANSWER_TICKS;
                out.select = Some(dial);
            }
            Some(_) if self.waiting > 0 => self.waiting -= 1,
            Some(last) if !differ(fcu, last) => {}
            _ => {
                self.dial = Some(fcu);
                out.write = Some(fcu);
            }
        }
        out
    }

    /// The knob's step in feet, when it is not the one last written.
    fn new_increment(&mut self, feet: f64) -> Option<f64> {
        (feet > 0. && self.increment != Some(feet)).then(|| {
            self.increment = Some(feet);
            feet
        })
    }
}

/// FlyByWire's own "-1 means dashed" sentinel (`prim.rs`'s
/// `A32NX_AUTOPILOT_HEADING_SELECTED`/`_SPEED_SELECTED`) turned into an
/// `Option`, so a dashed FCU value is left unwritten instead of putting a
/// bogus -1 knots/degrees onto the dataref.
fn from_dash_sentinel(value: f64) -> Option<f64> {
    (value >= 0.).then_some(value)
}

/// `sim/cockpit2/autopilot/flight_director_mode` (0 off, 1 on) from FlyByWire's AP/FD engagement.
/// Never 2: that engages X-Plane's own autopilot servos, which FlyByWire keeps off.
fn flight_director_mode(ap_active: bool, fd_light_on: bool) -> i32 {
    (ap_active || fd_light_on) as i32
}

/// `sim/cockpit2/autopilot/autothrottle_enabled`'s enum, collapsed from
/// FlyByWire's own three-valued `A32NX_AUTOTHRUST_STATUS` (0 off, 1 armed,
/// 2 engaged+active — `prim.rs`'s own test comments) into X-Plane's coarser
/// -1/0 (hard off / armed): engaged also reads as armed, see below.
fn autothrottle_enum(status: f64) -> i32 {
    // Never 1+: that engages X-Plane's own speed-hold autothrottle, which takes the
    // throttle handle and stops the hardware throttle axis moving it (levers stuck in CL).
    if status >= 1.0 {
        0
    } else {
        -1
    }
}

fn bool_to_i(value: f64) -> i32 {
    (value != 0.) as i32
}

/// Runs once per tick, after the systems tick, so every FlyByWire value read
/// here is this tick's. See the module doc's table for the full mapping.
pub fn update(vars: &mut Vars, xplm: &Xplm, altitude: &mut AltitudeDial) {
    static REFS: OnceLock<Refs> = OnceLock::new();
    let r = REFS.get_or_init(|| Refs::new(xplm));

    // -- Engine indicators (N1/N2/EGT/FF), per engine 1..4 --------------
    for (i, n) in (1..=4usize).enumerate() {
        let n1 = v(vars, format!("ENGINE_N1:{n}"));
        // A380's HP spool (N3) is what `engine_commands.rs` already feeds
        // into X-Plane's generic "N2" physics slot (`ENGN_N2_`); this
        // module follows the same convention for the indicator dataref.
        let n3 = v(vars, format!("ENGINE_N3:{n}"));
        let egt = v(vars, format!("ENGINE_EGT:{n}"));
        let ff = v(vars, format!("ENGINE_FUEL_DEMAND_KG_S:{n}")); // already kg/s
        set_at(xplm, dr(r.n1_percent), i, n1);
        set_at(xplm, dr(r.n2_percent), i, n3);
        set_at(xplm, dr(r.egt_deg_cel), i, egt);
        set_at(xplm, dr(r.fuel_flow_kg_sec), i, ff);
    }

    // X-Plane's electrical state is left to lights.rs: writing FlyByWire's buses here starved X-Plane's own lights.

    // -- Autopilot / FCU -------------------------------------------------
    let ap1 = v(vars, "A32NX_AUTOPILOT_1_ACTIVE") != 0.;
    let ap2 = v(vars, "A32NX_AUTOPILOT_2_ACTIVE") != 0.;
    let fd_light = v(vars, "A32NX_FCU_FD_LIGHT_ON") != 0.;
    set_scalar_i(xplm, dr(r.flight_director_mode), flight_director_mode(ap1 || ap2, fd_light));

    if let Some(hdg) = from_dash_sentinel(v(vars, "A32NX_AUTOPILOT_HEADING_SELECTED")) {
        set_scalar(xplm, dr(r.heading_dial), hdg);
    }
    if let Some(d) = dr(r.altitude_dial) {
        let step = altitude.step(v(vars, "A32NX_FCU_AFS_DISPLAY_ALT_VALUE"), xplm.get_f(d) as f64, crate::spawn::epoch());
        if let Some(feet) = step.write {
            xplm.set_f(d, feet as f32);
        }
        if let Some(feet) = step.select {
            // `prim.rs` consumes it on the next tick.
            let pending = vars.get_unprefixed("XP_FCU_ALT_SET_PENDING".to_owned());
            vars.write(&pending, feet);
        }
    }
    let increment = vars.get_unprefixed("XP_FCU_ALT_INCREMENT_FT".to_owned());
    if let Some(feet) = altitude.new_increment(vars.read(&increment)) {
        set_scalar(xplm, dr(r.altitude_step), feet);
    }
    if let Some(spd) = from_dash_sentinel(v(vars, "A32NX_AUTOPILOT_SPEED_SELECTED")) {
        set_scalar(xplm, dr(r.airspeed_dial_mach), spd);
    }
    let mach_active = v(vars, "A32NX_FCU_AFS_DISPLAY_MACH_MODE") != 0.;
    set_scalar_i(xplm, dr(r.airspeed_is_mach), mach_active as i32);
    // Same boolean, mirrored onto the stock MSFS `XMLVAR_AirSpeedIsInMach`
    // local: no FlyByWire A380X behaviour, TS or Rust source writes it
    // anywhere (grepped the whole aircraft repo), but the installed MFD and
    // ND bundles still call the generic `Simplane.getAutoPilotMachModeActive()`
    // compatibility shim (`src/js/msfs/environment.js`), which reads it by
    // this exact name -- it would otherwise stay stuck at its unwritten-0
    // ("always knots") default forever (`js_bridge.rs`'s `VarsHost::read`
    // first-unwritten-read log). `register_named` (not `get`): this is a
    // pure local, never a simulator variable.
    let xmlvar_mach = vars.register_named("XMLVAR_AirSpeedIsInMach");
    SimulatorReaderWriter::write(vars, &xmlvar_mach, mach_active as u8 as f64);
    set_scalar(xplm, dr(r.vvi_dial), v(vars, "A32NX_AUTOPILOT_VS_SELECTED"));
    set_scalar(xplm, dr(r.fpa), v(vars, "A32NX_AUTOPILOT_FPA_SELECTED"));
    set_scalar_i(xplm, dr(r.trk_fpa), bool_to_i(v(vars, "A32NX_TRK_FPA_MODE_ACTIVE")));
    set_scalar_i(xplm, dr(r.autothrottle_enabled), autothrottle_enum(v(vars, "A32NX_AUTOTHRUST_STATUS")));

    // -- Annunciators ------------------------------------------------------
    set_scalar_i(xplm, dr(r.plugin_master_warning), bool_to_i(v(vars, "A32NX_MASTER_WARNING")));
    set_scalar_i(xplm, dr(r.plugin_master_caution), bool_to_i(v(vars, "A32NX_MASTER_CAUTION")));
}

#[cfg(test)]
mod tests {
    use super::*;


    #[test]
    fn dash_sentinel_hides_negative_values_only() {
        assert_eq!(from_dash_sentinel(-1.), None);
        assert_eq!(from_dash_sentinel(0.), Some(0.));
        assert_eq!(from_dash_sentinel(250.), Some(250.));
    }

    #[test]
    fn flight_director_mode_never_engages_xplanes_servos() {
        assert_eq!(flight_director_mode(false, false), 0);
        assert_eq!(flight_director_mode(false, true), 1);
        assert_eq!(flight_director_mode(true, false), 1, "AP must not engage X-Plane's own servos");
        assert_eq!(flight_director_mode(true, true), 1);
    }

    #[test]
    fn autothrottle_enum_matches_xplanes_coarser_scale() {
        assert_eq!(autothrottle_enum(0.), -1);
        assert_eq!(autothrottle_enum(1.), 0);
        assert_eq!(autothrottle_enum(2.), 0, "engaged must not engage X-Plane's own autothrottle");
        assert_eq!(autothrottle_enum(3.), 0);
    }

    #[test]
    fn bool_to_i_is_a_strict_nonzero_test() {
        assert_eq!(bool_to_i(0.), 0);
        assert_eq!(bool_to_i(1.), 1);
        assert_eq!(bool_to_i(-1.), 1, "FlyByWire's own bool simvars are only ever 0/1, but a stray nonzero should still read as on");
    }


    /// Runs the dial for `ticks` with an FCU that stays on `fcu`, applying
    /// what it writes; returns the dial and everything handed to the FCU.
    fn run(state: &mut AltitudeDial, fcu: f64, mut dial: f64, ticks: usize) -> (f64, Vec<f64>) {
        let mut selected = Vec::new();
        for _ in 0..ticks {
            let step = state.step(fcu, dial, 0);
            dial = step.write.unwrap_or(dial);
            selected.extend(step.select);
        }
        (dial, selected)
    }

    #[test]
    fn the_altitude_dial_is_written_once_per_change_and_not_held() {
        let mut a = AltitudeDial::default();
        let write = |feet| AltitudeStep { write: Some(feet), select: None };
        assert_eq!(a.step(4000., 0., 0), write(4000.), "the first look writes the FCU's altitude, whatever X-Plane had");
        assert_eq!(a.step(4000., 4000., 0), AltitudeStep::default(), "nothing changed, nothing written");
        assert_eq!(a.step(5000., 4000., 0), write(5000.), "the FCU was turned");
        assert_eq!(a.step(5000., 5000., 0), AltitudeStep::default());
    }

    #[test]
    fn an_altitude_from_outside_goes_to_the_fcu_once() {
        let mut a = AltitudeDial::default();
        a.step(4000., 4000., 0);
        assert_eq!(a.step(4000., 3900., 0), AltitudeStep { write: None, select: Some(3900.) });
        // Two ticks until the FCU shows it; the dial is not pulled back meanwhile.
        assert_eq!(run(&mut a, 4000., 3900., 2), (3900., vec![]));
        assert_eq!(run(&mut a, 3900., 3900., 50), (3900., vec![]));
        // Turned on before the FCU has answered: each value is handed over.
        assert_eq!(a.step(3900., 3800., 0).select, Some(3800.));
        assert_eq!(a.step(3900., 3700., 0).select, Some(3700.));
        assert_eq!(run(&mut a, 3700., 3700., 50), (3700., vec![]));
        // And the FCU's own knob still reaches the dial.
        assert_eq!(run(&mut a, 3800., 3700., 1), (3800., vec![]));
    }

    #[test]
    fn an_altitude_the_fcu_does_not_take_is_put_back() {
        let mut a = AltitudeDial::default();
        a.step(4000., 4000., 0);
        assert_eq!(a.step(4000., 3900., 0).select, Some(3900.));
        // An unpowered FCU, or one that rounds it back to 4000.
        assert_eq!(run(&mut a, 4000., 3900., 50), (4000., vec![]), "back on the FCU's altitude, asked only once");
        for junk in [f64::NAN, -100.] {
            assert_eq!(a.step(4000., junk, 0).select, None);
        }
    }

    #[test]
    fn a_new_flight_starts_from_the_fcu_and_not_from_x_planes_dial() {
        let mut a = AltitudeDial::default();
        a.step(4000., 4000., 0);
        assert_eq!(a.new_increment(100.), Some(100.));
        assert_eq!(a.new_increment(100.), None);
        assert_eq!(a.step(100., 0., 1), AltitudeStep { write: Some(100.), select: None });
        assert_eq!(a.new_increment(100.), Some(100.), "X-Plane may have reset the step too");
        assert_eq!(a.new_increment(1000.), Some(1000.));
        assert_eq!(a.new_increment(0.), None, "not published yet");
    }

    #[test]
    fn dr_round_trips_a_pointer_sized_handle() {
        let p: DataRef = 0x1234 as DataRef;
        assert_eq!(dr(Some(p as usize)), Some(p));
        assert_eq!(dr(None), None);
    }

    #[test]
    fn mach_mode_mirrors_onto_the_xmlvar_local_too() {
        // No FlyByWire A380X source writes L:XMLVAR_AirSpeedIsInMach, but
        // the installed MFD/ND bundles read it through the Simplane shim;
        // this module must keep it in step with the real FCU mach state.
        let xplm: &'static crate::xp::Xplm = Box::leak(Box::new(crate::xp::Xplm::dummy()));
        let mut vars = crate::Vars::new(xplm);
        let mach = vars.get("A32NX_FCU_AFS_DISPLAY_MACH_MODE".to_string());
        vars.write(&mach, 1.);
        update(&mut vars, xplm, &mut AltitudeDial::default());
        // (build fix, INT-P4) `register_named`, not `get`: the production
        // code writes this local via `vars.register_named("XMLVAR_
        // AirSpeedIsInMach")` (this file's own `update`, deliberately
        // unprefixed -- see that call site's own doc). `Vars::get` prefixes
        // any non-simulator-style name with `A32NX_` (`is_simulator_
        // variable` is false for this bare local name, since it has no
        // space), so it was reading back a different variable
        // ("A32NX_XMLVAR_AirSpeedIsInMach") than the one `update` actually
        // wrote to.
        let xmlvar = vars.register_named("XMLVAR_AirSpeedIsInMach");
        assert_eq!(vars.read(&xmlvar), 1.);
        vars.write(&mach, 0.);
        update(&mut vars, xplm, &mut AltitudeDial::default());
        assert_eq!(vars.read(&xmlvar), 0.);
    }
}
