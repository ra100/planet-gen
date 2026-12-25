//! Light-scattering tables for the preview's sky.
//!
//! The preview shader marches each view ray through the air once. What it
//! cannot afford per sample is precomputed here, following Hillaire (2020),
//! "A Scalable and Production Ready Sky and Atmosphere Rendering Technique":
//! sunlight reaching any height, light scattered more than once, and the
//! skylight falling on the ground. The tables are small enough to compute on
//! the CPU whenever the air changes, which spares browsers another shader.
//!
//! Lengths are in planet radii. The optical properties mirror
//! `atmosphere_extinction` in preview_cubemap.wgsl.

use crate::preview::PreviewUniforms;

pub const TRANSMITTANCE_SIZE: [u32; 2] = [128, 32];
pub const MULTIPLE_SCATTERING_SIZE: [u32; 2] = [64, 16];
pub const SKYLIGHT_SIZE: [u32; 2] = [64, 1];

/// Sine of the lowest sun elevation in the skylight table, about -14.5°.
const SKYLIGHT_LOWEST_SUN: f32 = -0.25;
/// Mean reflectance of the ground below the sky.
const GROUND_ALBEDO: f32 = 0.3;

/// Molecular (Rayleigh) scattering of Earth air at 1 bar, per km.
const RAYLEIGH: Rgb = [0.005_802, 0.013_558, 0.033_100];
const AEROSOL_SCATTERING: f32 = 0.003_996;
const AEROSOL_EXTINCTION: f32 = 0.004_440;
const AEROSOL_ASYMMETRY: f32 = 0.76;
/// Aerosol scale height relative to the gas.
const AEROSOL_HEIGHT: f32 = 0.15;
/// Ozone absorption at the layer's peak, per km: Bruneton's (2017) 0.001881 in
/// green, scaled by the Chappuis band's cross sections near 610 and 465 nm,
/// the colours of the display's red and blue. The usual values for 680 and
/// 440 nm turn every twilight magenta.
const OZONE: Rgb = [0.002_620, 0.001_881, 0.000_230];
/// Centre and half width of the ozone layer in gas scale heights: 25 and
/// 15 km over Earth's 8 km.
const OZONE_LAYER: [f32; 2] = [3.125, 1.875];
/// Methane absorption per km at 1 bar: the cross sections of Karkoschka (1994)
/// over the display's colours, for light that crossed 5 km. Longer paths lose
/// less per km, because the middle of each band is black by then.
const METHANE: Rgb = [0.061, 0.019, 0.0028];
const DUST_OPTICAL_DEPTH: f32 = 0.25;
const DUST_ALBEDO: Rgb = [0.97, 0.90, 0.68];
const DUST_FORWARD: f32 = 0.4225;
const DUST_ASYMMETRY: f32 = 0.395;

type Rgb = [f32; 3];

/// What the air consists of; equal values give equal tables.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Atmosphere {
    /// Relative to Earth air at 1 bar.
    pub density: f32,
    /// Top of the shell, twelve gas scale heights.
    pub height: f32,
    pub radius_km: f32,
    pub dust: f32,
    /// Relative to Earth's ozone column.
    pub ozone: f32,
    /// Molecular scattering per bar relative to Earth's air.
    pub rayleigh: f32,
    /// Volume share of methane.
    pub methane: f32,
}

/// RGBA rows, alpha unused.
#[derive(Debug, Clone, PartialEq)]
pub struct Table {
    pub size: [u32; 2],
    pub texels: Vec<[f32; 4]>,
}

/// Values are relative to the sunlight above the atmosphere.
#[derive(Debug, Clone, PartialEq)]
pub struct Tables {
    /// Sunlight left at a height, by sun elevation (`transmittance_uv`).
    pub transmittance: Table,
    /// Radiance scattered into any direction by light that was scattered or
    /// reflected before, per unit of scattering coefficient. Columns: sine of
    /// the sun elevation from -1 to 1. Rows: square root of the height.
    pub multiple_scattering: Table,
    /// Irradiance of the sky on level ground. Columns: sine of the sun
    /// elevation from [`SKYLIGHT_LOWEST_SUN`] to 1.
    pub skylight: Table,
}

struct Medium {
    /// Scattering that keeps a direction, with its phase asymmetry.
    rayleigh: Rgb,
    aerosol: f32,
    dust: Rgb,
    extinction: Rgb,
}

