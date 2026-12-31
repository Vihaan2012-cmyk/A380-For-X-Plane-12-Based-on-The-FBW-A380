//! The sidesticks and the speedbrake lever, drawn where FlyByWire's systems
//! put them (A32NX_Interior_Sidestick.xml, A32NX_Interior_Handling.xml
//! FBW_HANDLING_Lever_Spoilers_Template).

use systems::simulation::{SimulatorReaderWriter, VariableIdentifier, VariableRegistry};

use std::ffi::{c_int, c_void};
use std::sync::atomic::{AtomicUsize, Ordering};

use crate::throttle::Cockpit;
use crate::xp::{CommandRef, DataRef, Xplm};
use crate::Vars;

const STICK_X: &str = "fbw/cockpit/yoke_lever_stick1_l_r";
const STICK_Y: &str = "fbw/cockpit/yoke_lever_stick_fore1_aft";
const SPEEDBRAKE: &str = "fbw/cockpit/lever_speed_brake";
/// The F/O's sidestick: X-Plane has one joystick, the captain's, and the real sticks are not coupled.
const FO_STICK: [&str; 2] = ["fbw/cockpit/yoke_lever_stick2_l_r", "fbw/cockpit/yoke_lever_stick_fore2_aft"];

pub fn sidestick_fraction(position: f64) -> f64 {
    ((position + 1.) / 2.).clamp(0., 1.)
}

/// Where the A380's lever model has the lever retracted: from key 9 of 19 to
/// the last one it turns in even steps, below that it only sinks out of the
/// armed position. FlyByWire's A32NX template has it at a third, which left
/// the lever standing still for the first fifth of its travel.
const RETRACTED: f64 = 9. / 19.;

pub fn speedbrake_fraction(armed: bool, handle: f64) -> f64 {
    if armed {
        0.
    } else {
        (RETRACTED + (1. - RETRACTED) * handle).clamp(0., 1.)
    }
}

pub fn xplane_speedbrake_for_lever(fraction: f64) -> f64 {
    if fraction < RETRACTED / 2. {
        -0.5
    } else {
        ((fraction - RETRACTED) / (1. - RETRACTED)).clamp(0., 1.)
    }
}

/// How many ticks a dragged lever rests before the drag counts as over: long
/// enough for X-Plane's handle to come back through the systems, and half a
/// second at 30 fps, as there is one tick per frame.
const DRAG_REST_TICKS: u32 = 15;

/// What to do with the speedbrake lever this tick.
#[derive(Debug, PartialEq)]
enum Step {
    /// The mouse moved it: X-Plane's handle goes along.
    Send(f32),
    /// The mouse may still hold it: leave lever and handle alone.
    Hold,
    /// Nobody is dragging it: draw it where X-Plane's handle is.
    Follow,
}

/// A mouse drag of the speedbrake lever. The lever stays away from where it
/// was last drawn after the mouse has let go, so a drag has to end by itself:
/// it used to send its last position every tick for good, and a hardware
/// speedbrake axis never got through again.
#[derive(Default)]
struct Drag {
    at: Option<f32>,
    rest: u32,
}

impl Drag {
    fn step(&mut self, moved: Option<f32>) -> Step {
        if let Some(lever) = moved {
            if self.at != Some(lever) {
                *self = Self { at: Some(lever), rest: 0 };
                return Step::Send(lever);
            }
            self.rest += 1;
            if self.rest < DRAG_REST_TICKS {
                return Step::Hold;
            }
        }
        self.at = None;
        Step::Follow
    }
}

/// X-Plane's speedbrake commands, which its keys and joystick buttons send.
/// The plugin carries them out itself, as it does the flap and gear commands.
const SPEEDBRAKE_COMMANDS: [&str; 5] = [
    "sim/flight_controls/speed_brakes_down_all",
    "sim/flight_controls/speed_brakes_up_all",
    "sim/flight_controls/speed_brakes_toggle",
    "sim/flight_controls/speed_brakes_down_one",
    "sim/flight_controls/speed_brakes_up_one",
];

/// One press of the single step commands: a quarter of the lever's travel.
const STEP: f32 = 0.25;

