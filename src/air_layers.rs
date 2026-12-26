//! Thin layers high in the air: airglow, night-shining clouds and detached
//! dust, and the haze above a cloud deck. Each is a spherical shell at the
//! height where it was measured, too thin to change the sky's tables.
//!
//! Heights are given as the pressure there, so they follow a planet's gravity,
//! temperature and air. `high_layers` in `preview_cubemap.wgsl` draws them.

use bytemuck::{Pod, Zeroable};

use crate::planet::DerivedProperties;

pub const LAYERS: usize = 4;

/// One shell, `AirLayer` in the preview shader. All zero draws nothing.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct AirLayer {
    /// Radius of the middle, in planet radii.
    pub radius: f32,
    /// Standard deviation of the density around it, in planet radii.
    pub spread: f32,
    /// Vertical optical depth.
    pub depth: f32,
    /// Asymmetry of the scattering, 1 = all forward.
    pub asymmetry: f32,
    /// Colour of the scattered light, or of the layer's own glow.
    pub color: [f32; 3],
    /// Brightness of the layer's own light at night, seen from above.
    pub glow: f32,
    /// Sine of the latitude where the layer starts, toward the pole of
    /// `hemisphere` (1 north, -1 south, 0 everywhere).
    pub from_latitude: f32,
    pub hemisphere: f32,
    /// Strength of waves and gaps along the layer.
    pub waves: f32,
    /// Fills the layer up to a multiple of 16 bytes.
    pub padding: f32,
}

/// Air thinner than this holds no layers worth drawing.
const FAINTEST_AIR_BAR: f32 = 1.0e-5;