impl Medium {
    fn scattering(&self, channel: usize) -> f32 {
        self.rayleigh[channel] + self.aerosol + self.dust[channel]
    }
}

impl Atmosphere {
    pub fn from_uniforms(uniforms: &PreviewUniforms) -> Self {
        Self {
            density: uniforms.atmosphere_density.max(0.0) * uniforms.show_atmosphere_layer,
            height: uniforms.atmosphere_height.max(0.0),
            radius_km: uniforms.planet_radius_km.max(1.0),
            dust: uniforms.rocky.dust.max(0.0),
            ozone: uniforms.ozone.max(0.0),
            rayleigh: uniforms.rayleigh.max(0.0),
            methane: uniforms.methane.max(0.0),
        }
    }

    /// False for a world without a visible sky; its tables are never read.
    pub fn is_visible(&self) -> bool {
        self.density > 0.001 && self.height > 0.0
    }

    fn scale_height(&self) -> f32 {
        (self.height / 12.0).max(1.0e-6)
    }

    fn medium(&self, altitude: f32) -> Medium {
        let heights = altitude.max(0.0) / self.scale_height();
        let gas = self.density * self.radius_km * (-heights).exp();
        let aerosol = self.density * self.radius_km * (-heights / AEROSOL_HEIGHT).exp();
        let dust = self.dust * DUST_OPTICAL_DEPTH / self.scale_height() * (-heights).exp();
        // A fixed column: a taller atmosphere spreads the same ozone thinner.
        let layer = (1.0 - (heights - OZONE_LAYER[0]).abs() / OZONE_LAYER[1]).max(0.0);
        let ozone = self.ozone * layer * 8.0 / self.scale_height();
        Medium {
            rayleigh: RAYLEIGH.map(|beta| beta * self.rayleigh * gas),
            aerosol: AEROSOL_SCATTERING * aerosol,
            dust: DUST_ALBEDO.map(|albedo| albedo * (1.0 - DUST_FORWARD) * dust),
            extinction: std::array::from_fn(|i| {
                RAYLEIGH[i] * self.rayleigh * gas
                    + METHANE[i] * self.methane * gas
                    + AEROSOL_EXTINCTION * aerosol
                    + OZONE[i] * ozone
                    + (1.0 - DUST_ALBEDO[i] * DUST_FORWARD) * dust
            }),
        }
    }

    /// Altitude after `distance` along a ray that leaves `altitude` at an
    /// angle of cosine `mu` to the vertical.
    fn altitude_along(altitude: f32, mu: f32, distance: f32) -> f32 {
        let radius = 1.0 + altitude;
        // Written as a difference of small terms: heights are far below the
        // rounding of 1 + height squared.
        let growth = distance * (2.0 * radius * mu + distance);
        altitude + growth / (radius + (radius * radius + growth).max(0.0).sqrt())
    }

    fn distance_to_top(&self, altitude: f32, mu: f32) -> f32 {
        let radius = 1.0 + altitude;
        let shell = (self.height - altitude) * (2.0 + self.height + altitude);
        (-radius * mu + (radius * radius * mu * mu + shell).max(0.0).sqrt()).max(0.0)
    }

    fn distance_to_ground(altitude: f32, mu: f32) -> Option<f32> {
        let radius = 1.0 + altitude;
        let discriminant = radius * radius * mu * mu - altitude * (2.0 + altitude);
        (mu < 0.0 && discriminant >= 0.0).then(|| (-radius * mu - discriminant.sqrt()).max(0.0))
    }

    fn compute_transmittance(&self) -> Table {
        const STEPS: u32 = 48;
        let tangent = (self.height * (2.0 + self.height)).sqrt();
        table(TRANSMITTANCE_SIZE, |x, y| {
            let horizon = tangent * y;
            let altitude = horizon * horizon / (1.0 + (1.0 + horizon * horizon).sqrt());
            let nearest = self.height - altitude;
            let distance = nearest + x * (horizon + tangent - nearest);
            let radius = 1.0 + altitude;
            let shell = (self.height - altitude) * (2.0 + self.height + altitude);
            let mu = if distance > 0.0 {
                ((shell - distance * distance) / (2.0 * radius * distance)).clamp(-1.0, 1.0)
            } else {
                1.0
            };
            let mut depth = [0.0; 3];
            for (start, end) in steps(STEPS, distance) {
                let height = Self::altitude_along(altitude, mu, 0.5 * (start + end));
                let extinction = self.medium(height).extinction;
                for i in 0..3 {
                    depth[i] += extinction[i] * (end - start);
                }
            }
            depth.map(|depth: f32| (-depth).exp())
        })
    }

