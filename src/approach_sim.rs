//! The autothrust and the autopilot's altitude hold flying a point mass with a pitch axis: FlyByWire's PRIMs and
//! FADECs with the port's own engine.

use crate::afs_events::Event;
use crate::drag_match::WING_AREA_M2;
use crate::physics::engine::tests::isa_sea_level;
use crate::physics::engine::{idle_engine, Engine, EngineInputs, EngineOutputs};
use crate::pitch_power::{EXTRA_CM_PER_RAD, XPLANE_CM_PER_RAD};
use crate::prim::tests::Rig;

const KT: f64 = 0.514_444;
const G: f64 = 9.806_65;
const ALTITUDE_FT: f64 = 2_300.;
const GLIDE_DEG: f64 = 3.;

#[derive(Clone, Copy)]
struct Airframe {
    mass_kg: f64,
    /// Pitching moment per radian of incidence, of `q c / 2V`, of elevator and of stabiliser.
    cm_alpha: f64,
    cm_q: f64,
    cm_elev: f64,
    cm_ths: f64,
    /// Lift per radian.
    lift_slope: f64,
    /// Lift and drag coefficients at 5.1 degrees of incidence, and drag's slope per degree.
    cl: f64,
    cd: f64,
    cd_slope: f64,
    flaps_full: bool,
    /// The runway's elevation, feet, in the standard atmosphere.
    field_ft: f64,
}

impl Airframe {
    /// Temperature, K, pressure, Pa, and the density relative to sea level at the runway.
    fn air(&self) -> (f64, f64, f64) {
        let t = 288.15 - 0.001_981_2 * self.field_ft;
        let p = 101_325. * (t / 288.15).powf(5.255_88);
        (t, p, p / 101_325. * 288.15 / t)
    }

    /// Indicated over true airspeed.
    fn ias_per_tas(&self) -> f64 {
        self.air().2.sqrt()
    }

    fn engine_inputs(&self, airspeed: f64, target_n1: f64, dt: f64) -> EngineInputs {
        let (t, p, _) = self.air();
        EngineInputs { ambient_pressure_pa: p, ambient_temp_k: t, mach: airspeed / (340.3 * (t / 288.15).sqrt()), true_airspeed_m_s: airspeed, target_n1_corrected_pct: target_n1, dt_s: dt, ..isa_sea_level() }
    }
}

/// Landing configuration, matched to the 1 Hz approach lines of landings at KEWR 04L in X-Plane 12.4.5: the level
/// swings, the glide slope and the flares to -878 and -818 fpm. The elevator is X-Plane's own; the moment adds [`crate::pitch_power`].
/// The mass is X-Plane's own too: FlyByWire's figure was 62 t lower on the first two flights.
const LANDING: Airframe = Airframe { mass_kg: 392_800., cm_alpha: -1.7, cm_q: -8., cm_elev: -XPLANE_CM_PER_RAD, cm_ths: 1., lift_slope: 4.51, cl: 1.17, cd: 0.205, cd_slope: 0.0095, flaps_full: true, field_ft: 0. };

/// The same flight clean at 250 kt. It hardly moved in pitch there, so the pitch figures are the flaps' own, rounded.
const CLEAN: Airframe = Airframe { cm_alpha: -1.3, cm_q: -8., cm_elev: -XPLANE_CM_PER_RAD, lift_slope: 3.05, cl: 0.473, cd: 0.0296, cd_slope: 0.0034, flaps_full: false, ..LANDING };

const THRUST_ARM_M: f64 = 1.87;
const CHORD_M: f64 = 12.3;
const PITCH_GYRATION_M: f64 = 14.8;
const DT: f64 = 0.0315;

struct Level {
    rig: Rig,
    engine: Engine,
    out: EngineOutputs,
    a: Airframe,
    v: f64,
    gamma: f64,
    theta: f64,
    q: f64,
    alt_m: f64,
    elev: f64,
    ths: f64,
    cm0: f64,
    nz: f64,
    /// Specific force along the body axis, g, and pitch acceleration, rad/s2.
    nx: f64,
    q_dot: f64,
    trim_thrust_n: f64,
    /// Headwind and upward gust, m/s, and their noise.
    headwind: f64,
    gust_up: f64,
    noise: u64,
    /// Tailwind at height, m/s; two fifths of it are gone at the ground.
    tailwind: f64,
    /// Metres to the glide slope's foot and the ground's height there, above that foot's.
    terrain: &'static [(f64, f64)],
    /// Metres to the glide slope's foot; no ILS when `None`.
    to_go_m: Option<f64>,
    /// The glide slope is received within this distance.
    gs_range_m: f64,
    /// Lift gained at the runway, as a fraction, and pitching moment, both fading over 10 m of height.
    ground_lift: f64,
    ground_cm: f64,
    /// The radio altimeters' last word and its age.
    ra_ft: f32,
    ra_age_s: f64,
    /// The runway, once the landing is simulated past touchdown.
    ground: Option<Ground>,
    /// Flight steps per plugin frame, as under time acceleration, and those since the last frame.
    steps_a_frame: u32,
    steps: u32,
    /// X-Plane's ground speed multiplier (Alt-T): the aircraft moves this many times its own velocity.
    ground_speed: f64,
}

impl Level {
    fn new(ias_kt: f64, a: Airframe) -> Self {
        let mut rig = Rig::new(false, ias_kt as f32, ALTITUDE_FT as f32);
        rig.dt = DT;
        let mut engine = idle_engine();
        let mut out = EngineOutputs::default();
        let v = ias_kt * KT / a.ias_per_tas();
        let q = 0.6125 * a.air().2 * v * v * WING_AREA_M2;
        let alpha_deg = 5.1 + (a.mass_kg * G / q - a.cl) / a.lift_slope * 57.3f64;
        let trim_thrust_n = q * (a.cd + a.cd_slope * (alpha_deg - 5.1));
        let (mut lo, mut hi) = (20., 95.);
        for _ in 0..8 {
            let n1 = (lo + hi) / 2.;
            for _ in 0..600 {
                out = engine.step(&a.engine_inputs(v, n1, 0.05));
            }
            if 4. * out.net_thrust_n > trim_thrust_n { hi = n1 } else { lo = n1 }
        }
        rig.n1 = [out.n1_pct; 4];
        for n in 1..=2 {
            // SFCC system status word bit 21: CONF FULL.
            rig.vars.word(&format!("A32NX_SFCC_{n}_SLAT_FLAP_SYSTEM_STATUS_WORD"), if a.flaps_full { (1u32 << 20) as f32 } else { 0. });
        }
        rig.vars.word("A32NX_FQMS_GROSS_WEIGHT", a.mass_kg as f32);
        let mut f = Self { rig, engine, out, a, v, gamma: 0., theta: alpha_deg.to_radians(), q: 0., alt_m: ALTITUDE_FT * 0.3048, elev: 0., ths: 4., cm0: 0., nz: 1., nx: alpha_deg.to_radians().sin(), q_dot: 0., trim_thrust_n, headwind: 0., gust_up: 0., noise: 7, tailwind: 0., terrain: &[], to_go_m: None, gs_range_m: f64::INFINITY, ground_lift: 0., ground_cm: 0., ra_ft: ALTITUDE_FT as f32, ra_age_s: 0., ground: None, steps_a_frame: 1, steps: 0, ground_speed: 1. };
        f.cm0 = -f.moment(f.theta, 0.);
        f.rig.vars.set("A32NX_HYD_FINAL_THS_DEFLECTION", f.ths);
        // The computers settle on the trimmed aircraft before it is let go.
        for _ in 0..300 {
            f.publish(&[]);
        }
        f
    }

