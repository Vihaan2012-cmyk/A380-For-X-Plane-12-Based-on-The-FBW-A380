//! The autothrust and the autopilot's altitude hold flying a point mass with a pitch axis: FlyByWire's PRIMs and
//! FADECs with the port's own engine.

use crate::afs_events::Event;
use crate::drag_match::WING_AREA_M2;
use crate::physics::engine::tests::isa_sea_level;
use crate::physics::engine::{idle_engine, Engine, EngineInputs, EngineOutputs};
use crate::prim::tests::Rig;

const KT: f64 = 0.514_444;
const G: f64 = 9.806_65;
const ALTITUDE_FT: f64 = 2_300.;

#[derive(Clone, Copy)]
struct Airframe {
    mass_kg: f64,
    static_margin: f64,
    /// Elevator, stabiliser and pitch damping, as a share of what the airframe's geometry gives.
    tail: f64,
    /// Lift per radian.
    lift_slope: f64,
    /// Lift and drag coefficients at 5.1 degrees of incidence, and drag's slope per degree.
    cl: f64,
    cd: f64,
    cd_slope: f64,
    flaps_full: bool,
}

/// Landing configuration on 26 December 2026 (KEWR 04L, 327 t). Lift and drag are read off that log. The log does not
/// give the pitch response: `static_margin` and `tail` are what makes the logged swing (VS +-1000 fpm, N1 43 to 83,
/// 26 s) appear, which the airframe's geometry alone (0.25 and 1) does not.
const LANDING: Airframe = Airframe { mass_kg: 327_000., static_margin: 0.55, tail: 0.45, lift_slope: 3.7, cl: 0.97, cd: 0.173, cd_slope: 0.0086, flaps_full: true };

/// The same flight clean at 250 kt.
const CLEAN: Airframe = Airframe { static_margin: 0.4, tail: 0.7, lift_slope: 3.3, cl: 0.395, cd: 0.0246, cd_slope: 0.0028, flaps_full: false, ..LANDING };

const THRUST_ARM_M: f64 = 1.87;
const CHORD_M: f64 = 12.3;
const PITCH_GYRATION_M: f64 = 13.5;
const DT: f64 = 0.027;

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
    trim_thrust_n: f64,
    /// Headwind and upward gust, m/s, and their noise.
    headwind: f64,
    gust_up: f64,
    noise: u64,
}

impl Level {
    fn new(ias_kt: f64, a: Airframe) -> Self {
        let mut rig = Rig::new(false, ias_kt as f32, ALTITUDE_FT as f32);
        rig.dt = DT;
        let mut engine = idle_engine();
        let mut out = EngineOutputs::default();
        let v = ias_kt * KT;
        let q = 0.6125 * v * v * WING_AREA_M2;
        let alpha_deg = 5.1 + (a.mass_kg * G / q - a.cl) / a.lift_slope * 57.3f64;
        let trim_thrust_n = q * (a.cd + a.cd_slope * (alpha_deg - 5.1));
        let (mut lo, mut hi) = (20., 95.);
        for _ in 0..8 {
            let n1 = (lo + hi) / 2.;
            for _ in 0..600 {
                out = engine.step(&EngineInputs { mach: v / 340.3, true_airspeed_m_s: v, target_n1_corrected_pct: n1, dt_s: 0.05, ..isa_sea_level() });
            }
            if 4. * out.net_thrust_n > trim_thrust_n { hi = n1 } else { lo = n1 }
        }
        rig.n1 = [out.n1_pct; 4];
        for n in 1..=2 {
            // SFCC system status word bit 21: CONF FULL.
            rig.vars.word(&format!("A32NX_SFCC_{n}_SLAT_FLAP_SYSTEM_STATUS_WORD"), if a.flaps_full { (1u32 << 20) as f32 } else { 0. });
        }
        rig.vars.word("A32NX_FQMS_GROSS_WEIGHT", a.mass_kg as f32);
        let mut f = Self { rig, engine, out, a, v, gamma: 0., theta: alpha_deg.to_radians(), q: 0., alt_m: ALTITUDE_FT * 0.3048, elev: 0., ths: 4., cm0: 0., nz: 1., trim_thrust_n, headwind: 0., gust_up: 0., noise: 7 };
        f.cm0 = -f.moment(f.theta, 0., 0.);
        f.rig.vars.set("A32NX_HYD_FINAL_THS_DEFLECTION", f.ths);
        // The computers settle on the trimmed aircraft before it is let go.
        for _ in 0..300 {
            f.publish(&[]);
        }
        f
    }

    fn moment(&self, alpha: f64, alpha_dot: f64, q_rate: f64) -> f64 {
        let hat = CHORD_M / (2. * self.v);
        -self.a.lift_slope * self.a.static_margin * alpha - self.a.tail * (22. * q_rate + 6. * alpha_dot) * hat
            - self.a.tail * self.elev.to_radians() + self.a.tail * 2.0 * self.ths.to_radians()
            + self.cm0
    }