    /// Sunlight at `altitude`, zero below the horizon.
    fn sunlight(&self, transmittance: &Table, altitude: f32, mu: f32) -> Rgb {
        if Self::distance_to_ground(altitude, mu).is_some() {
            return [0.0; 3];
        }
        let tangent = (self.height * (2.0 + self.height)).sqrt();
        let horizon = (altitude * (2.0 + altitude)).sqrt();
        let nearest = self.height - altitude;
        let distance = self.distance_to_top(altitude, mu);
        let x = (distance - nearest) / (horizon + tangent - nearest).max(1.0e-9);
        transmittance.sample(x, horizon / tangent)
    }

    fn compute_multiple_scattering(&self, transmittance: &Table) -> Table {
        const DIRECTIONS: usize = 32;
        const STEPS: u32 = 16;
        let directions = sphere_directions(DIRECTIONS);
        table(MULTIPLE_SCATTERING_SIZE, |x, y| {
            let altitude = self.height * y * y;
            let sun = 2.0 * x - 1.0;
            let sun_across = (1.0 - sun * sun).max(0.0).sqrt();
            let mut second_order = [0.0f32; 3];
            // Share of the light scattered here that is scattered again.
            let mut returned = [0.0f32; 3];
            for &[along_sun, _, up] in &directions {
                let ground = Self::distance_to_ground(altitude, up);
                let length = ground.unwrap_or_else(|| self.distance_to_top(altitude, up));
                let toward_sun = sun_across * along_sun + sun * up;
                let mut reaching = [1.0f32; 3];
                for (start, end) in steps(STEPS, length) {
                    let distance = 0.5 * (start + end);
                    let height = Self::altitude_along(altitude, up, distance);
                    let sun_there =
                        ((1.0 + altitude) * sun + distance * toward_sun) / (1.0 + height);
                    let medium = self.medium(height);
                    let light = self.sunlight(transmittance, height, sun_there);
                    for i in 0..3 {
                        let step = (-medium.extinction[i] * (end - start)).exp();
                        let scattered = medium.scattering(i) * reaching[i] * (1.0 - step)
                            / medium.extinction[i].max(1.0e-9);
                        second_order[i] += scattered * light[i] * ISOTROPIC;
                        returned[i] += scattered;
                        reaching[i] *= step;
                    }
                }
                if ground.is_some() {
                    let sun_there = (1.0 + altitude) * sun + length * toward_sun;
                    let light = self.sunlight(transmittance, 0.0, sun_there);
                    for i in 0..3 {
                        second_order[i] += reaching[i]
                            * light[i]
                            * sun_there.max(0.0)
                            * GROUND_ALBEDO
                            * std::f32::consts::FRAC_1_PI;
                    }
                }
            }
            std::array::from_fn(|i| {
                let count = DIRECTIONS as f32;
                // Every further order returns the same share again.
                second_order[i] / count / (1.0 - (returned[i] / count).min(0.99))
            })
        })
    }

