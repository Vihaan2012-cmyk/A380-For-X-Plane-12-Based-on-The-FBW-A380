//! Roll control power: X-Plane's blade elements give the ailerons about a quarter of the rolling moment FlyByWire's lateral law inverts.

const WING_AREA_M2: f64 = 845.0;
const SEMISPAN_M: f64 = 39.9;
/// The law's plant (A380LateralNormalLaw.cpp `L_xi`): rolling moment q S s per radian of roll order.
const LAW_CL_PER_RAD: f64 = 1.0;
/// The roll inertia that plant assumes, kg m^2: the same `L_xi` divides its moment by this to get an acceleration.
const LAW_IXX_KG_M2: f64 = 9.0e7;
/// Span-weighted mean aileron per roll order below 220 kt: inner and mid 1.25, outer 0.5 (A380PrimComputerFctl.cpp).
const AILERON_PER_ORDER: f64 = 0.92;
/// X-Plane's own rolling moment per radian of mean aileron: the 1.0.3 step recordings and strip theory on the .acf ailerons.
const XPLANE_CL_PER_RAD: f64 = 0.25;
/// Bounds on the inertia scale, so a bad read cannot run the plug away.
const SCALE_LIMITS: (f64, f64) = (0.3, 1.6);

/// The law orders a roll acceleration, so the moment it needs is its plant's times the aircraft's own roll inertia over the law's.
pub fn law_scale(roll_inertia_kg_m2: Option<f64>) -> f64 {
    match roll_inertia_kg_m2 {
        Some(i) if i.is_finite() && i > 0. => (i / LAW_IXX_KG_M2).clamp(SCALE_LIMITS.0, SCALE_LIMITS.1),
        _ => 1.,
    }
}

/// The rolling moment per radian of mean aileron to add to X-Plane's own.
pub fn extra_cl_per_rad(roll_inertia_kg_m2: Option<f64>) -> f64 {
    (LAW_CL_PER_RAD * law_scale(roll_inertia_kg_m2) / AILERON_PER_ORDER - XPLANE_CL_PER_RAD).max(0.)
}

/// Span-weighted mean of (left - right) / 2, trailing edge down degrees, over X-Plane's aileron sets.
pub fn mean_differential_deg(ailerons_deg: &[[f64; 2]; 2], spans: &[f64; 2]) -> f64 {
    let total: f64 = spans.iter().sum();
    (0..2).map(|k| spans[k] / total * (ailerons_deg[0][k] - ailerons_deg[1][k]) / 2.).sum()
}

/// The rolling moment to add, N m, positive right wing down.
pub fn extra_moment_nm(q_pa: f64, mean_differential_deg: f64, roll_inertia_kg_m2: Option<f64>) -> f64 {
    if !q_pa.is_finite() || !mean_differential_deg.is_finite() || disabled() {
        return 0.;
    }
    extra_cl_per_rad(roll_inertia_kg_m2) * q_pa.max(0.) * WING_AREA_M2 * SEMISPAN_M * mean_differential_deg.to_radians()
}

fn disabled() -> bool {
    static OFF: std::sync::OnceLock<bool> = std::sync::OnceLock::new();
    *OFF.get_or_init(|| std::env::var("FBW_ROLL_POWER").is_ok_and(|v| v.trim() == "0"))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// q S s per radian of roll order, divided by the inertia the law assumes.
    fn law_accel(q: f64, order_deg: f64) -> f64 {
        q * WING_AREA_M2 * SEMISPAN_M * order_deg.to_radians() / LAW_IXX_KG_M2
    }

    fn achieved_accel(q: f64, order_deg: f64, ixx: f64) -> f64 {
        let mean = AILERON_PER_ORDER * order_deg;
        let native = XPLANE_CL_PER_RAD * q * WING_AREA_M2 * SEMISPAN_M * mean.to_radians();
        (native + extra_moment_nm(q, mean, Some(ixx))) / ixx
    }

    #[test]
    fn at_the_laws_own_inertia_the_roll_power_is_the_laws() {
        let q = 0.6125 * (160. * 0.5144f64).powi(2);
        let order_deg = 5.;
        let mean = AILERON_PER_ORDER * order_deg;
        let native = XPLANE_CL_PER_RAD * q * WING_AREA_M2 * SEMISPAN_M * mean.to_radians();
        let law = LAW_CL_PER_RAD * q * WING_AREA_M2 * SEMISPAN_M * order_deg.to_radians();
        let total = native + extra_moment_nm(q, mean, Some(LAW_IXX_KG_M2));
        assert!((total / law - 1.).abs() < 1e-9, "{total} vs {law}");
        let fbw_l_xi = q * 845. * 39.9 / 9.0e7 * order_deg.to_radians();
        assert!((law / LAW_IXX_KG_M2 - fbw_l_xi).abs() < 1e-12);
    }

    /// The point of the scale: the law gets the roll acceleration it inverted for, at any weight.
    #[test]
    fn the_roll_acceleration_matches_the_law_across_the_load_range() {
        let q = 0.6125 * (160. * 0.5144f64).powi(2);
        for ixx in [4.37e7, 4.7e7, 6.3e7, 8.9e7, 1.08e8] {
            let want = law_accel(q, 5.);
            let got = achieved_accel(q, 5., ixx);
            assert!((got / want - 1.).abs() < 1e-9, "Ixx {ixx:e}: {got} vs {want}");
        }
    }

    /// An unflown aircraft's empty inertia is about half the law's, so the plug is about half what it was.
    #[test]
    fn a_light_aircraft_gets_less_plug_than_a_heavy_one() {
        let light = extra_cl_per_rad(Some(4.37e7));
        let heavy = extra_cl_per_rad(Some(1.08e8));
        let unknown = extra_cl_per_rad(None);
        assert!(light > 0.2 && light < 0.35, "{light}");
        assert!(heavy > unknown, "{heavy} vs {unknown}");
        assert!((unknown - (1. / AILERON_PER_ORDER - XPLANE_CL_PER_RAD)).abs() < 1e-12);
        assert_eq!(law_scale(Some(0.)), 1.);
        assert_eq!(law_scale(Some(f64::NAN)), 1.);
        assert_eq!(law_scale(Some(1e12)), SCALE_LIMITS.1);
    }

    #[test]
    fn left_trailing_edge_down_rolls_right() {
        let a = [[4., 6.], [-4., -6.]];
        let d = mean_differential_deg(&a, &[1., 1.]);
        assert!((d - 5.).abs() < 1e-12);
        assert!(extra_moment_nm(4000., d, Some(4.7e7)) > 0.);
        assert_eq!(mean_differential_deg(&[[3., 3.], [3., 3.]], &[1., 2.]), 0., "symmetric droop adds nothing");
    }

    #[test]
    fn the_total_is_over_four_times_x_planes_own_at_the_laws_inertia() {
        let ratio = (extra_cl_per_rad(Some(LAW_IXX_KG_M2)) + XPLANE_CL_PER_RAD) / XPLANE_CL_PER_RAD;
        assert!(ratio > 4.0 && ratio < 5.0, "{ratio}");
        assert_eq!(extra_moment_nm(f64::NAN, 3., None), 0.);
        assert_eq!(extra_moment_nm(-5., 3., None), 0.);
    }
}
