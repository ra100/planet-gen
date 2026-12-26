//! Auroras: where a planet's magnetic field guides particles into its air,
//! how high they glow and in which colours.
//!
//! The ovals follow the Feldstein-Starkov model (Starkov 1994, as tabulated
//! by Sigernes et al. 2011) and grow with the wind of the star against the
//! planet's field. Curtains and rays are drawn in `preview_cubemap.wgsl`.

use bytemuck::{Pod, Zeroable};

use crate::planet::DerivedProperties;

/// Aurora terms of the preview shader's uniforms, its `aurora_*` fields. All
/// zero draws none.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct AuroraUniforms {
    /// Brightness [0, 1]; 0 without air to glow.
    pub strength: f32,
    /// Magnetic north pole in the planet's frame.
    pub pole: [f32; 3],
    /// Magnetic colatitudes of the oval's edges in radians, at midnight and
    /// at noon.
    pub inner_night: f32,
    pub inner_noon: f32,
    pub outer_night: f32,
    pub outer_noon: f32,
    /// Height of the curtains' lower edge, in planet radii.
    pub base: f32,
    /// Height over which their glow fades by e, in planet radii.
    pub scale: f32,
    /// Radius of the highest glow, in planet radii.
    pub top: f32,
    /// Weights of the emission colours: atomic oxygen (green, red above),
    /// nitrogen (blue-violet, pink lower edge) and hydrogen (rose).
    pub oxygen: f32,
    pub nitrogen: f32,
    pub hydrogen: f32,
    /// 1 without a global field: scattered patches in place of the ovals.
    pub patchy: f32,
    /// Fills the group up to a multiple of 16 bytes.
    pub padding: f32,
}

/// Pressure where auroral electrons stop: 105 km up on Earth.
const STOPPING_PRESSURE_BAR: f32 = 2.7e-7;
/// Air thinner than this shows no aurora.
const FAINTEST_AIR_BAR: f32 = 1.0e-5;