    /// Metres above the ground.
    fn height_m(&self) -> f64 {
        let (Some(d), Some(&first)) = (self.to_go_m, self.terrain.first()) else { return self.alt_m };
        let i = self.terrain.partition_point(|p| p.0 > d);
        let ground = match (i.checked_sub(1).map(|i| self.terrain[i]), self.terrain.get(i)) {
            (Some(a), Some(b)) => a.1 + (b.1 - a.1) * (a.0 - d) / (a.0 - b.0),
            (Some(a), None) => a.1,
            _ => first.1,
        };
        self.alt_m - ground
    }

    fn moment(&self, alpha: f64, q_rate: f64) -> f64 {
        let hat = CHORD_M / (2. * self.v);
        self.a.cm_alpha * alpha + self.a.cm_q * q_rate * hat + (self.a.cm_elev - EXTRA_CM_PER_RAD) * self.elev.to_radians() + self.a.cm_ths * self.ths.to_radians() + self.cm0 + self.ground_cm * (-self.height_m() / 10.).exp()
    }

    fn step(&mut self, events: &[Event]) {
        let levers_idle = self.ground.as_ref().is_some_and(|g| g.levers_idle);
        let thrust = 4. * self.out.net_thrust_n * if levers_idle { 0.4 } else { 1. };
        let w = self.a.mass_kg * G;
        let height_m = self.height_m();
        if self.tailwind != 0. {
            self.headwind = -self.tailwind * (0.6 + 0.4 * (height_m / 25.).clamp(0., 1.));
        }
        let airspeed = self.v + self.headwind;
        let qs = 0.6125 * self.a.air().2 * airspeed * airspeed * WING_AREA_M2;
        let alpha = self.theta - self.gamma + self.gust_up / airspeed;
        let ad = alpha.to_degrees();
        let cl = (self.a.cl + self.a.lift_slope * (ad - 5.1) / 57.3) * (1. + self.ground_lift * (-height_m / 10.).exp());
        let cd = self.a.cd + self.a.cd_slope * (ad - 5.1);
        let spoilers = self.ground.as_ref().map_or(0., |g| g.spoilers);
        let (cl, cd) = (cl * (1. - 0.7 * spoilers), cd + 0.08 * spoilers);
        let (load, gear_moment, drag) = self.ground.as_mut().map_or((0., 0., 0.), |g| g.gear(height_m, self.v * self.gamma.sin(), self.theta, self.q));
        let normal = qs * cl + thrust * alpha.sin() + load;
        self.nz = normal / w;
        self.nx = (thrust - qs * cd * alpha.cos() + qs * cl * alpha.sin()) / w;
        let gamma_dot = (normal - w * self.gamma.cos()) / (self.a.mass_kg * self.v);
        self.v += ((thrust * alpha.cos() - qs * cd - drag) / self.a.mass_kg - G * self.gamma.sin()) * DT;
        let m = qs * CHORD_M * self.moment(alpha, self.q) + (thrust - self.trim_thrust_n) * THRUST_ARM_M + gear_moment;
        self.q_dot = m / (self.a.mass_kg * PITCH_GYRATION_M.powi(2));
        self.q += self.q_dot * DT;
        self.theta += self.q * DT;
        self.gamma += gamma_dot * DT;
        self.alt_m += self.ground_speed * self.v * self.gamma.sin() * DT;
        if let Some(d) = &mut self.to_go_m {
            *d -= self.v * DT;
        }
        if self.ground.is_some() {
            self.roll_out(qs);
        }
        self.publish(events);
        let target = self.rig.fadec_out[0].output.N1_c_percent;
        self.out = self.engine.step(&self.a.engine_inputs(airspeed, target, DT));
        let vars = &mut self.rig.vars;
        let order = vars.value("A32NX_LEFT_OUTBOARD_ELEV_GREEN_COMMANDED_POSITION");
        self.elev += ((order - self.elev) * DT / 0.1).clamp(-30. * DT, 30. * DT);
        let circuit = if vars.value("A32NX_THS_GREEN_SERVO_SOLENOID_ENERGIZED") == 1. { "GREEN" } else { "YELLOW" };
        let ths = -vars.value(&format!("A32NX_THS_{circuit}_COMMANDED_POSITION"));
        self.ths += (ths - self.ths).clamp(-0.3 * DT, 0.3 * DT);
        vars.set("A32NX_HYD_FINAL_THS_DEFLECTION", self.ths);
        for side in ["LEFT", "RIGHT"] {
            for part in ["OUTWARD", "INWARD"] {
                vars.set(&format!("A32NX_HYD_ELEV_{side}_{part}_DEFLECTION"), (20. - self.elev) / 50.);
            }
        }
    }

    fn publish(&mut self, events: &[Event]) {
        let ad = (self.theta - self.gamma).to_degrees();
        let tas = ((self.v + self.headwind) / KT) as f32;
        let (ias, height_ft) = (tas * self.a.ias_per_tas() as f32, (self.height_m() / 0.3048) as f32);
        let alt_ft = (self.alt_m / 0.3048) as f32 + self.a.field_ft as f32;
        let q_deg = self.q.to_degrees();
        let mach = tas / (661.47 * (self.a.air().0 / 288.15).sqrt() as f32);
        self.ra_age_s += DT;
        if self.ra_age_s >= 0.08 {
            (self.ra_ft, self.ra_age_s) = (height_ft, self.ra_age_s - 0.08);
        }
        let ra_ft = self.ra_ft;
        let vars = &mut self.rig.vars;
        if let Some(d) = self.to_go_m {
            for (name, value) in [("NAV HAS LOCALIZER:3", 1.), ("NAV HAS GLIDE SLOPE:3", (d <= self.gs_range_m) as u8 as f64), ("NAV HAS DME:3", 1.), ("NAV DME:3", d / 1852. + 1.5), ("NAV RAW GLIDE SLOPE:3", GLIDE_DEG), ("NAV GLIDE SLOPE ERROR:3", (self.alt_m.atan2(d).to_degrees() - GLIDE_DEG).clamp(-1., 1.))] {
                vars.set(name, value);
            }
        }
        for n in 1..=3 {
            for (name, value) in [("COMPUTED_AIRSPEED", ias), ("TRUE_AIRSPEED", tas), ("ALTITUDE", alt_ft), ("BARO_CORRECTED_ALTITUDE_1", alt_ft), ("BARO_CORRECTED_ALTITUDE_2", alt_ft), ("ANGLE_OF_ATTACK", ad as f32), ("MACH", mach)] {
                vars.word(&format!("A32NX_ADIRS_ADR_{n}_{name}"), value);
            }
            let vs = (self.ground_speed * self.v * self.gamma.sin() * 196.85) as f32;
            vars.word(&format!("A32NX_ADIRS_ADR_{n}_BAROMETRIC_VERTICAL_SPEED"), vs);
            for (name, value) in [("GROUND_SPEED", (self.v / KT) as f32), ("PITCH", self.theta.to_degrees() as f32), ("VERTICAL_SPEED", vs), ("FLIGHT_PATH_ANGLE", self.gamma.to_degrees() as f32), ("BODY_NORMAL_ACC", (self.nz * ad.to_radians().cos()) as f32), ("BODY_LONGITUDINAL_ACC", self.nx as f32), ("BODY_PITCH_RATE", q_deg as f32), ("PITCH_ATT_RATE", q_deg as f32)] {
                vars.word(&format!("A32NX_ADIRS_IR_{n}_{name}"), value);
            }
            vars.word(&format!("A32NX_RA_{n}_RADIO_ALTITUDE"), ra_ft);
        }
        self.rig.dt = DT * self.steps_a_frame as f64;
        self.rig.readings.nz_g = self.nz;
        self.rig.readings.h_ind_ft = alt_ft as f64;
        self.rig.readings.h_radio_ft = height_ft as f64;
        self.rig.readings.body_rotation_velocity_rad_s = (-self.q, 0., 0.);
        self.rig.readings.body_rotation_acceleration_rad_s2 = (-self.q_dot, 0., 0.);
        self.rig.ias = ias as f64;
        self.rig.n1 = [self.out.n1_pct; 4];
        self.steps += 1;
        if self.steps >= self.steps_a_frame || !events.is_empty() {
            self.steps = 0;
            self.rig.tick(events);
        }
    }

