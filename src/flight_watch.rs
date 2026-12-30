use systems::simulation::{SimulatorReaderWriter, VariableIdentifier, VariableRegistry};

use crate::Vars;

const PHASES: [&str; 8] = ["preflight", "takeoff", "climb", "cruise", "descent", "approach", "go-around", "done"];
const LOOPS: [&str; 2] = ["GREEN", "YELLOW"];

struct Ids {
    phase: VariableIdentifier,
    nose: [VariableIdentifier; 2],
    n2: [VariableIdentifier; 2],
    altitude: VariableIdentifier,
    ias: VariableIdentifier,
    level: [VariableIdentifier; 2],
    low: [VariableIdentifier; 2],
    modes: [VariableIdentifier; 7],
    tla: [VariableIdentifier; 4],
    vs: VariableIdentifier,
    cruise: VariableIdentifier,
    descent: [VariableIdentifier; 6],
    n1: [VariableIdentifier; 4],
    pressure_altitude: VariableIdentifier,
    mach: VariableIdentifier,
    path: [VariableIdentifier; 6],
    speeds: [VariableIdentifier; 4],
    v2: VariableIdentifier,
}

#[derive(Default)]
pub struct FlightWatch {
    ids: Option<Ids>,
    phase: Option<f64>,
    low: [bool; 2],
    modes: Option<[f64; 7]>,
    cruise: Option<f64>,
    descent_log_s: f64,
    climb_log_s: f64,
    td_reached: bool,
    flaps: Option<f64>,
}

fn phase_name(v: f64) -> String {
    PHASES.get(v.round().max(0.) as usize).map_or_else(|| format!("{v}"), |s| s.to_string())
}