fn ramp(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Global magnetic field [0, 1]. A core keeps churning while plates, or a
/// giant's convection, carry its heat away (Nimmo & Stevenson 2000), and
/// orders itself into a dipole while the planet turns fast enough (Olson &
/// Christensen 2006). So Earth and the giants have one; Venus and Mars do not.
pub fn magnetic_field(derived: &DerivedProperties) -> f32 {
    let days = std::f32::consts::TAU / derived.rotation_rate_rad_s.abs().max(1.0e-9) / 86_400.0;
    let churning = (1.0 - derived.stagnant_lid).max(derived.envelope);
    (churning * (1.0 - ramp(5.0, 40.0, days))).clamp(0.0, 1.0)
}

impl AuroraUniforms {
    /// `activity` runs from a quiet night (Kp 1) at 0 to a storm (Kp 7) at 1.
    pub fn from_derived(
        derived: &DerivedProperties,
        activity: f32,
        star_distance_au: f32,
        axial_tilt_deg: f32,
        seed: u32,
    ) -> Self {
        let pressure =
            derived
                .surface_pressure_bar
                .max(if derived.envelope > 0.5 { 1.0 } else { 0.0 });
        if activity <= 0.0 || pressure <= FAINTEST_AIR_BAR {
            return Self::default();
        }
        let activity = activity.min(1.0);

        // The open field lines of the polar cap reach farther toward the
        // equator where the star's wind presses harder: sin² of the edge is
        // the inverse of the magnetopause distance, which goes with the wind's
        // pressure (1/d²) to the power -1/6.
        let wind = star_distance_au.max(0.01).powf(-1.0 / 6.0);
        let edge = |degrees: f32| (degrees.to_radians().sin() * wind).min(0.95).asin();

        let scale_height = derived.rayleigh_scale_height_km();
        let radius = derived.radius_km.max(1.0);
        // The upper air is colder than the ground, hence 0.82. Below the 1 bar
        // level a thick atmosphere only gets warmer, not much taller.
        let base = 0.82 * scale_height * (pressure.min(1.0) / STOPPING_PRESSURE_BAR).ln() / radius;

        let gases = if derived.envelope > 0.5 {
            crate::gases::Composition::GIANT
        } else {
            derived.gases
        };
        // Sunlight that oxygen absorbs heats Earth's upper air and stretches it.
        let scale = (1.5 + 1.5 * (gases.o2 / 0.1).min(1.0)) * scale_height / radius;
        // Sunlight splits carbon dioxide, so Mars and Venus glow green too.
        let share = |amount: f32, enough: f32| (amount / enough).clamp(0.0, 1.0).sqrt();

        Self {
            strength: activity,
            pole: magnetic_pole(derived, axial_tilt_deg, seed),
            inner_night: edge(19.5 - 2.7 * activity),
            inner_noon: edge(12.8 + 2.4 * activity),
            outer_night: edge(22.5 + 7.6 * activity),
            outer_noon: edge(14.8 + 4.7 * activity),
            base,
            scale,
            top: 1.0 + base + 10.0 * scale,
            oxygen: share(gases.o2 + 0.3 * gases.co2, 0.1),
            nitrogen: share(gases.n2, 0.7),
            hydrogen: share(gases.h2 + 0.5 * gases.ch4, 0.5),
            patchy: 1.0 - ramp(0.1, 0.4, magnetic_field(derived)),
            padding: 0.0,
        }
    }
}

/// Fields lean 4° to 14° from the spin axis (Earth 9°, Jupiter 10°), those of
/// ice giants about 50° (Uranus 59°, Neptune 47°).
fn magnetic_pole(derived: &DerivedProperties, axial_tilt_deg: f32, seed: u32) -> [f32; 3] {
    let hash = seed.wrapping_mul(0x9E37_79B9) ^ 0x5bd1_e995;
    let unit = |shift: u32| ((hash >> shift) & 0xffff) as f32 / 65_535.0;
    let lean = 4.0 + 10.0 * unit(0) + derived.ice_giant * derived.envelope * 42.0;
    let (sin_lean, cos_lean) = lean.to_radians().sin_cos();
    let (sin_turn, cos_turn) = (std::f32::consts::TAU * unit(16)).sin_cos();
    // Spin axis (0, cos tilt, sin tilt), as in climate.wgsl.
    let (sin_tilt, cos_tilt) = axial_tilt_deg.to_radians().sin_cos();
    [
        sin_lean * cos_turn,
        cos_lean * cos_tilt - sin_lean * sin_turn * sin_tilt,
        cos_lean * sin_tilt + sin_lean * sin_turn * cos_tilt,
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{presets, scene};

    fn aurora(preset: &str, activity: f32) -> (DerivedProperties, AuroraUniforms) {
        let file = presets::preset_file(preset);
        let derived = scene::derived(&file);
        let aurora = AuroraUniforms::from_derived(
            &derived,
            activity,
            file.star_distance_au,
            file.axial_tilt_deg,
            file.seed,
        );
        (derived, aurora)
    }

    #[test]
    fn earth_glows_where_and_as_high_as_measured() {
        let (derived, quiet) = aurora("EARTH", 0.2);
        let (_, storm) = aurora("EARTH", 1.0);
        let base_km = quiet.base * derived.radius_km;
        assert!((90.0..120.0).contains(&base_km), "{base_km} km");
        let edge = quiet.outer_night.to_degrees();
        assert!((22.0..27.0).contains(&edge), "{edge}°");
        assert!(storm.outer_night > quiet.outer_night && storm.inner_night < quiet.inner_night);
        assert!(quiet.outer_noon < quiet.outer_night);
        assert_eq!(quiet.patchy, 0.0);
        let length: f32 = quiet.pole.iter().map(|c| c * c).sum();
        assert!((length - 1.0).abs() < 1.0e-5);
    }

    #[test]
    fn only_churning_fast_worlds_have_a_magnetic_field() {
        for name in ["EARTH", "JUPITER", "SATURN", "NEPTUNE"] {
            assert_eq!(aurora(name, 0.5).1.patchy, 0.0, "{name}");
        }
        for name in ["MARS", "VENUS"] {
            assert_eq!(aurora(name, 0.5).1.patchy, 1.0, "{name}");
        }
    }

    #[test]
    fn no_air_or_no_activity_means_no_aurora() {
        assert_eq!(aurora("MOON", 1.0).1, AuroraUniforms::default());
        assert_eq!(aurora("EARTH", 0.0).1, AuroraUniforms::default());
    }

    #[test]
    fn the_air_picks_the_colour() {
        let earth = aurora("EARTH", 0.5).1;
        let jupiter = aurora("JUPITER", 0.5).1;
        assert!(earth.oxygen > 0.9 && earth.hydrogen < 0.05);
        assert!(jupiter.hydrogen > 0.9 && jupiter.oxygen < 0.05);
        assert!(aurora("MARS", 0.5).1.oxygen > 0.9);
    }
}