    fn gaussian(&mut self) -> f64 {
        let mut s = 0.;
        for _ in 0..12 {
            self.noise = self.noise.wrapping_mul(6364136223846793005).wrapping_add(1442695040888963407);
            s += (self.noise >> 11) as f64 / (1u64 << 53) as f64;
        }
        s - 6.
    }

    /// Autopilot 1 in altitude hold with the autothrust on `speed_kt`, 20 s on.
    fn holding(ias_kt: f64, speed_kt: f64, a: Airframe) -> Self {
        let mut f = Self::new(ias_kt, a);
        f.step(&[Event::FcuAltSet(ALTITUDE_FT + a.field_ft), Event::FcuHdgSet(0.), Event::FcuHdgPull, Event::FcuSpdSet(speed_kt), Event::FcuSpdPull, Event::FcuFdPush, Event::FcuAp1Push, Event::FcuAthrPush]);
        f.run(5., false);
        f.step(&[Event::FcuAltButtonPush]);
        f.run(15., false);
        assert_eq!(f.rig.vars.value("A32NX_FMA_VERTICAL_MODE"), 10., "ALT");
        assert_eq!(f.rig.vars.value("A32NX_AUTOTHRUST_STATUS"), 2.);
        f
    }

    fn run(&mut self, seconds: f64, gusts: bool) -> Swing {
        let mut s = Swing { vs_fpm: 0., n1: (100., 0.), ias_kt: (999., 0.) };
        for _ in 0..(seconds / DT) as usize {
            if gusts {
                self.headwind += -self.headwind * DT / 2. + self.gaussian() * 1.2 * DT.sqrt();
                self.gust_up += -self.gust_up * DT / 0.7 + self.gaussian() * 0.8 * DT.sqrt();
            }
            self.step(&[]);
            let (n1, ias) = (self.out.n1_pct, (self.v + self.headwind) / KT);
            s.vs_fpm = s.vs_fpm.max((self.v * self.gamma.sin() * 196.85).abs());
            s.n1 = (s.n1.0.min(n1), s.n1.1.max(n1));
            s.ias_kt = (s.ias_kt.0.min(ias), s.ias_kt.1.max(ias));
        }
        s
    }
}

/// The extremes of one run.
#[derive(Debug)]
struct Swing {
    vs_fpm: f64,
    n1: (f64, f64),
    ias_kt: (f64, f64),
}

/// A swing of the logged size must die out. With FlyByWire's own gains and X-Plane's elevator alone it did not: N1 went
/// 52 to 72 for good. With the tail's full power ([`crate::pitch_power`]) their 0.35 does, and half their N1 per g.
#[test]
fn altitude_hold_and_autothrust_do_not_keep_each_other_swinging() {
    let mut f = Level::holding(146., 146., LANDING);
    f.gamma += 0.07;
    let first = f.run(30., false);
    f.run(60., false);
    let last = f.run(30., false);
    println!("landing: {first:?} then {last:?}");
    assert!(first.vs_fpm > 900.);
    assert!(last.vs_fpm < 200., "{last:?}");
    assert!(last.n1.1 - last.n1.0 < 5., "{last:?}");
}

#[test]
fn the_autothrust_still_holds_and_captures_a_speed() {
    let mut f = Level::holding(150., 140., LANDING);
    let capture = f.run(60., false);
    let held = f.run(20., false);
    println!("150 to 140 kt: {capture:?}, held {held:?}");
    assert!(capture.ias_kt.0 > 137., "{capture:?}");
    assert!((held.ias_kt.0 - 140.).abs() < 1.5 && (held.ias_kt.1 - 140.).abs() < 1.5, "{held:?}");

    let mut f = Level::holding(146., 146., LANDING);
    let gusts = f.run(90., true);
    println!("gusts: {gusts:?}");
    assert!(gusts.ias_kt.0 > 134. && gusts.ias_kt.1 < 158., "{gusts:?}");
}

/// CLB and DES with the FCU altitude set beyond an FMS constraint: the PFD's target is the constraint (magenta, sent valid
/// by the PRIM), the aircraft levels at it in ALT CST, and past the fix the FCU altitude is back (cyan) and the climb or
/// descent carries on by itself.
#[test]
fn climb_and_descent_level_at_a_constraint_shown_on_the_pfd_and_resume_after_it() {
    for (phase, managed, selected, constraint, armed) in [(2., 22., 35_000., 3_300., 4.), (4., 23., 1_000., 1_700., 8.)] {
        let mut f = Level::holding(250., 250., CLEAN);
        for (name, value) in [("A32NX_FMGC_FLIGHT_PHASE", phase), ("A32NX_FM_VERTICAL_PROFILE_AVAIL", 1.), ("A32NX_FM_LATERAL_FLIGHTPLAN_AVAIL", 1.), ("A32NX_FM1_NAV_CAPTURE_CONDITION", 1.), ("A32NX_FG_ALTITUDE_CONSTRAINT", constraint), ("A32NX_FG_REQUESTED_VERTICAL_MODE", 5.), ("A32NX_FG_TARGET_VERTICAL_SPEED", -500.)] {
            f.rig.vars.set(name, value);
        }
        // What the PFD shows as its altitude target, and whether as a constraint (AltitudeIndicator.tsx, useAltConstraint).
        let shown = |f: &mut Level| {
            let word = |f: &mut Level, name: &str| crate::prim::from_simvar(f.rig.vars.value(&format!("A32NX_PRIM_1_{name}")));
            let limit = word(f, "FM_ALTITUDE_CONSTRAINT");
            if limit.SSM == 3 { (limit.Data as f64, true) } else { (word(f, "SELECTED_ALTITUDE").Data as f64, false) }
        };
        let mode = |f: &mut Level| f.rig.vars.value("A32NX_FMA_VERTICAL_MODE");
        f.step(&[Event::FcuHdgPush, Event::FcuAltSet(selected)]);
        f.run(3., false);
        assert_eq!(f.rig.vars.value("A32NX_FMA_LATERAL_MODE"), 20., "NAV");
        f.step(&[Event::FcuAltPush]);
        f.run(2., false);
        assert_eq!((mode(&mut f), shown(&mut f)), (managed, (constraint, true)));
        f.run(120., false);
        assert_eq!((mode(&mut f), shown(&mut f)), (20., (constraint, true)), "ALT CST");
        assert_eq!(f.rig.vars.value("A32NX_FMA_VERTICAL_ARMED") as i32 & 12, armed as i32);
        assert!((f.alt_m / 0.3048 - constraint).abs() < 60., "{:.0} ft", f.alt_m / 0.3048);
        f.rig.vars.set("A32NX_FG_ALTITUDE_CONSTRAINT", 0.);
        f.run(20., false);
        assert_eq!((mode(&mut f), shown(&mut f)), (managed, (selected, false)), "on again by itself");
        assert!((f.alt_m / 0.3048 - constraint) * (selected - constraint).signum() > 60., "{:.0} ft", f.alt_m / 0.3048);
    }
}