    fn compute_skylight(&self, transmittance: &Table, multiple_scattering: &Table) -> Table {
        const DIRECTIONS: usize = 128;
        const STEPS: u32 = 24;
        let directions = sphere_directions(DIRECTIONS);
        table(SKYLIGHT_SIZE, |x, _| {
            let sun = SKYLIGHT_LOWEST_SUN + x * (1.0 - SKYLIGHT_LOWEST_SUN);
            let sun_across = (1.0 - sun * sun).max(0.0).sqrt();
            let mut irradiance = [0.0f32; 3];
            for &[along_sun, _, up] in directions.iter().filter(|direction| direction[2] > 0.0) {
                let toward_sun = sun_across * along_sun + sun * up;
                let rayleigh =
                    3.0 / (16.0 * std::f32::consts::PI) * (1.0 + toward_sun * toward_sun);
                let aerosol = henyey_greenstein(toward_sun, AEROSOL_ASYMMETRY);
                let dust = henyey_greenstein(toward_sun, DUST_ASYMMETRY);
                let mut reaching = [1.0f32; 3];
                for (start, end) in steps(STEPS, self.distance_to_top(0.0, up)) {
                    let distance = 0.5 * (start + end);
                    let height = Self::altitude_along(0.0, up, distance);
                    let sun_there = (sun + distance * toward_sun) / (1.0 + height);
                    let medium = self.medium(height);
                    let light = self.sunlight(transmittance, height, sun_there);
                    let ambient = multiple_scattering
                        .sample(0.5 * sun_there + 0.5, (height / self.height).sqrt());
                    for i in 0..3 {
                        let step = (-medium.extinction[i] * (end - start)).exp();
                        let source = light[i]
                            * (medium.rayleigh[i] * rayleigh
                                + medium.aerosol * aerosol
                                + medium.dust[i] * dust)
                            + ambient[i] * medium.scattering(i);
                        irradiance[i] += up * reaching[i] * source * (1.0 - step)
                            / medium.extinction[i].max(1.0e-9);
                        reaching[i] *= step;
                    }
                }
            }
            irradiance.map(|sum| sum * 4.0 * std::f32::consts::PI / DIRECTIONS as f32)
        })
    }
}

impl Tables {
    pub fn new(atmosphere: &Atmosphere) -> Self {
        if !atmosphere.is_visible() {
            let empty = |value| table([1, 1], |_, _| [value; 3]);
            return Self {
                transmittance: empty(1.0),
                multiple_scattering: empty(0.0),
                skylight: empty(0.0),
            };
        }
        let transmittance = atmosphere.compute_transmittance();
        let multiple_scattering = atmosphere.compute_multiple_scattering(&transmittance);
        let skylight = atmosphere.compute_skylight(&transmittance, &multiple_scattering);
        Self {
            transmittance,
            multiple_scattering,
            skylight,
        }
    }
}

impl Table {
    /// Bilinear lookup as the GPU does it, with the first and last texel
    /// centres at 0 and 1.
    fn sample(&self, x: f32, y: f32) -> Rgb {
        let [width, height] = self.size.map(|size| size as usize);
        let locate = |value: f32, size: usize| {
            let position = value.clamp(0.0, 1.0) * (size - 1) as f32;
            let low = (position as usize).min(size.saturating_sub(2));
            (low, (low + 1).min(size - 1), position - low as f32)
        };
        let (left, right, across) = locate(x, width);
        let (top, bottom, down) = locate(y, height);
        std::array::from_fn(|i| {
            let row = |row: usize| {
                let (a, b) = (
                    self.texels[row * width + left][i],
                    self.texels[row * width + right][i],
                );
                a + (b - a) * across
            };
            row(top) + (row(bottom) - row(top)) * down
        })
    }
}

const ISOTROPIC: f32 = 0.25 * std::f32::consts::FRAC_1_PI;

/// Evaluates `value` at texel centres placed from 0 to 1 in both directions.
fn table(size: [u32; 2], value: impl Fn(f32, f32) -> Rgb) -> Table {
    let place = |index: u32, count: u32| index as f32 / (count - 1).max(1) as f32;
    let texels = (0..size[1])
        .flat_map(|y| (0..size[0]).map(move |x| (x, y)))
        .map(|(x, y)| {
            let [r, g, b] = value(place(x, size[0]), place(y, size[1]));
            [r, g, b, 1.0]
        })
        .collect();
    Table { size, texels }
}

/// Splits `length` into steps that grow away from the start.
fn steps(count: u32, length: f32) -> impl Iterator<Item = (f32, f32)> {
    let edge = move |index: u32| {
        let t = index as f32 / count as f32;
        length * t * t
    };
    (0..count).map(move |index| (edge(index), edge(index + 1)))
}

/// Evenly spread unit vectors (Fibonacci sphere), z up.
fn sphere_directions(count: usize) -> Vec<[f32; 3]> {
    let golden_angle = std::f32::consts::PI * (3.0 - 5.0f32.sqrt());
    (0..count)
        .map(|index| {
            let z = 1.0 - (2 * index + 1) as f32 / count as f32;
            let (sin, cos) = (golden_angle * index as f32).sin_cos();
            let across = (1.0 - z * z).sqrt();
            [across * cos, across * sin, z]
        })
        .collect()
}

