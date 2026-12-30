//! Elevator power: in landing configuration X-Plane's elevators give about a third of the pitching moment the A380's
//! tail should, so FlyByWire's pitch law swings in altitude hold and hardly raises the nose in the flare.

const WING_AREA_M2: f64 = 845.0;
const CHORD_M: f64 = 12.3;
/// Pitching moment coefficient per radian of elevator from the tail's area, arm and elevator chord.
const TAIL_CM_PER_RAD: f64 = 0.74;
/// X-Plane's own share, fitted to two approaches at KEWR 04L (src/approach_sim.rs).
pub const XPLANE_CM_PER_RAD: f64 = 0.28;
pub const EXTRA_CM_PER_RAD: f64 = TAIL_CM_PER_RAD - XPLANE_CM_PER_RAD;

/// The pitching moment to add, N m, positive nose up, for the left and right elevators in degrees, trailing edge down.
pub fn extra_moment_nm(q_pa: f64, elevators_deg: &[f64; 2]) -> f64 {
    let mean = (elevators_deg[0] + elevators_deg[1]) / 2.;
    if !q_pa.is_finite() || !mean.is_finite() || disabled() {
        return 0.;
    }
    -EXTRA_CM_PER_RAD * q_pa.max(0.) * WING_AREA_M2 * CHORD_M * mean.to_radians()
}

fn disabled() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| std::env::var("FBW_PITCH_POWER").is_ok_and(|v| v.trim() == "0"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trailing_edge_up_raises_the_nose() {
        assert!(extra_moment_nm(3000., &[-5., -5.]) > 0.);
        assert!(extra_moment_nm(3000., &[5., 5.]) < 0.);
        assert_eq!(extra_moment_nm(3000., &[4., -4.]), 0.);
    }

    #[test]
    fn with_x_planes_own_share_the_elevator_has_the_tails_power() {
        let (q, up) = (3200., 10f64);
        let scale = q * WING_AREA_M2 * CHORD_M * up.to_radians();
        let total = extra_moment_nm(q, &[-up, -up]) / scale + XPLANE_CM_PER_RAD;
        assert!((total - TAIL_CM_PER_RAD).abs() < 1e-9, "{total}");
    }

    #[test]
    fn bad_readings_add_nothing() {
        assert_eq!(extra_moment_nm(f64::NAN, &[3., 3.]), 0.);
        assert_eq!(extra_moment_nm(3000., &[f64::NAN, 3.]), 0.);
        assert_eq!(extra_moment_nm(-5., &[-3., -3.]), 0.);
    }
}