/// KMIA to KDEN, 27 December 2026: passing the waypoint while its altitude was still being captured dropped DES to V/S.
/// Turning the FCU's altitude in a capture still does that.
#[test]
fn passing_a_constraint_during_its_capture_resumes_climb_or_descent() {
    for (phase, managed, selected, constraint, next) in [(2., 22., 35_000., 3_300., 5_000.), (4., 23., 500., 1_900., 1_000.), (4., 23., 500., 1_900., 0.)] {
        let mut f = Level::holding(250., 250., CLEAN);
        for (name, value) in [("A32NX_FMGC_FLIGHT_PHASE", phase), ("A32NX_FM_VERTICAL_PROFILE_AVAIL", 1.), ("A32NX_FM_LATERAL_FLIGHTPLAN_AVAIL", 1.), ("A32NX_FM1_NAV_CAPTURE_CONDITION", 1.), ("A32NX_FG_ALTITUDE_CONSTRAINT", constraint), ("A32NX_FG_REQUESTED_VERTICAL_MODE", 5.), ("A32NX_FG_TARGET_VERTICAL_SPEED", -1000.)] {
            f.rig.vars.set(name, value);
        }
        let mode = |f: &mut Level| f.rig.vars.value("A32NX_FMA_VERTICAL_MODE");
        f.step(&[Event::FcuHdgPush, Event::FcuAltSet(selected)]);
        f.run(3., false);
        f.step(&[Event::FcuAltPush]);
        for _ in 0..(120. / DT) as usize {
            if mode(&mut f) == 21. {
                break;
            }
            f.step(&[]);
        }
        assert_eq!(mode(&mut f), 21., "ALT CST*");
        f.run(1., false);
        f.rig.vars.set("A32NX_FG_ALTITUDE_CONSTRAINT", next);
        for _ in 0..(10. / DT) as usize {
            f.step(&[]);
            assert_ne!(mode(&mut f), 14., "V/S");
        }
        assert_eq!(mode(&mut f), managed, "on by itself from {constraint} to {next}");
    }
    let mut f = Level::holding(250., 250., CLEAN);
    f.step(&[Event::FcuAltSet(3_500.)]);
    f.step(&[Event::FcuAltPull]);
    for _ in 0..(120. / DT) as usize {
        if f.rig.vars.value("A32NX_FMA_VERTICAL_MODE") == 11. {
            break;
        }
        f.step(&[]);
    }
    assert_eq!(f.rig.vars.value("A32NX_FMA_VERTICAL_MODE"), 11., "ALT*");
    f.step(&[Event::FcuAltSet(10_000.)]);
    f.run(1., false);
    assert_eq!(f.rig.vars.value("A32NX_FMA_VERTICAL_MODE"), 14., "V/S");
}

#[test]
fn the_autothrust_is_steady_clean() {
    for ias_kt in [250., 320.] {
        let mut f = Level::holding(ias_kt, ias_kt, CLEAN);
        f.gamma += 0.04;
        let first = f.run(30., false);
        f.run(30., false);
        let last = f.run(30., false);
        println!("clean: {first:?} then {last:?}");
        assert!(last.vs_fpm < 100. && last.n1.1 - last.n1.0 < 3., "{last:?}");
        assert!((last.ias_kt.0 - ias_kt).abs() < 2. && (last.ias_kt.1 - ias_kt).abs() < 2., "{last:?}");
    }
}

/// Level below the glide slope with APPR armed: received all along, or appearing 0.8 degrees above the aircraft (KEWR
/// 04L, 27 December 2026: G/S captured at once and left 2,430 ft 3 NM early), it is captured at the beam only.
#[test]
fn the_glide_slope_is_captured_at_the_beam_from_below() {
    std::thread::scope(|s| {
        for gs_range_m in [f64::INFINITY, 18_100.] {
            s.spawn(move || {
                let mut f = Level::holding(142., 142., LANDING);
                f.gs_range_m = gs_range_m;
                f.to_go_m = Some(19_000.);
                f.run(2., false);
                f.step(&[Event::FcuApprPush]);
                let deviation = |f: &Level| f.alt_m.atan2(f.to_go_m.unwrap()).to_degrees() - GLIDE_DEG;
                while f.rig.vars.value("A32NX_FMA_VERTICAL_MODE") == 10. && deviation(&f) < 0.5 {
                    f.step(&[]);
                }
                println!("received within {gs_range_m} m: captured at {:.2} deg, {:.0} ft", deviation(&f), f.alt_m / 0.3048);
                assert_eq!(f.rig.vars.value("A32NX_FMA_VERTICAL_MODE"), 30., "G/S*");
                assert!(deviation(&f).abs() < 0.14, "{:.2} deg", deviation(&f));
                f.run(60., false);
                assert!(deviation(&f).abs() < 0.1, "tracking: {:.2} deg", deviation(&f));
            });
        }
    });
}

/// Autopilot 1 down the ILS to the runway: the vertical speeds from 1,000 ft to the flare, and the flare.
fn autoland(ias_kt: f64, ground_lift: f64, a: Airframe) {
    let (glide, highest, touchdown) = autoland_at(ias_kt, ground_lift, -0.12, a, 0., &[]);
    assert!(glide.1 - glide.0 < 150., "{glide:?}");
    assert!(highest < -50., "floated: {highest}");
    assert!((-400. ..-100.).contains(&touchdown), "{touchdown}");
}

/// [`autoland`] with a tailwind and ground that is not level: the glide's vertical speeds, the flare's highest and the last one.
fn autoland_at(ias_kt: f64, ground_lift: f64, ground_cm: f64, a: Airframe, tailwind_kt: f64, terrain: &'static [(f64, f64)]) -> ((f64, f64), f64, f64) {
    let mut f = Level::holding(ias_kt, ias_kt, a);
    f.v += tailwind_kt * KT;
    f.tailwind = tailwind_kt * KT;
    (f.ground_lift, f.ground_cm) = (ground_lift, ground_cm);
    f.to_go_m = Some((f.alt_m + 90.) / GLIDE_DEG.to_radians().tan());
    f.terrain = terrain;
    f.run(2., false);
    f.step(&[Event::FcuApprPush]);
    let (mut glide, mut highest, mut alpha, mut flared) = ((0f64, -9999f64), -9999f64, 0f64, false);
    for _ in 0..(300. / DT) as usize {
        f.step(&[]);
        let (h, vs) = (f.height_m() / 0.3048, f.v * f.gamma.sin() * 196.85);
        flared |= f.rig.vars.value("A32NX_FMA_LATERAL_MODE") == 33.;
        if flared {
            highest = highest.max(vs);
            alpha = alpha.max((f.theta - f.gamma).to_degrees());
        } else if h < 1_000. {
            glide = (glide.0.min(vs), glide.1.max(vs));
        }
        if h <= 0. {
            break;
        }
    }
    let touchdown = f.v * f.gamma.sin() * 196.85;
    println!("{ias_kt} kt, ground lift {ground_lift}, cm_alpha {}, cm_elev {}: glide {glide:?}, flare up to {highest:.0} fpm and {alpha:.1} deg, touchdown {touchdown:.0} fpm at {:.0} kt, {:.0} m on", a.cm_alpha, a.cm_elev, f.v / KT, -f.to_go_m.unwrap());
    assert!(flared && f.height_m() <= 0.);
    assert_eq!(f.rig.vars.value("A32NX_AUTOPILOT_1_ACTIVE"), 1.);
    assert!(alpha < 12.5, "near alpha max: {alpha}");
    (glide, highest, touchdown)
}