/// The carried-out command waiting for the next tick: its index plus one, 0 for none.
static REQUESTED: AtomicUsize = AtomicUsize::new(0);

/// Where the command puts X-Plane's handle from `now`. The first step out of
/// armed extends rather than only disarming; a step in stops at retracted and
/// leaves an armed handle armed.
fn commanded_handle(command: usize, now: f32) -> f32 {
    match command {
        0 => 1.,
        1 => 0.,
        2 if now > 0. => 0.,
        2 => 1.,
        3 => (((now.max(0.) + 0.01) / STEP).floor() * STEP + STEP).min(1.),
        _ if now < 0. => now,
        _ => (((now - 0.01) / STEP).ceil() * STEP - STEP).max(0.),
    }
}

/// Ticks after a command until the log says where the handle ended up.
const REPORT_TICKS: u32 = 60;

unsafe extern "C" fn on_speedbrake_command(_command: CommandRef, phase: c_int, refcon: *mut c_void) -> c_int {
    if phase == 0 {
        REQUESTED.store(refcon as usize + 1, Ordering::Relaxed);
    }
    0
}

pub struct CockpitLevers {
    stick_x: VariableIdentifier,
    stick_y: VariableIdentifier,
    handle: VariableIdentifier,
    armed: VariableIdentifier,
    sticks: [Cockpit; 2],
    speedbrake: Cockpit,
    drag: Drag,
    xplane_speedbrake: Option<DataRef>,
    commands: Vec<(CommandRef, usize)>,
    /// A command carried out: its index, the handle before it and the ticks
    /// until the log says where the handle ended up.
    reported: Option<(usize, f32, u32)>,
    fo_stick: [Option<DataRef>; 2],
    ticks: u32,
}

impl CockpitLevers {
    pub fn new(vars: &mut Vars, xplm: &Xplm) -> Self {
        let commands: Vec<(CommandRef, usize)> =
            SPEEDBRAKE_COMMANDS.iter().enumerate().filter_map(|(i, name)| Some((xplm.create_command(name, "")?, i))).collect();
        for &(command, i) in &commands {
            xplm.register_command_handler(command, on_speedbrake_command, i as *mut c_void);
        }
        Self {
            stick_x: vars.get("SIDESTICK_POSITION_X".into()),
            stick_y: vars.get("SIDESTICK_POSITION_Y".into()),
            handle: vars.get("SPOILERS_HANDLE_POSITION".into()),
            armed: vars.get("SPOILERS_ARMED".into()),
            sticks: [Cockpit::new(STICK_X), Cockpit::new(STICK_Y)],
            speedbrake: Cockpit::new(SPEEDBRAKE),
            drag: Drag::default(),
            xplane_speedbrake: xplm.find("sim/cockpit2/controls/speedbrake_ratio"),
            commands,
            reported: None,
            fo_stick: [None; 2],
            ticks: 0,
        }
    }

    pub fn release(&mut self, xplm: &Xplm) {
        for (command, i) in self.commands.drain(..) {
            xplm.unregister_command_handler(command, on_speedbrake_command, i as *mut c_void);
        }
    }

    fn report(&mut self, xplm: &Xplm, handle: DataRef) {
        let Some((command, before, ticks)) = &mut self.reported else { return };
        *ticks -= 1;
        if *ticks == 0 {
            let lever = self.speedbrake.dataref.map(|d| xplm.get_f(d));
            crate::log(&format!("speedbrake: {} carried out, handle {before:.2} then {:.2}, lever {lever:.2?}", SPEEDBRAKE_COMMANDS[*command], xplm.get_f(handle)));
            self.reported = None;
        }
    }