impl FlightWatch {
    pub fn update(&mut self, vars: &mut Vars, dt: f64) {
        let ids = self.ids.get_or_insert_with(|| Ids {
            phase: vars.get("FMGC_FLIGHT_PHASE".to_owned()),
            nose: [vars.get("LGCIU_1_NOSE_GEAR_COMPRESSED".to_owned()), vars.get("LGCIU_2_NOSE_GEAR_COMPRESSED".to_owned())],
            n2: [vars.get("ENGINE_N2:2".to_owned()), vars.get("ENGINE_N2:3".to_owned())],
            altitude: vars.get("INDICATED ALTITUDE".to_owned()),
            ias: vars.get("AIRSPEED INDICATED".to_owned()),
            level: LOOPS.map(|l| vars.get(format!("HYD_{l}_RESERVOIR_LEVEL"))),
            low: LOOPS.map(|l| vars.get(format!("HYD_{l}_RESERVOIR_LEVEL_IS_LOW"))),
            modes: ["A32NX_FMA_LATERAL_MODE", "A32NX_FMA_VERTICAL_MODE", "A32NX_FMA_VERTICAL_ARMED", "A32NX_FG_ALTITUDE_CONSTRAINT", "A32NX_AUTOPILOT_1_ACTIVE", "A32NX_AUTOTHRUST_STATUS", "A32NX_AUTOTHRUST_MODE"].map(|n| vars.get(n.to_owned())),
            tla: [1, 2, 3, 4].map(|n| vars.get(format!("AUTOTHRUST_TLA:{n}"))),
            vs: vars.get("VERTICAL SPEED".to_owned()),
            cruise: vars.get("A32NX_AIRLINER_CRUISE_ALTITUDE".to_owned()),
            descent: ["A32NX_FG_REQUESTED_VERTICAL_MODE", "A32NX_FG_TARGET_VERTICAL_SPEED", "A32NX_AUTOPILOT_VS_SELECTED", "A32NX_SPEEDS_MANAGED_PFD", "A32NX_AUTOPILOT_SPEED_SELECTED", "A32NX_SPOILERS_HANDLE_POSITION"].map(|n| vars.get(n.to_owned())),
            n1: [1, 2, 3, 4].map(|n| vars.get(format!("ENGINE_N1:{n}"))),
            pressure_altitude: vars.get("PRESSURE ALTITUDE".to_owned()),
            mach: vars.get("AIRSPEED MACH".to_owned()),
            path: ["A32NX_PFD_TARGET_ALTITUDE", "A32NX_PFD_LINEAR_DEVIATION_ACTIVE", "A32NX_SPEEDS_MANAGED_PFD", "A32NX_FM_GROSS_WEIGHT", "A32NX_GPS_WP_DISTANCE", "A32NX_PFD_MSG_TD_REACHED"].map(|n| vars.get(n.to_owned())),
            speeds: ["A32NX_PRIM_1_PFD_SELECTED_SPEED", "A32NX_ADIRS_ADR_1_COMPUTED_AIRSPEED", "A32NX_PRIM_1_FM_ALTITUDE_CONSTRAINT", "A32NX_FLAPS_HANDLE_INDEX"].map(|n| vars.get(n.to_owned())),
            v2: vars.get_unprefixed("AIRLINER_V2_SPEED".to_owned()),
        });
        let phase = vars.read(&ids.phase);
        if self.phase.is_some_and(|p| p != phase) {
            crate::flight_events::say(&format!(
                "fms: flight phase {} -> {} (nose gear compressed {}/{}, N2 engine 2 {:.1} engine 3 {:.1}, altitude {:.0} ft, IAS {:.0} kt)",
                phase_name(self.phase.unwrap_or(0.)),
                phase_name(phase),
                vars.read(&ids.nose[0]),
                vars.read(&ids.nose[1]),
                vars.read(&ids.n2[0]),
                vars.read(&ids.n2[1]),
                vars.read(&ids.altitude),
                vars.read(&ids.ias)
            ));
        }
        self.phase = Some(phase);
        // The FMS only leaves climb once pressure altitude reaches this, so a stuck CLB shows here.
        let cruise = vars.read(&ids.cruise);
        if self.cruise.is_some_and(|c| c != cruise) {
            crate::flight_events::say(&format!("fms: cruise altitude {:.0} -> {cruise:.0} ft at {:.0} ft, phase {}", self.cruise.unwrap_or(0.), vars.read(&ids.altitude), phase_name(phase)));
        }
        self.cruise = Some(cruise);
        // The speed the PFD and autothrust aim for against the ADR's own airspeed, which X-Plane's IAS can differ from.
        let [target, cas, limit] = [0, 1, 2].map(|i| crate::prim::from_simvar(vars.read(&ids.speeds[i])));
        let (flaps, v2) = (vars.read(&ids.speeds[3]), vars.read(&ids.v2));
        let magenta = if limit.SSM == 3 { format!("{:.0} ft", limit.Data) } else { "none".to_owned() };
        let speeds = format!("target {:.0} kt, ADR {:.1} kt, V2 {v2:.0}, flaps {flaps:.0}, PFD constraint {magenta}", target.Data, cas.Data);
        if self.flaps.is_some_and(|f| f != flaps) {
            crate::flight_events::say(&format!("speeds: {speeds} | IAS {:.0} kt at {:.0} ft, phase {}", vars.read(&ids.ias), vars.read(&ids.altitude), phase_name(phase)));
        }
        self.flaps = Some(flaps);
        let modes = ids.modes.map(|id| vars.read(&id));
        if self.modes.is_some_and(|m| m != modes) {
            crate::flight_events::say(&format!(
                "fma: lateral {} vertical {} armed {} | constraint {:.0} ft, AP1 {} | A/THR status {} mode {}, TLA {:.0}/{:.0}/{:.0}/{:.0} | {:.0} ft, VS {:.0} fpm, IAS {:.0} kt, phase {} | {speeds}",
                modes[0], modes[1], modes[2], modes[3], modes[4], modes[5], modes[6],
                vars.read(&ids.tla[0]), vars.read(&ids.tla[1]), vars.read(&ids.tla[2]), vars.read(&ids.tla[3]),
                vars.read(&ids.altitude), vars.read(&ids.vs), vars.read(&ids.ias), phase_name(phase)
            ));
        }
        self.modes = Some(modes);
        let path = ids.path.map(|id| vars.read(&id));
        let td_reached = path[5] != 0.;
        if td_reached && !self.td_reached {
            crate::flight_events::say(&format!("fms: top of descent reached at {:.0} ft, phase {}", vars.read(&ids.altitude), phase_name(phase)));
        }
        self.td_reached = td_reached;
        // Every minute in climb and every 5 minutes in cruise, so that a flight of several hours adds about 100 lines.
        self.climb_log_s += dt;
        let climb_period = match phase.round() as i32 {
            2 => 60.0,
            3 => 300.0,
            _ => f64::INFINITY,
        };
        if self.climb_log_s >= climb_period {
            self.climb_log_s = 0.0;
            let d = ids.descent.map(|id| vars.read(&id));
            crate::flight_events::say(&format!(
                "profile: {} vertical {} | {:.0} ft, pressure {:.0} ft, VS {:.0} fpm | IAS {:.0} kt, M {:.3}, managed {:.0}, selected {:.2} | cruise {cruise:.0} ft, constraint {:.0} ft | A/THR mode {}, N1 {:.1} | {:.1} t, next fix {:.1} nm | {speeds}",
                phase_name(phase), modes[1], vars.read(&ids.altitude), vars.read(&ids.pressure_altitude), vars.read(&ids.vs), vars.read(&ids.ias), vars.read(&ids.mach), path[2], d[4],
                modes[3], modes[6], vars.read(&ids.n1[0]), path[3] / 1000., path[4]
            ));
        }
        // Every 20 s in descent and approach: what guidance asks for against what the aircraft does.
        self.descent_log_s += dt;
        if (4.0..=5.0).contains(&phase.round()) && self.descent_log_s >= 20.0 {
            self.descent_log_s = 0.0;
            let d = ids.descent.map(|id| vars.read(&id));
            let n1 = ids.n1.map(|id| vars.read(&id));
            crate::flight_events::say(&format!(
                "descent: vertical {} (FG wants mode {} VS {:.0}, FCU VS {:.0}) | VS {:.0} fpm at {:.0} ft | IAS {:.0} kt, managed {:.0}, selected {:.0} | A/THR mode {}, TLA {:.0}, N1 {:.1}/{:.1}/{:.1}/{:.1} | speedbrake {:.2} | M {:.3}, path {}, constraint {:.0} ft, next fix {:.1} nm | {speeds}",
                modes[1], d[0], d[1], d[2], vars.read(&ids.vs), vars.read(&ids.altitude), vars.read(&ids.ias), path[2], d[4], modes[6], vars.read(&ids.tla[0]), n1[0], n1[1], n1[2], n1[3], d[5],
                vars.read(&ids.mach),
                if path[1] != 0. { format!("{:.0} ft", path[0]) } else { "none".to_owned() },
                modes[3],
                path[4]
            ));
        }
        for i in 0..2 {
            let low = vars.read(&ids.low[i]) != 0.;
            let level = vars.read(&ids.level[i]);
            if low && !self.low[i] {
                crate::flight_events::say(&format!(
                    "hyd: {} reservoir level low ({level:.2} gal) at {:.0} ft, {:.0} kt; active failures {:?}",
                    LOOPS[i].to_lowercase(),
                    vars.read(&ids.altitude),
                    vars.read(&ids.ias),
                    crate::failures::active_ids()
                ));
            }
            self.low[i] = low;
        }
    }
}