/// Two tenths of a knot apart, the flare engages at another point between two radio altimeter samples. Before
/// `RaSmoother` that alone moved the touchdown between -850 fpm and a balloon.
#[test]
fn the_autopilot_flies_a_steady_glide_slope_and_flares() {
    std::thread::scope(|s| {
        for ias_kt in [137., 141.8, 142., 142.2, 148.] {
            s.spawn(move || for ground_lift in [0.05, 0.1, 0.2] { autoland(ias_kt, ground_lift, LANDING) });
        }
        // The centre of gravity about 6 % of the chord aft and forward, an elevator a third weaker and stronger, light.
        for a in [Airframe { cm_alpha: -1.4, ..LANDING }, Airframe { cm_alpha: -2., ..LANDING }, Airframe { cm_elev: -0.04, ..LANDING }, Airframe { cm_elev: -0.52, ..LANDING }, Airframe { mass_kg: 340_000., cl: 1.04, ..LANDING }] {
            s.spawn(move || autoland(142., 0.1, a));
        }
    });
}

/// TOGA at `toga_ft` on the ILS or in the flare with 4,000 ft selected and a 2,500 ft limit in the missed approach that
/// goes 20 s after the aircraft levels at it. The FMS's side is played here: the go-around phase on SRS, green dot as the
/// managed speed, thrust reduction and acceleration at 1,500 ft. The flaps come up over 20 s, by a quarter of the way.
fn go_around(toga_ft: f64, airframe: Airframe) {
    const GREEN_DOT: f64 = 210.;
    const LIMIT_FT: f64 = 2_500.;
    let mut f = Level::holding(142., 142., airframe);
    (f.ground_lift, f.ground_cm) = (0.1, -0.12);
    f.to_go_m = Some((f.alt_m + 90.) / GLIDE_DEG.to_radians().tan());
    for (name, value) in [("A32NX_FMGC_FLIGHT_PHASE", 5.), ("A32NX_SPEEDS_VAPP", 142.), ("A32NX_SPEEDS_MANAGED_PFD", 142.), ("A32NX_FM_LATERAL_FLIGHTPLAN_AVAIL", 1.), ("A32NX_FM_VERTICAL_PROFILE_AVAIL", 1.), ("AIRLINER_V2_SPEED", 150.)] {
        f.rig.vars.set(name, value);
    }
    f.run(2., false);
    f.step(&[Event::FcuSpdPush, Event::FcuApprPush]);
    f.step(&[Event::FcuAp2Push]);
    while f.alt_m / 0.3048 > 900. {
        f.step(&[]);
    }
    f.step(&[Event::FcuAltSet(4_000.)]);
    while f.alt_m / 0.3048 > toga_ft {
        f.step(&[]);
    }

    let levers = |f: &mut Level, tla: f64| (1..=4).for_each(|n| f.rig.vars.set(&format!("A32NX_AUTOTHRUST_TLA:{n}"), tla));
    let altitude = |v: f64| crate::prim::to_simvar(crate::fbw_types::BaseArinc429 { SSM: 3, Data: v as f32 });
    levers(&mut f, 45.);
    let (landing, mut modes) = (f.a, Vec::new());
    let (mut lowest, mut swing, mut climb_at, mut levelled_at) = (f64::INFINITY, 0f64, None, None);
    for tick in 0..(260. / DT) as usize {
        let t = tick as f64 * DT;
        f.step(&[]);
        let (h, vertical) = (f.alt_m / 0.3048, f.rig.vars.value("A32NX_FMA_VERTICAL_MODE"));
        if f.alt_m < 0. {
            (f.alt_m, f.gamma) = (0., f.gamma.max(0.));
        }
        if t > 0.5 && modes.last() != Some(&vertical) {
            modes.push(vertical);
        }
        if t > 1. && t < 1. + DT {
            let v = &mut f.rig.vars;
            assert_eq!([v.value("A32NX_FMA_VERTICAL_MODE"), v.value("A32NX_FMA_LATERAL_MODE"), v.value("A32NX_AUTOTHRUST_MODE")], [41., 50., 1.], "SRS, GA TRK, MAN TOGA");
        }
        if vertical == 41. && f.rig.vars.value("A32NX_FMGC_FLIGHT_PHASE") == 5. {
            for (name, value) in [("A32NX_FMGC_FLIGHT_PHASE", 6.), ("A32NX_SPEEDS_MANAGED_PFD", GREEN_DOT), ("A32NX_FM1_ACC_ALT", altitude(1_500.)), ("A32NX_FM1_THR_RED_ALT", altitude(1_500.)), ("A32NX_FG_ALTITUDE_CONSTRAINT", LIMIT_FT)] {
                f.rig.vars.set(name, value);
            }
        }
        if t > 15. {
            f.rig.vars.set("A32NX_FM1_NAV_CAPTURE_CONDITION", 1.);
        }
        if t > 5. && climb_at.is_none() && f.rig.vars.value("A32NX_AUTOTHRUST_MODE_MESSAGE") == 3. {
            climb_at = Some(t);
        }
        if climb_at.is_some_and(|at| t > at + 3.) {
            levers(&mut f, 25.);
        }
        if vertical == 20. && levelled_at.is_none() {
            levelled_at = Some(t);
            assert!((h - LIMIT_FT).abs() < 150., "levelled at {h:.0} ft");
        }
        if levelled_at.is_some_and(|at| t > at + 20.) {
            f.rig.vars.set("A32NX_FG_ALTITUDE_CONSTRAINT", 0.);
        }
        let flaps = 1. - 0.25 * ((t - 3.) / 20.).clamp(0., 1.);
        let between = |landing: f64, clean: f64| clean + (landing - clean) * flaps;
        f.a.cl = between(landing.cl, CLEAN.cl);
        f.a.cd = between(landing.cd, CLEAN.cd);
        f.a.cd_slope = between(landing.cd_slope, CLEAN.cd_slope);
        f.a.lift_slope = between(landing.lift_slope, CLEAN.lift_slope);
        let detent = if t < 3. { 20 } else { 19 };
        for n in 1..=2 {
            f.rig.vars.word(&format!("A32NX_SFCC_{n}_SLAT_FLAP_SYSTEM_STATUS_WORD"), (1u32 << detent) as f32);
        }
        lowest = lowest.min(h);
        if t > 15. && vertical == 41. {
            swing = swing.max(f.q.to_degrees().abs());
        }
    }
    let h = f.alt_m / 0.3048;
    println!("TOGA at {toga_ft:.0} ft: lowest {lowest:.0} ft, pitch rate on SRS up to {swing:.2} deg/s, modes {modes:?}, ends at {h:.0} ft");
    assert_eq!(f.rig.vars.value("A32NX_AUTOPILOT_1_ACTIVE"), 1.);
    assert_eq!(f.rig.vars.value("A32NX_FMA_LATERAL_MODE"), 20.);
    assert!(lowest > toga_ft - 60., "sank to {lowest:.0} ft");
    assert!(swing < 1.5, "pitch swings at {swing:.2} deg/s");
    // The 10 between 20 and 22 is the moment the limit goes, before CLB takes over.
    assert_eq!(modes, [41., 22., 21., 20., 10., 22., 11., 10.], "SRS, CLB, level at the limit, CLB, level at the selected altitude");
    assert!((h - 4_000.).abs() < 100., "{h:.0} ft");
}

#[test]
fn a_go_around_climbs_steadily_to_the_missed_approach_altitude() {
    std::thread::scope(|s| {
        for toga_ft in [400., 100., 30., 5.] {
            s.spawn(move || go_around(toga_ft, LANDING));
        }
        for a in [Airframe { cm_alpha: -1.4, ..LANDING }, Airframe { cm_alpha: -2., ..LANDING }] {
            s.spawn(move || go_around(100., a));
        }
    });
}

/// Main and nose gear distances from the centre of gravity.
const MAIN_ARM_M: f64 = 2.2;
const NOSE_ARM_M: f64 = 28.;