fn henyey_greenstein(cosine: f32, asymmetry: f32) -> f32 {
    let g2 = asymmetry * asymmetry;
    ISOTROPIC * (1.0 - g2) / (1.0 + g2 - 2.0 * asymmetry * cosine).powf(1.5)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn earth() -> Atmosphere {
        Atmosphere {
            density: 1.0,
            height: 96.0 / 6371.0,
            radius_km: 6371.0,
            dust: 0.0,
            ozone: 1.0,
            rayleigh: 1.0,
            methane: 0.0,
        }
    }

    fn skylight(tables: &Tables, elevation_deg: f32) -> Rgb {
        let sine = elevation_deg.to_radians().sin();
        let x = (sine - SKYLIGHT_LOWEST_SUN) / (1.0 - SKYLIGHT_LOWEST_SUN);
        tables.skylight.sample(x, 0.0)
    }

    #[test]
    fn sunlight_fades_and_reddens_toward_the_horizon() {
        let air = earth();
        let tables = Tables::new(&air);
        let zenith = air.sunlight(&tables.transmittance, 0.0, 1.0);
        // Vertical optical depth: scale height times the coefficients.
        for (i, light) in zenith.into_iter().enumerate() {
            let depth = 8.0 * RAYLEIGH[i] + 1.2 * AEROSOL_EXTINCTION + 15.0 * OZONE[i];
            assert!((light - (-depth).exp()).abs() < 0.004, "{light} {depth}");
        }
        let horizon = air.sunlight(&tables.transmittance, 0.0, 0.001);
        assert!(horizon[0] < 0.4 * zenith[0]);
        assert!(horizon[2] < 0.01 * horizon[0]);
        assert_eq!(
            air.sunlight(&tables.transmittance, 0.0, -0.01),
            [0.0; 3],
            "the ground blocks the sun"
        );
        assert!(air.sunlight(&tables.transmittance, 0.005, -0.01)[0] > 0.0);
    }

    #[test]
    fn skylight_matches_earth_from_noon_to_dusk() {
        let tables = Tables::new(&earth());
        // Diffuse share of the sunlight on clear days and twilight
        // illuminance against 128 klx above the air (Seidelmann 1992):
        // about 10 klx at noon, 400 lx at sunset, 3.4 lx at -6 degrees.
        for (elevation, low, high) in [
            (90.0, 0.05, 0.13),
            (0.0, 1.5e-3, 8.0e-3),
            (-6.0, 0.8e-5, 8.0e-5),
        ] {
            let [_, green, _] = skylight(&tables, elevation);
            println!("{elevation}: {:?}", skylight(&tables, elevation));
            assert!((low..high).contains(&green), "{elevation} degrees: {green}");
        }
    }

    #[test]
    fn ozone_keeps_twilight_blue() {
        let blueness = |ozone| {
            let tables = Tables::new(&Atmosphere { ozone, ..earth() });
            let [red, _, blue] = skylight(&tables, -4.0);
            blue / red
        };
        println!("{} {}", blueness(1.0), blueness(0.0));
        assert!(blueness(1.0) > 1.2 * blueness(0.0));
    }

    #[test]
    fn thick_and_thin_air_stay_finite_and_never_gain_light() {
        for (density, dust) in [(0.006, 1.0), (1.0, 0.0), (100.0, 0.0), (1.0, 1.0)] {
            let started = std::time::Instant::now();
            let tables = Tables::new(&Atmosphere {
                density,
                dust,
                ..earth()
            });
            println!(
                "{density} {dust}: {:?} {:?}",
                started.elapsed(),
                skylight(&tables, 90.0)
            );
            let all = [
                &tables.transmittance,
                &tables.multiple_scattering,
                &tables.skylight,
            ];
            for texel in all.iter().flat_map(|table| &table.texels) {
                assert!(texel.iter().all(|v| (0.0..=1.0).contains(v)), "{texel:?}");
            }
        }
    }

    #[test]
    fn no_air_needs_no_tables() {
        let tables = Tables::new(&Atmosphere {
            density: 0.0,
            ..earth()
        });
        assert_eq!(tables.transmittance.texels, [[1.0; 4]]);
        assert_eq!(tables.skylight.texels, [[0.0, 0.0, 0.0, 1.0]]);
    }
}