fn ramp(low: f32, high: f32, value: f32) -> f32 {
    let t = ((value - low) / (high - low)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// Global haze of the planet, as the preview draws it.
#[derive(Copy, Clone, Debug, Default)]
pub struct Haze {
    pub opacity: f32,
    /// 0 = sulphuric acid, 1 = organic smog.
    pub tint: f32,
}

impl Haze {
    /// Radius of the globe that an observer sees, in planet radii: thick haze
    /// hides the ground's edge.
    pub fn visible_radius(self, derived: &DerivedProperties) -> f32 {
        self.shape(derived.rayleigh_scale_height_km() / derived.radius_km.max(1.0))
            .1
    }

    /// E-folding height and the radius where a ray past the edge crosses
    /// optical depth one, in planet radii: `haze_scale_height` and
    /// `haze_top_radius` in the preview shader.
    fn shape(self, scale_height: f32) -> (f32, f32) {
        let depth = -(1.0 - 0.9975 * self.opacity.clamp(0.0, 1.0)).ln();
        let height = scale_height * (0.35 + (2.4 - 0.35) * self.tint);
        let tangent = depth * (std::f32::consts::TAU / height).sqrt();
        (height, 1.0 + height * tangent.max(1.0).ln())
    }
}

/// The layers this air has. `amount` scales them, 0 = none.
pub fn from_derived(
    derived: &DerivedProperties,
    haze: Haze,
    amount: f32,
    season: f32,
    axial_tilt_deg: f32,
) -> [AirLayer; LAYERS] {
    let mut layers = [AirLayer::default(); LAYERS];
    let pressure = derived.surface_pressure_bar;
    if amount <= 0.0 || pressure <= FAINTEST_AIR_BAR || derived.envelope > 0.5 {
        return layers;
    }
    let amount = amount.min(1.0);
    let scale = derived.rayleigh_scale_height_km() / derived.radius_km.max(1.0);
    // The upper air is colder than the ground, hence 0.82. Below the 1 bar
    // level a thick atmosphere only gets warmer, not much taller.
    let radius = |bar: f32| 1.0 + 0.82 * scale * (pressure.min(1.0) / bar).ln().max(0.0);

    // Oxygen atoms that sunlight split by day find each other again at night:
    // green at 97 km, 10 km thick, and a faint, broad red layer near 250 km.
    // Split carbon dioxide gives Mars and Venus a fainter one.
    let atoms = (derived.gases.o2 / 0.1).min(1.0).sqrt();
    let atoms = atoms.max(0.4 * derived.gases.co2.min(1.0).sqrt());
    if atoms > 0.01 {
        layers[0] = AirLayer {
            radius: radius(3.8e-7),
            spread: 0.52 * scale,
            color: [0.35, 1.0, 0.25],
            glow: 0.0024 * atoms * amount,
            waves: 0.25,
            ..AirLayer::default()
        };
        let green = layers[0].radius - 1.0;
        layers[1] = AirLayer {
            radius: 1.0 + 2.5 * green,
            spread: 0.55 * green,
            color: [1.0, 0.16, 0.08],
            glow: 0.0006 * atoms * amount,
            waves: 0.15,
            ..AirLayer::default()
        };
    }

    let dusty = derived.dust * (1.0 - ramp(0.05, 0.3, pressure));
    let subsolar = axial_tilt_deg.to_radians().sin() * ((season - 0.5) * 2.0).clamp(-1.0, 1.0);
    if dusty > 0.0 {
        // Mars: ice and dust some 60 km up, away from the poles (Sefton-Nash
        // et al. 2013).
        layers[2] = AirLayer {
            radius: radius(5.4e-5),
            spread: 0.17 * scale,
            depth: 0.012 * dusty * amount,
            asymmetry: 0.6,
            color: [0.86, 0.92, 1.0],
            waves: 0.9,
            ..AirLayer::default()
        };
    } else if haze.opacity <= 0.5 && derived.ocean_fraction > 0.05 && derived.liquid_water > 0.0 {
        // Night-shining clouds: ice 83 km over the summer pole, the coldest
        // air of the planet. Grains of 50 nm scatter blue light best.
        layers[2] = AirLayer {
            radius: radius(3.2e-6),
            spread: 0.16 * scale,
            depth: 0.006 * ramp(0.12, 0.3, subsolar.abs()) * amount,
            asymmetry: 0.3,
            color: [0.38, 0.72, 1.0],
            from_latitude: 55.0f32.to_radians().sin(),
            hemisphere: if subsolar < 0.0 { -1.0 } else { 1.0 },
            waves: 0.8,
            ..AirLayer::default()
        };
    }

    if haze.opacity > 0.5 {
        let (height, top) = haze.shape(scale);
        // Smog: Titan's detached layer, some 500 km up and well clear of the main
        // haze. Acid: Venus's upper haze of finer droplets, 70 to 90 km up.
        let smog = haze.tint > 0.5;
        layers[3] = AirLayer {
            radius: top + height * if smog { 7.0 } else { 2.6 },
            spread: height * if smog { 0.35 } else { 1.0 },
            depth: if smog { 0.004 } else { 0.03 } * amount,
            asymmetry: if smog { 0.6 } else { 0.5 },
            color: if smog {
                [0.42, 0.52, 1.0]
            } else {
                [0.86, 0.94, 1.0]
            },
            ..AirLayer::default()
        };
    }
    layers.map(|layer| {
        if layer.depth > 0.0 || layer.glow > 0.0 {
            layer
        } else {
            AirLayer::default()
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{presets, scene};

    fn layers(preset: &str, season: f32, amount: f32) -> (DerivedProperties, [AirLayer; LAYERS]) {
        let mut file = presets::preset_file(preset);
        file.season = season;
        file.high_layers = amount;
        let derived = scene::derived(&file);
        let uniforms = scene::preview_uniforms(&file, &derived, None);
        (derived, uniforms.high_layers)
    }

    #[test]
    fn layers_stand_where_they_were_measured() {
        let km = |preset: &str, index: usize| {
            let (derived, layers) = layers(preset, 1.0, 0.5);
            (layers[index].radius - 1.0) * derived.radius_km
        };
        let near = |value: f32, low: f32, high: f32| {
            assert!((low..high).contains(&value), "{value} km");
        };
        near(km("EARTH", 0), 88.0, 106.0);
        near(km("EARTH", 1), 200.0, 280.0);
        near(km("EARTH", 2), 76.0, 90.0);
        near(km("MARS", 2), 50.0, 75.0);
        near(km("TITAN", 3), 350.0, 600.0);
        near(km("VENUS", 3), 20.0, 95.0);
    }

    #[test]
    fn night_shining_clouds_belong_to_the_summer_pole() {
        assert_eq!(layers("EARTH", 0.5, 1.0).1[2], AirLayer::default());
        assert_eq!(layers("EARTH", 1.0, 1.0).1[2].hemisphere, 1.0);
        assert_eq!(layers("EARTH", 0.0, 1.0).1[2].hemisphere, -1.0);
        assert_eq!(layers("TITAN", 0.0, 1.0).1[2], AirLayer::default());
    }

    #[test]
    fn no_air_or_no_amount_means_no_layers() {
        let none = [AirLayer::default(); LAYERS];
        assert_eq!(layers("MOON", 1.0, 1.0).1, none);
        assert_eq!(layers("EARTH", 1.0, 0.0).1, none);
    }
}