/// The landing gear on a runway pointing to 000. The gear, tyre, brake and
/// spoiler strengths are estimates, not X-Plane's: good for what the
/// computers order, not for how hard the aircraft bounces or how well it
/// tracks.
#[derive(Default)]
struct Ground {
    levers_idle: bool,
    armed: bool,
    brake: f64,
    spoilers: f64,
    /// Gear loads.
    main_n: f64,
    nose_n: f64,
    /// Metres right of the centerline, heading (rad), side speed, yaw rate.
    y: f64,
    psi: f64,
    vy: f64,
    r: f64,
    rudder: f64,
    nws: f64,
}
impl Ground {
    /// The gear's lift, pitching moment and drag.
    fn gear(&mut self, alt: f64, vz: f64, theta: f64, q: f64) -> (f64, f64, f64) {
        let leg = |h: f64, rate: f64, k: f64, c: f64| if h < 0. { (-h * k - rate * c).max(0.) } else { 0. };
        self.main_n = leg(alt - MAIN_ARM_M * theta, vz - MAIN_ARM_M * q, 1.2e7, 1.1e6);
        self.nose_n = leg(alt + NOSE_ARM_M * theta, vz + NOSE_ARM_M * q, 1.4e6, 2.5e5);
        let n = self.main_n + self.nose_n;
        let drag = 0.02 * n + self.brake * self.main_n / G;
        (n, NOSE_ARM_M * self.nose_n - MAIN_ARM_M * self.main_n - 5. * drag, drag)
    }
}

impl Level {
    /// The yaw and sideways motion, and the ground signals the PRIMs read.
    fn roll_out(&mut self, qs: f64) {
        let (v, m, dist) = (self.v, self.a.mass_kg, self.to_go_m.unwrap() + 3_300.);
        let g = self.ground.as_mut().unwrap();
        let vars = &mut self.rig.vars;
        let main = g.main_n > 1e5;
        let nose = g.nose_n > 2e4;
        let word = (main as u32 * (1 << 10 | 1 << 12 | 1 << 13) | (nose as u32) << 11) as f32;
        for n in 1..=2 { vars.word(&format!("A32NX_LGCIU_{n}_DISCRETE_WORD_2"), word); }
        for n in 1..=4 {
            if main { vars.set(&format!("A32NX_WHEEL_RPM_{n}"), v / KT / 0.146189); }
            vars.set(&format!("A32NX_AUTOTHRUST_TLA:{n}"), if g.levers_idle { 0. } else { 25. });
        }
        self.rig.on_ground = main;
        self.rig.readings.spoilers_armed = g.armed;
        let order = vars.value("A32NX_LEFT_SPOILER_4_COMMANDED_POSITION") / 50.;
        g.spoilers += (order - g.spoilers).clamp(-DT, DT);
        let order = -vars.value("A32NX_UPPER_RUDDER_YELLOW_EBHA_COMMANDED_POSITION");
        g.rudder += (order - g.rudder).clamp(-25. * DT, 25. * DT);
        for which in ["UPPER", "LOWER"] { vars.set(&format!("A32NX_HYD_{which}_RUD_DEFLECTION"), (g.rudder + 30.) / 60.); }
        let limit = ((150. - v / KT) / 50.).clamp(0., 1.);
        let order = if nose { (6. * vars.value("A32NX_AUTOPILOT_NOSEWHEEL_DEMAND")).clamp(-6., 6.) * limit } else { 0. };
        g.nws += (order - g.nws).clamp(-15. * DT, 15. * DT);
        let tyre = |n: f64, slip: f64| -(6. * slip).clamp(-0.5, 0.5) * n;
        let (fm, fnose) = (tyre(g.main_n, (g.vy - MAIN_ARM_M * g.r) / v), tyre(g.nose_n, (g.vy + NOSE_ARM_M * g.r) / v - g.nws.to_radians()));
        let beta = g.vy / v;
        let b = 79.7;
        let yaw = qs * b * (0.075 * g.rudder.to_radians() + 0.12 * beta - 0.25 * g.r * b / (2. * v));
        let side = -qs * 0.8 * beta;
        g.vy += ((fm + fnose + side) / m - v * g.r) * DT;
        g.r += (NOSE_ARM_M * fnose - MAIN_ARM_M * fm + yaw) / (m * 17f64.powi(2)) * DT;
        g.psi += g.r * DT;
        g.y += (v * g.psi + g.vy) * DT;
        let hdg = (g.psi.to_degrees() + 360.) % 360.;
        let trk = ((g.psi + g.vy / v).to_degrees() + 360.) % 360.;
        for n in 1..=3 {
            for (k, x) in [("TRUE_HEADING", hdg), ("HEADING", hdg), ("TRUE_TRACK", trk), ("TRACK", trk), ("BODY_YAW_RATE", g.r.to_degrees()), ("HEADING_RATE", g.r.to_degrees())] {
                vars.word(&format!("A32NX_ADIRS_IR_{n}_{k}"), x as f32);
            }
        }
        vars.set("NAV RADIAL ERROR:3", -(g.y / dist).atan().to_degrees());
        self.rig.readings.body_rotation_velocity_rad_s.1 = g.r;
    }
}

/// What happened between the first touchdown and 60 kt, or 25 s.
#[derive(Debug)]
struct Landing {
    contacts: u32,
    full_spoilers: bool,
    autopilot_stayed_on: bool,
    furthest_off_m: f64,
    /// The nose's fastest way down, degrees per second, the heading furthest left and right of the runway's, and when
    /// the ground spoilers came out, seconds after the first touchdown.
    nose_down: f64,
    heading: (f64, f64),
    spoilers_s: f64,
}

/// An ILS autoland on a runway pointing to magnetic north, touching down
/// `y` m right of the centerline with the nose `psi` deg off it. `sink_fpm`
/// replaces the flare's own touchdown for a hard one. With `idle` the
/// levers go to idle at the touchdown, else they stay at CLB.
fn landing(a: Airframe, armed: bool, idle: bool, sink_fpm: Option<f64>, y: f64, psi: f64) -> Landing {
    let mut f = Level::holding(142., 142., a);
    (f.ground_lift, f.ground_cm) = (0.1, -0.12);
    f.to_go_m = Some((f.alt_m + 90.) / GLIDE_DEG.to_radians().tan());
    f.run(2., false);
    f.step(&[Event::FcuApprPush]);
    while f.alt_m > 3. {
        f.step(&[]);
    }
    if let Some(sink) = sink_fpm {
        f.gamma = -sink / 196.85 / f.v;
    }
    f.ground = Some(Ground { armed, y, psi: psi.to_radians(), ..Default::default() });
    let mut seen = Landing { contacts: 0, full_spoilers: false, autopilot_stayed_on: true, furthest_off_m: 0., nose_down: 0., heading: (0., 0.), spoilers_s: 99. };
    let (mut since_touchdown, mut down) = (0., false);
    while f.v > 60. * KT && since_touchdown < 25. {
        f.step(&[]);
        let g = f.ground.as_mut().unwrap();
        let on = g.main_n > 0.;
        seen.contacts += (on && !down) as u32;
        down = on;
        if seen.contacts == 0 {
            continue;
        }
        since_touchdown += DT;
        g.levers_idle = idle;
        if g.nose_n > 0. && g.spoilers > 0.5 {
            g.brake = 2.5;
        }
        seen.full_spoilers |= g.spoilers > 0.9;
        if g.spoilers > 0.1 {
            seen.spoilers_s = seen.spoilers_s.min(since_touchdown);
        }
        seen.nose_down = seen.nose_down.max(-f.q.to_degrees());
        let heading = g.psi.to_degrees();
        seen.heading = (seen.heading.0.min(heading), seen.heading.1.max(heading));
        seen.furthest_off_m = seen.furthest_off_m.max(g.y.abs());
        seen.autopilot_stayed_on &= f.rig.vars.value("A32NX_AUTOPILOT_1_ACTIVE") == 1.;
    }
    seen
}