    pub fn update(&mut self, vars: &mut Vars, xplm: &Xplm) {
        self.ticks = self.ticks.wrapping_add(1);
        let look = self.ticks % 60 == 1;
        let stick = [vars.read(&self.stick_x), vars.read(&self.stick_y)];
        for (lever, position) in self.sticks.iter_mut().zip(stick) {
            if look || lever.dataref.is_some() {
                lever.write(xplm, sidestick_fraction(position) as f32);
            }
        }
        for (d, name) in self.fo_stick.iter_mut().zip(FO_STICK) {
            if d.is_none() && look {
                *d = xplm.find(name);
            }
            if let Some(d) = *d {
                if xplm.get_f(d) != 0.5 {
                    xplm.set_f(d, 0.5);
                }
            }
        }
        if !(look || self.speedbrake.dataref.is_some()) {
            return;
        }
        if let Some(d) = self.xplane_speedbrake {
            self.report(xplm, d);
            if let Some(command) = REQUESTED.swap(0, Ordering::Relaxed).checked_sub(1) {
                let before = xplm.get_f(d);
                let handle = commanded_handle(command, before);
                xplm.set_f(d, handle);
                self.drag = Drag::default();
                self.reported = Some((command, before, REPORT_TICKS));
                self.speedbrake.write(xplm, speedbrake_fraction(handle < 0., handle as f64) as f32);
                return;
            }
        }
        match self.drag.step(self.speedbrake.moved(xplm)) {
            Step::Send(lever) => {
                if let Some(d) = self.xplane_speedbrake {
                    xplm.set_f(d, xplane_speedbrake_for_lever(lever as f64) as f32);
                }
            }
            Step::Hold => {}
            Step::Follow => {
                let armed = vars.read(&self.armed) != 0.;
                self.speedbrake.write(xplm, speedbrake_fraction(armed, vars.read(&self.handle)) as f32);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::prim::SimReadings;

    #[test]
    fn the_sidestick_sits_mid_clip_when_centred() {
        assert_eq!(sidestick_fraction(0.), 0.5);
        assert_eq!(sidestick_fraction(-1.), 0.);
        assert_eq!(sidestick_fraction(1.), 1.);
        assert_eq!(sidestick_fraction(3.), 1.);
    }

    #[test]
    fn the_speedbrake_lever_has_armed_retracted_and_full_positions() {
        assert_eq!(speedbrake_fraction(true, 0.7), 0.);
        assert_eq!(speedbrake_fraction(false, 0.), 9. / 19.);
        assert!((speedbrake_fraction(false, 0.5) - 14. / 19.).abs() < 1e-12, "half way between the two");
        assert_eq!(speedbrake_fraction(false, 1.), 1.);
    }

    /// A lever dragged once kept sending that position, and the hardware
    /// speedbrake axis had no effect after that.
    #[test]
    fn a_drag_of_the_speedbrake_lever_sends_each_position_once_and_ends() {
        let mut drag = Drag::default();
        assert_eq!(drag.step(None), Step::Follow);
        assert_eq!(drag.step(Some(0.35)), Step::Send(0.35));
        assert_eq!(drag.step(Some(0.367)), Step::Send(0.367));
        for _ in 1..DRAG_REST_TICKS {
            assert_eq!(drag.step(Some(0.367)), Step::Hold);
        }
        assert_eq!(drag.step(Some(0.367)), Step::Follow, "the drag is over");
        assert_eq!(drag.step(None), Step::Follow);
        assert_eq!(drag.step(Some(0.367)), Step::Send(0.367), "a new drag to the same place counts");
    }

    #[test]
    fn dragging_the_speedbrake_lever_reaches_x_planes_handle_and_back() {
        assert_eq!(xplane_speedbrake_for_lever(0.), -0.5);
        for handle in [0., 0.25, 0.5, 1.] {
            let back = xplane_speedbrake_for_lever(speedbrake_fraction(false, handle));
            assert!((back - handle).abs() < 1e-12, "{handle} -> {back}");
        }
    }

    const RATIO: &str = "sim/cockpit2/controls/speedbrake_ratio";

    /// The lever and handle in a simulated X-Plane, with the plugin's own
    /// reading of the handle into the spoiler variables.
    struct Rig {
        xplm: &'static Xplm,
        vars: Vars,
        levers: CockpitLevers,
        lever: DataRef,
        ratio: DataRef,
    }

    impl Rig {
        fn new() -> Self {
            REQUESTED.store(0, Ordering::Relaxed);
            let xplm: &'static Xplm = Box::leak(Box::new(Xplm::memory()));
            let mut vars = Vars::new(xplm);
            let levers = CockpitLevers::new(&mut vars, xplm);
            let (lever, ratio) = (xplm.find(SPEEDBRAKE).unwrap(), xplm.find(RATIO).unwrap());
            let mut rig = Self { xplm, vars, levers, lever, ratio };
            rig.ticks(3);
            rig
        }

        fn ticks(&mut self, n: usize) {
            for _ in 0..n {
                let (armed, handle) = SimReadings::spoilers_from_xplane(self.xplm.get_f(self.ratio) as f64);
                self.vars.write(&self.levers.armed, armed as u8 as f64);
                self.vars.write(&self.levers.handle, handle);
                self.levers.update(&mut self.vars, self.xplm);
            }
        }

        fn drag(&mut self, to: f32) {
            self.xplm.set_f(self.lever, to);
            self.ticks(DRAG_REST_TICKS as usize + 5);
        }

        fn command(&mut self, name: &str) -> c_int {
            let i = SPEEDBRAKE_COMMANDS.iter().position(|c| c.ends_with(name)).unwrap();
            unsafe { on_speedbrake_command(std::ptr::null_mut(), 0, i as *mut c_void) }
        }

        /// A key: the plugin moves the handle.
        fn key(&mut self, name: &str) {
            assert_eq!(self.command(name), 0, "X-Plane must not carry it out as well");
            self.ticks(5);
        }

        fn at(&self) -> (f32, f32) {
            (self.xplm.get_f(self.ratio), self.xplm.get_f(self.lever))
        }
    }

    // One test: the command flag is shared, and tests run side by side.
    #[test]
    fn the_speedbrake_keys_work_after_the_lever_was_dragged() {
        let retracted = RETRACTED as f32;
        let mut rig = Rig::new();
        rig.key("down_all");
        assert_eq!(rig.at(), (1., 1.), "extend, never dragged");
        rig.key("up_all");
        assert_eq!(rig.at(), (0., retracted), "retract, never dragged");

        rig.drag(0.);
        assert_eq!(rig.at(), (-0.5, 0.), "armed by hand");
        rig.key("down_all");
        assert_eq!(rig.at(), (1., 1.), "extend after arming by hand");
        rig.key("up_all");
        assert_eq!(rig.at(), (0., retracted), "retract");

        rig.drag(1.);
        assert_eq!(rig.at(), (1., 1.), "out by hand");
        rig.key("up_all");
        assert_eq!(rig.at(), (0., retracted), "retract after extending by hand");

        rig.key("toggle");
        assert_eq!(rig.at(), (1., 1.), "toggle out");
        rig.key("toggle");
        assert_eq!(rig.at(), (0., retracted), "toggle in");
        rig.drag(0.);
        rig.key("toggle");
        assert_eq!(rig.at(), (1., 1.), "toggle from armed by hand");
        rig.drag(0.);
        rig.key("up_one");
        assert_eq!(rig.at(), (-0.5, 0.), "a step in leaves armed alone");
        for (key, handle) in [("down_one", 0.25), ("down_one", 0.5), ("down_one", 0.75), ("down_one", 1.), ("down_one", 1.)] {
            rig.key(key);
            assert_eq!(rig.at(), (handle, speedbrake_fraction(false, handle as f64) as f32), "steps out of armed");
        }
        for handle in [0.75, 0.5, 0.25, 0., 0.] {
            rig.key("up_one");
            assert_eq!(rig.at(), (handle, speedbrake_fraction(false, handle as f64) as f32), "steps in");
        }
        // From between two steps, to the next one.
        rig.drag(speedbrake_fraction(false, 0.8) as f32);
        rig.key("down_one");
        assert_eq!(rig.at().0, 1.);
        rig.drag(speedbrake_fraction(false, 0.8) as f32);
        rig.key("up_one");
        assert_eq!(rig.at().0, 0.75);

        // A key while the mouse still holds the lever wins.
        rig.xplm.set_f(rig.lever, 0.);
        rig.ticks(2);
        rig.key("down_one");
        assert_eq!(rig.at(), (0.25, speedbrake_fraction(false, 0.25) as f32));

        // A hardware axis still moves the handle after a key.
        rig.xplm.set_f(rig.ratio, 0.6);
        rig.ticks(5);
        assert_eq!(rig.at(), (0.6, speedbrake_fraction(false, 0.6f32 as f64) as f32));
    }
}