    fn step(&mut self, events: &[Event]) {
        let thrust = 4. * self.out.net_thrust_n;
        let w = self.a.mass_kg * G;
        let airspeed = self.v + self.headwind;
        let qs = 0.6125 * airspeed * airspeed * WING_AREA_M2;
        let alpha = self.theta - self.gamma + self.gust_up / airspeed;
        let ad = alpha.to_degrees();
        let cl = self.a.cl + self.a.lift_slope * (ad - 5.1) / 57.3;
        let cd = self.a.cd + self.a.cd_slope * (ad - 5.1);
        let normal = qs * cl + thrust * alpha.sin();
        self.nz = normal / w;
        let gamma_dot = (normal - w * self.gamma.cos()) / (self.a.mass_kg * self.v);
        self.v += ((thrust * alpha.cos() - qs * cd) / self.a.mass_kg - G * self.gamma.sin()) * DT;
        let m = qs * CHORD_M * self.moment(alpha, self.q - gamma_dot, self.q) + (thrust - self.trim_thrust_n) * THRUST_ARM_M;
        self.q += m / (self.a.mass_kg * PITCH_GYRATION_M.powi(2)) * DT;
        self.theta += self.q * DT;
        self.gamma += gamma_dot * DT;
        self.alt_m += self.v * self.gamma.sin() * DT;
        self.publish(events);
        let target = self.rig.fadec_out[0].output.N1_c_percent;
        self.out = self.engine.step(&EngineInputs { mach: airspeed / 340.3, true_airspeed_m_s: airspeed, target_n1_corrected_pct: target, dt_s: DT, ..isa_sea_level() });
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
        let (ias, alt_ft) = (((self.v + self.headwind) / KT) as f32, (self.alt_m / 0.3048) as f32);
        let q_deg = self.q.to_degrees();
        let vars = &mut self.rig.vars;
        for n in 1..=3 {
            for (name, value) in [("COMPUTED_AIRSPEED", ias), ("TRUE_AIRSPEED", ias), ("ALTITUDE", alt_ft), ("BARO_CORRECTED_ALTITUDE_1", alt_ft), ("BARO_CORRECTED_ALTITUDE_2", alt_ft), ("ANGLE_OF_ATTACK", ad as f32), ("MACH", ias / 661.)] {
                vars.word(&format!("A32NX_ADIRS_ADR_{n}_{name}"), value);
            }
            let vs = (self.v * self.gamma.sin() * 196.85) as f32;
            vars.word(&format!("A32NX_ADIRS_ADR_{n}_BAROMETRIC_VERTICAL_SPEED"), vs);
            for (name, value) in [("GROUND_SPEED", (self.v / KT) as f32), ("PITCH", self.theta.to_degrees() as f32), ("VERTICAL_SPEED", vs), ("FLIGHT_PATH_ANGLE", self.gamma.to_degrees() as f32), ("BODY_NORMAL_ACC", (self.nz * ad.to_radians().cos()) as f32), ("BODY_PITCH_RATE", q_deg as f32), ("PITCH_ATT_RATE", q_deg as f32)] {
                vars.word(&format!("A32NX_ADIRS_IR_{n}_{name}"), value);
            }
            vars.word(&format!("A32NX_RA_{n}_RADIO_ALTITUDE"), alt_ft);
        }
        self.rig.readings.nz_g = self.nz;
        self.rig.readings.h_ind_ft = alt_ft as f64;
        self.rig.readings.h_radio_ft = alt_ft as f64;
        self.rig.readings.body_rotation_velocity_rad_s = (-self.q, 0., 0.);
        self.rig.ias = ias as f64;
        self.rig.n1 = [self.out.n1_pct; 4];
        self.rig.tick(events);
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
        f.step(&[Event::FcuAltSet(ALTITUDE_FT), Event::FcuHdgSet(0.), Event::FcuHdgPull, Event::FcuSpdSet(speed_kt), Event::FcuSpdPull, Event::FcuFdPush, Event::FcuAp1Push, Event::FcuAthrPush]);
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

/// A swing of the logged size must die out. With FlyByWire's own gains it does not: N1 goes 52 to 72 for good.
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

#[test]
fn the_autothrust_is_steady_clean_at_250_kt() {
    let mut f = Level::holding(250., 250., CLEAN);
    f.gamma += 0.04;
    let first = f.run(30., false);
    f.run(30., false);
    let last = f.run(30., false);
    println!("clean: {first:?} then {last:?}");
    assert!(last.vs_fpm < 100. && last.n1.1 - last.n1.0 < 3., "{last:?}");
    assert!((last.ias_kt.0 - 250.).abs() < 2. && (last.ias_kt.1 - 250.).abs() < 2., "{last:?}");
}