/// ROLLOUT drops the autopilot when the heading is 20 deg off the runway's;
/// 359 against 001 is 2 deg, not 358.
#[test]
fn rollout_keeps_the_autopilot_on_a_runway_to_the_north() {
    let l = landing(LANDING, true, true, None, 3., 0.6);
    assert!(l.autopilot_stayed_on);
    assert!(l.furthest_off_m < 8.2, "{:.1} m off the centerline", l.furthest_off_m);
    assert!(l.full_spoilers);
}

#[test]
fn armed_spoilers_come_out_through_a_bounce_with_the_levers_at_idle() {
    let l = landing(LANDING, true, true, Some(818.), 3., 0.);
    assert!(l.contacts > 1, "no bounce");
    assert!(l.full_spoilers && l.autopilot_stayed_on);
}

#[test]
fn spoilers_stay_in_with_the_levers_at_climb() {
    let l = landing(LANDING, true, false, None, 3., 0.);
    assert!(!l.full_spoilers && l.autopilot_stayed_on);
}

/// The autopilot off at 300 ft on the glide slope and a pilot who pulls from 45 ft: the stick follows the sink rate wanted
/// for the height, at most `pull` of its travel. The last vertical speed, fpm, and the pitch gained, degrees, from 100 ft
/// to 45 ft and from there to touchdown.
fn by_hand(ias_kt: f64, pull: f64, a: Airframe) -> (f64, f64, f64) {
    let mut f = Level::holding(ias_kt, ias_kt, a);
    (f.ground_lift, f.ground_cm) = (0.1, -0.12);
    f.to_go_m = Some((f.alt_m + 90.) / GLIDE_DEG.to_radians().tan());
    f.run(2., false);
    f.step(&[Event::FcuApprPush]);
    while f.alt_m / 0.3048 > 300. {
        f.step(&[]);
    }
    f.step(&[Event::FcuAp1Push]);
    let (mut at_100, mut at_pull, mut lever, mut stick, mut t) = (None, None, 25f64, 0f64, 0.);
    while f.alt_m > 0. && t < 60. {
        t += DT;
        let (h, vs) = (f.alt_m / 0.3048, f.v * f.gamma.sin() * 196.85);
        let pitch = f.theta.to_degrees();
        if h < 100. {
            at_100.get_or_insert(pitch);
        }
        if h < 45. {
            at_pull.get_or_insert(pitch);
            let wanted = -150. - 12. * h;
            let order = ((wanted - vs) / 800. + 0.1 - f.q.to_degrees() * 0.1).clamp(0., pull);
            stick += (order - stick).clamp(-1.5 * DT, 1.5 * DT);
        }
        f.rig.readings.inputs[0] = -stick;
        if h < 30. {
            lever = (lever - 25. * DT).max(0.);
            for n in 1..=4 {
                f.rig.vars.set(&format!("A32NX_AUTOTHRUST_TLA:{n}"), lever);
            }
        }
        f.step(&[]);
    }
    let end = f.theta.to_degrees();
    assert_eq!(f.rig.vars.value("A32NX_AUTOPILOT_1_ACTIVE"), 0.);
    (f.v * f.gamma.sin() * 196.85, at_pull.unwrap() - at_100.unwrap(), end - at_pull.unwrap())
}

/// FlyByWire's own flare mode, which works with the autopilot off only: from 100 ft the trim is frozen and the stick moves
/// the elevators directly, so the nose sinks until the pilot pulls. That takes the elevator power of [`crate::pitch_power`].
#[test]
fn flown_by_hand_the_nose_sinks_until_the_pilot_flares() {
    std::thread::scope(|s| {
        for ias_kt in [137., 142., 148.] {
            s.spawn(move || {
                let (left, pulled) = (by_hand(ias_kt, 0., LANDING), by_hand(ias_kt, 0.7, LANDING));
                println!("{ias_kt} kt: stick left alone {left:.1?}, pulled {pulled:.1?}");
                assert!(left.1 < -0.3 && left.2 < -1.5, "{left:?}");
                assert!(pulled.2 > 1. && pulled.0 > -450. && pulled.0 > left.0 + 300., "{pulled:?}");
            });
        }
    });
}

/// 800 ft down the FMS path after a fix, slowing from 160 to 140 kt with full flaps, then level. On the path (submode 3) it
/// is gentle and the speed holds; the idle, speed-on-elevator submode (1) flew 2,200 ft/min into the level-off at KEWR on
/// 27 December 2026, where the speed sagged and both autopilots dropped. The
/// autothrust's gains now recover from it, too.
#[test]
fn a_managed_descent_on_the_path_slows_down_and_levels_off_gently() {
    let fly = |submode: f64| {
        let mut f = Level::holding(160., 160., LANDING);
        for (name, value) in [("A32NX_FMGC_FLIGHT_PHASE", 5.), ("A32NX_FM_VERTICAL_PROFILE_AVAIL", 1.), ("A32NX_FM_LATERAL_FLIGHTPLAN_AVAIL", 1.), ("A32NX_FM1_NAV_CAPTURE_CONDITION", 1.), ("A32NX_FG_REQUESTED_VERTICAL_MODE", submode)] {
            f.rig.vars.set(name, value);
        }
        f.step(&[Event::FcuHdgPush, Event::FcuAltSet(1_500.), Event::FcuSpdSet(140.)]);
        f.run(3., false);
        f.step(&[Event::FcuAltPush]);
        let (mut flown_m, mut steepest, mut slowest) = (0., 0f64, 999f64);
        for _ in 0..(150. / DT) as usize {
            flown_m += f.v * DT;
            f.rig.vars.set("A32NX_FG_TARGET_ALTITUDE", ALTITUDE_FT - flown_m / 1852. * 280.);
            f.rig.vars.set("A32NX_FG_TARGET_VERTICAL_SPEED", -f.v / KT / 60. * 280.);
            f.step(&[]);
            steepest = steepest.min(f.v * f.gamma.sin() * 196.85);
            slowest = slowest.min(f.v / KT);
        }
        println!("submode {submode}: {steepest:.0} fpm, slowest {slowest:.1} kt, {:.0} ft", f.alt_m / 0.3048);
        (steepest, slowest, f.alt_m / 0.3048)
    };
    let (steepest, slowest, level) = fly(3.);
    assert!(steepest > -1_350. && slowest > 136., "{steepest:.0} fpm, {slowest:.1} kt");
    assert!((level - 1_500.).abs() < 40., "{level:.0} ft");
    let (steepest, _, level) = fly(1.);
    assert!(steepest < -1_800. && (level - 1_500.).abs() < 40., "{steepest:.0} fpm, {level:.0} ft");
}

/// KEWR, 27 December 2026: at idle with flaps FULL into the level-off at approach speed, 329 t. The speed fell to 9 kt
/// below its 130 kt target and both autopilots dropped. Gains of 0.25 and 0 left 122 kt and 11.4 degrees of incidence here.
#[test]
fn an_idle_descent_levels_off_without_losing_the_autopilot() {
    // The airframe between clean and landing flaps.
    let mix = |x: f64| {
        let b = |landing: f64, clean: f64| clean + (landing - clean) * x;
        Airframe { mass_kg: 329_000., cl: b(LANDING.cl, CLEAN.cl), cd: b(LANDING.cd, CLEAN.cd), cd_slope: b(LANDING.cd_slope, CLEAN.cd_slope), lift_slope: b(LANDING.lift_slope, CLEAN.lift_slope), ..LANDING }
    };
    let mut f = Level::holding(175., 175., mix(0.45));
    f.step(&[Event::FcuAltSet(1_600.), Event::FcuSpdSet(130.)]);
    let (mut slowest, mut steepest, mut alpha, mut lowest, mut flaps_s, mut down) = (999f64, 0f64, 0f64, 9_999f64, 0f64, false);
    for _ in 0..(120. / DT) as usize {
        let ias = f.v / KT;
        if !down && ias < 160. {
            down = true;
            f.step(&[Event::FcuAltPull]);
        }
        flaps_s += if ias < 152. || flaps_s > 0. { DT } else { 0. };
        f.a = mix(0.45 + 0.55 * (flaps_s / 12.).min(1.));
        f.step(&[]);
        steepest = steepest.min(f.v * f.gamma.sin() * 196.85);
        slowest = slowest.min(f.v / KT);
        alpha = alpha.max((f.theta - f.gamma).to_degrees());
        lowest = lowest.min(f.alt_m / 0.3048);
    }
    println!("{steepest:.0} fpm, slowest {slowest:.1} kt, incidence {alpha:.1}, {:.0} ft below", 1_600. - lowest);
    assert!(steepest < -2_000.);
    assert_eq!(f.rig.vars.value("A32NX_AUTOPILOT_1_ACTIVE"), 1.);
    assert!(slowest > 124.5 && alpha < 11., "{slowest:.1} kt, {alpha:.1}");
}

/// Denver, 5,434 ft up: 9 % more true airspeed and sink rate for the same indicated speed.
const DENVER: Airframe = Airframe { field_ft: 5_400., ..LANDING };

#[test]
fn the_autopilot_flares_at_a_high_airport() {
    std::thread::scope(|s| {
        for ias_kt in [137., 142., 148.] {
            s.spawn(move || autoland(ias_kt, 0.1, DENVER));
        }
        s.spawn(|| autoland(142., 0.1, Airframe { mass_kg: 340_000., cl: 1.04, ..DENVER }));
    });
}

#[test]
fn rollout_at_a_high_airport() {
    let l = landing(DENVER, true, true, None, 3., 0.6);
    println!("{l:.1?}");
    assert!(l.autopilot_stayed_on && l.full_spoilers);
    assert!(l.furthest_off_m < 9., "{:.1} m off the centerline", l.furthest_off_m);
}

/// KDEN 16R on 27 December 2026: 10 kt of tailwind, and ground that climbs 2 % to the threshold and 1.2 % beyond it, so
/// the wheels close on it at 1,180 fpm while the vertical speed reads 860. Touchdown was at -599 fpm.
const KDEN_16R: &[(f64, f64)] = &[(2_130., -10.), (503., -4.6), (415., -3.), (290., -0.4), (0., 3.)];

/// The ground effect of the first guess is what matched the flight.
#[test]
fn the_flare_allows_for_a_tailwind_and_rising_ground() {
    std::thread::scope(|s| {
        for (ground_lift, ground_cm) in [(0., -0.2), (0.04, -0.2), (0.07, -0.16), (0.1, -0.12)] {
            s.spawn(move || {
                let (_, _, touchdown) = autoland_at(142., ground_lift, ground_cm, Airframe { mass_kg: 386_200., ..DENVER }, 10., KDEN_16R);
                assert!((-400. ..-100.).contains(&touchdown), "{touchdown}");
            });
        }
    });
}

/// FL350, M0.84, 408 t, over Oklahoma on 27 December 2026. The pitch damping keeps the incidence as steady as it was there.
const CRUISE: Airframe = Airframe { mass_kg: 408_000., field_ft: 33_000., cm_q: -20., ..CLEAN };

/// Air that moves by 1 m/s over half a minute swung N1 by 3.4 % (one standard deviation) here, as on that flight.
#[test]
fn the_autothrust_does_not_chase_the_wind_at_cruise() {
    std::thread::scope(|s| {
        // The centre of gravity at 29 %, and at 40 % with a full tail.
        for cm_alpha in [CRUISE.cm_alpha, -0.97] {
            s.spawn(move || {
                let ias = |f: &Level| (f.v + f.headwind) / KT * f.a.ias_per_tas();
                let mut f = Level::holding(285., 285., Airframe { cm_alpha, ..CRUISE });
                f.rig.clb_percent = 94.;
                f.run(60., false);
                f.v += 5.;
                let settling = f.run(120., false);
                assert!((ias(&f) - 285.).abs() < 1.5, "{:.1} kt, {settling:?}", ias(&f));
                f.run(60., false);
                let (mut n1, mut speed, mut alt) = (vec![], vec![], vec![]);
                let mut wind = 0.;
                for _ in 0..(1_200. / DT) as usize {
                    wind += -wind * DT / 30. + f.gaussian() * (2. * DT / 30f64).sqrt();
                    f.headwind = wind;
                    f.gust_up += -f.gust_up * DT / 0.7 + f.gaussian() * 0.15 * DT.sqrt();
                    f.step(&[]);
                    n1.push(f.out.n1_pct);
                    speed.push(ias(&f));
                    alt.push(f.alt_m / 0.3048);
                }
                let sd = |x: &[f64]| {
                    let mean = x.iter().sum::<f64>() / x.len() as f64;
                    (x.iter().map(|x| (x - mean).powi(2)).sum::<f64>() / x.len() as f64).sqrt()
                };
                println!("cm_alpha {cm_alpha}: N1 {:.2} %, {:.2} kt, {:.0} ft", sd(&n1), sd(&speed), sd(&alt));
                assert!(sd(&n1) < 2.4 && sd(&speed) < 1.2 && sd(&alt) < 20.);
            });
        }
    });
}

/// Control-T gives the plugin one frame for several steps of flight, Alt-T moves the aircraft several times its own
/// velocity. The cruise altitude holds in both, and a sped-up descent keeps its rate and stops at the FCU altitude.
#[test]
fn sped_up_time_holds_the_cruise_and_the_descent() {
    std::thread::scope(|s| {
        for (steps, ground_speed) in [(1, 1.), (2, 1.), (4, 1.), (1, 2.), (1, 4.), (1, 8.), (4, 2.), (4, 8.)] {
            s.spawn(move || {
                let mut f = Level::holding(300., 300., CLEAN);
                (f.steps_a_frame, f.ground_speed) = (steps, ground_speed);
                f.gamma += 0.003;
                f.run(60., false);
                let mut off = 0f64;
                for _ in 0..60 {
                    f.run(1., true);
                    off = off.max((f.alt_m / 0.3048 - ALTITUDE_FT).abs());
                }
                println!("time {steps}x, ground speed {ground_speed}x: up to {off:.0} ft off in gusts");
                assert!(off < 150., "{steps}x, {ground_speed}x: {off:.0} ft");
                if ground_speed > 1. {
                    return;
                }
                for (name, value) in [("A32NX_FMGC_FLIGHT_PHASE", 4.), ("A32NX_FM_VERTICAL_PROFILE_AVAIL", 1.), ("A32NX_FM_LATERAL_FLIGHTPLAN_AVAIL", 1.), ("A32NX_FM1_NAV_CAPTURE_CONDITION", 1.), ("A32NX_FG_REQUESTED_VERTICAL_MODE", 5.), ("A32NX_FG_TARGET_VERTICAL_SPEED", -1000.)] {
                    f.rig.vars.set(name, value);
                }
                f.step(&[Event::FcuHdgPush, Event::FcuAltSet(1_000.)]);
                f.run(3., false);
                f.step(&[Event::FcuAltPush]);
                f.run(20., false);
                let vs = f.v * f.gamma.sin() * 196.85;
                f.run(100., false);
                let end = f.alt_m / 0.3048;
                println!("time {steps}x: descends at {vs:.0} ft/min to {end:.0} ft");
                assert!((vs + 1_000.).abs() < 100. && (end - 1_000.).abs() < 60., "{steps}x: {vs:.0} ft/min, {end:.0} ft");
            });
        }
    });
}
