//! Cloud synthesis: Earth-like cloud structure on top of the weather solver.
//!
//! The weather solver places condensate on a coarse grid (about 26 km per
//! texel on an Earth-size planet) and has no synoptic weather systems, so its
//! field reads as one wind-streaked texture everywhere. Synthesis keeps the
//! solver's fields as moisture and cloud-type hints and adds what satellite
//! cloud maps are made of:
//!
//! - a catalogue of synoptic systems ([`weather_systems`]): extratropical
//!   cyclones along the storm tracks, sized and counted from the most unstable
//!   baroclinic (Eady) wavelength, and tropical cyclones over warm ocean;
//! - per-pixel regimes in `cloud_synthesis.wgsl` (ITCZ convective clusters,
//!   trade cumulus, west-coast stratocumulus decks, cold-sector open cells,
//!   frontal stratiform, polar stratus, jet cirrus, dry subtropical land);
//! - a resolution-independent coverage remap, so a 2K and an 8K map of the
//!   same planet agree once downsampled while the 8K one resolves more detail.
//!
//! The catalogue is a pure function of the weather snapshot, so preview and
//! export build the same systems from the same snapshot.

use crate::climate::{
    cell_scale, hadley_edge_deg, storm_track_deg, subpolar_low_deg, temperature_contrast,
};
use crate::weather::WeatherSnapshot;
use bytemuck::{Pod, Zeroable};

/// Systems the shader loops over; the uniform array has this fixed size.
pub const MAX_CLOUD_SYSTEMS: usize = 60;
/// Of those, the most that lows and ridges of the storm tracks may take: the
/// rest is kept for tropical cyclones and polar lows.
const MAX_TRACK_SYSTEMS: usize = 44;

/// Extratropical (baroclinic) cyclone: comma cloud, fronts, dry slot.
pub const SYSTEM_EXTRATROPICAL: f32 = 0.0;
/// Tropical cyclone: eye, central dense overcast, spiral rainbands.
pub const SYSTEM_TROPICAL: f32 = 1.0;
/// Ridge between storm-track lows: subsidence clearing and anticyclonic flow.
pub const SYSTEM_ANTICYCLONE: f32 = 2.0;
/// Polar low or decaying occluded low poleward of the subpolar low: a small,
/// wound-up comma cloud (drawn with the extratropical template).
pub const SYSTEM_POLAR_LOW: f32 = 3.0;

const EARTH_ROTATION_RAD_S: f32 = 7.292_115e-5;
/// Most unstable Eady wavelength on Earth at 45 degrees latitude, km.
const EARTH_EADY_WAVELENGTH_KM: f32 = 4_000.0;
/// Tropical cyclone cloud-shield radius on Earth, km.
const EARTH_TROPICAL_RADIUS_KM: f32 = 800.0;
/// Most tropical cyclones Storms > Storm count can ask for.
pub const MAX_TROPICAL_CYCLONES: u32 = 8;
/// Storms > Intensity default: a mix of storms with and without an eye.
pub const DEFAULT_STORM_INTENSITY: f32 = 0.7;

/// One synoptic system, laid out as four `vec4<f32>` for `cloud_synthesis.wgsl`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct CloudSystemGpu {
    /// xyz unit centre in planet space, w angular radius (radians).
    pub center: [f32; 4],
    /// xyz unit east tangent at the centre (circulation frame), w kind.
    pub frame: [f32; 4],
    /// Life-cycle stage (0 open wave .. 1 occluded; a second variant for
    /// tropical cyclones), intensity (0-1), hemisphere (+1 north, -1 south),
    /// variant (0-1).
    pub shape: [f32; 4],
    /// Cold-front length (radii), front curvature, east-west aspect, front
    /// tilt. Tropical cyclones: eye radius (radii), spiral tightness (cot of
    /// the rainbands' crossing angle), shear direction (radians), shear (0-1).
    pub extra: [f32; 4],
}

/// Uniform block shared by the preview and the cloud export.
#[repr(C)]
#[derive(Copy, Clone, Debug, PartialEq, Pod, Zeroable)]
pub struct CloudSynthesisGpu {
    /// Strength (0 = solver field only), system count, climate moisture (0-1),
    /// wind strength (0-4; 0 with wind transport off).
    pub control: [f32; 4],
    /// Hadley edge, subpolar low and storm-track latitudes (degrees), and the
    /// relative rotation rate.
    pub climate: [f32; 4],
    /// Dense-air share (see [`dense_air`]) and the share of it that
    /// superrotates (slow rotators only); the rest is unused.
    pub air: [f32; 4],
    pub systems: [CloudSystemGpu; MAX_CLOUD_SYSTEMS],
}

impl Default for CloudSynthesisGpu {
    fn default() -> Self {
        Self::zeroed()
    }
}

impl CloudSynthesisGpu {
    /// Synthesis off: the shaders render the solver field unchanged.
    pub fn disabled() -> Self {
        Self::zeroed()
    }

    pub fn strength(&self) -> f32 {
        self.control[0]
    }

    pub fn system_count(&self) -> usize {
        self.control[1] as usize
    }

    /// Centres of the tropical cyclones that found a place, of those Storm
    /// count asks for: unit vectors in planet space.
    pub fn tropical_cyclones(&self) -> impl Iterator<Item = [f32; 3]> {
        self.systems[..self.system_count()]
            .iter()
            .filter(|system| system.frame[3] == SYSTEM_TROPICAL)
            .map(|system| [system.center[0], system.center[1], system.center[2]])
    }
}

/// Small deterministic generator (PCG-style) so the catalogue only depends on
/// the snapshot, never on platform RNG state.
struct Rng(u64);

impl Rng {
    fn new(seed: u32, stream: u32) -> Self {
        let mut rng = Self(
            (u64::from(seed) << 32 | u64::from(stream)).wrapping_mul(0x9e37_79b9_7f4a_7c15)
                ^ 0xd1b5_4a32_d192_ed03,
        );
        rng.next();
        rng.next();
        rng
    }

    fn next(&mut self) -> u32 {
        self.0 = self
            .0
            .wrapping_mul(6_364_136_223_846_793_005)
            .wrapping_add(1_442_695_040_888_963_407);
        let x = ((self.0 >> 18) ^ self.0) >> 27;
        let rot = (self.0 >> 59) as u32;
        (x as u32).rotate_right(rot)
    }

    /// Uniform in [0, 1).
    fn unit(&mut self) -> f32 {
        (self.next() >> 8) as f32 / (1u32 << 24) as f32
    }

    fn range(&mut self, low: f32, high: f32) -> f32 {
        low + (high - low) * self.unit()
    }
}

/// How far the weather has left Earth's regime for that of a thick
/// atmosphere: 0 up to 1.5 bar, 1 from 40 bar (Venus), in the logarithm of
/// the pressure. A heavy column holds its heat for years and carries it
/// poleward with little wind, so the contrast that feeds fronts and
/// hurricanes fades and broken cloud closes into a deep, streaked deck.
pub fn dense_air(surface_pressure_bar: f32) -> f32 {
    smooth_step(
        1.5_f32.ln(),
        40.0_f32.ln(),
        surface_pressure_bar.max(1.0e-3).ln(),
    )
}

/// Why no tropical cyclone can form on a planet.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum StormObstacle {
    /// The tropical sea is too cold to feed one.
    ColdSea,
    DryAir,
    /// Heavy air carries the heat away with little wind.
    ThickAir,
}

/// What keeps tropical cyclones from forming under `snapshot`'s climate, if
/// anything does. The tropics run about 12 C above the base temperature.
/// Earth's storms need a sea of about 26 C; from 22 C on a planet may have
/// them if the user asks for them.
pub fn storm_obstacle(snapshot: &WeatherSnapshot) -> Option<StormObstacle> {
    if snapshot.moisture <= 0.15 {
        Some(StormObstacle::DryAir)
    } else if dense_air(snapshot.surface_pressure_bar) >= 0.4 {
        Some(StormObstacle::ThickAir)
    } else if snapshot.base_temp_c + 12.0 < 22.0 {
        Some(StormObstacle::ColdSea)
    } else {
        None
    }
}

/// Unit vector from latitude/longitude in the circulation (tilted) frame.
fn circulation_direction(latitude: f32, longitude: f32, tilt: f32) -> [f32; 3] {
    // Pole of the circulation frame, matching `cs_pole()` in the shader and the
    // tilted latitude used by `climate_latitude`.
    let pole = [0.0, tilt.cos(), tilt.sin()];
    let e1 = [1.0, 0.0, 0.0];
    let e2 = cross(pole, e1);
    let (sin_lat, cos_lat) = latitude.sin_cos();
    let (sin_lon, cos_lon) = longitude.sin_cos();
    normalize([
        cos_lat * (cos_lon * e1[0] + sin_lon * e2[0]) + sin_lat * pole[0],
        cos_lat * (cos_lon * e1[1] + sin_lon * e2[1]) + sin_lat * pole[1],
        cos_lat * (cos_lon * e1[2] + sin_lon * e2[2]) + sin_lat * pole[2],
    ])
}

fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let length = (v[0] * v[0] + v[1] * v[1] + v[2] * v[2])
        .sqrt()
        .max(1.0e-12);
    [v[0] / length, v[1] / length, v[2] / length]
}

fn smooth_step(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

fn east_at(center: [f32; 3], tilt: f32) -> [f32; 3] {
    let pole = [0.0, tilt.cos(), tilt.sin()];
    normalize(cross(pole, center))
}

/// Builds the synoptic catalogue for `snapshot`. `is_ocean` reports whether a
/// planet-space direction is open water; tropical cyclones only form there.
///
/// Physics: cyclone spacing is the most unstable baroclinic wavelength, which
/// scales with the Rossby radius `N H / f` and therefore inversely with the
/// rotation rate. Storm tracks sit between the Hadley edge and the subpolar
/// low, shifted equatorward and strengthened in the winter hemisphere. Young
/// waves form on the equatorward side of the track and occlude poleward.
/// Tropical cyclones need warm water (a base temperature that puts the deep
/// tropics above about 26 C) and form at 10-25 degrees, mostly in the summer
/// hemisphere. Polar lows and decaying lows fill the caps poleward of the
/// subpolar low.
pub fn weather_systems(
    snapshot: &WeatherSnapshot,
    strength: f32,
    is_ocean: impl Fn([f32; 3]) -> bool,
) -> CloudSynthesisGpu {
    weather_systems_with_storms(snapshot, strength, DEFAULT_STORM_INTENSITY, is_ocean)
}

/// [`weather_systems`] with the Storms > Intensity control: 0 gives weak
/// tropical storms (a curved band around an exposed centre), ~0.5 a central
/// dense overcast without an eye, 1 major hurricanes with a clear eye, the
/// Dvorak sequence from curved band to eye pattern. Count and size come from
/// the snapshot's `storm_count` and `storm_size`.
pub fn weather_systems_with_storms(
    snapshot: &WeatherSnapshot,
    strength: f32,
    storm_intensity: f32,
    is_ocean: impl Fn([f32; 3]) -> bool,
) -> CloudSynthesisGpu {
    let storm_intensity = if storm_intensity.is_finite() {
        storm_intensity.clamp(0.0, 1.0)
    } else {
        DEFAULT_STORM_INTENSITY
    };
    let mut data = CloudSynthesisGpu::zeroed();
    let strength = if strength.is_finite() {
        strength.clamp(0.0, 1.0)
    } else {
        0.0
    };
    let rotation = (snapshot.rotation_rate_rad_s.abs() / EARTH_ROTATION_RAD_S).max(0.05);
    let dense = dense_air(snapshot.surface_pressure_bar);
    let pressure = snapshot.surface_pressure_bar;
    let hadley = hadley_edge_deg(rotation, snapshot.base_temp_c, pressure);
    let subpolar = subpolar_low_deg(rotation, pressure);
    let track = storm_track_deg(rotation, snapshot.base_temp_c, pressure);
    data.control = [
        strength,
        0.0,
        snapshot.moisture.clamp(0.0, 1.0),
        snapshot.wind_scale.clamp(0.0, 4.0),
    ];
    data.climate = [hadley, subpolar, track, rotation];
    let superrotation = dense * (1.0 - smooth_step(0.05, 0.3, rotation));
    data.air = [dense, superrotation, 0.0, 0.0];
    if strength <= 0.0 || snapshot.coverage <= 0.0 || snapshot.moisture <= 0.0 {
        return data;
    }

    let tilt = snapshot.axial_tilt_rad;
    let radius_km = snapshot.radius_km.max(100.0);
    // +1: northern summer, -1: northern winter.
    let season_sign = ((snapshot.season - 0.5) * 2.0).clamp(-1.0, 1.0)
        * (tilt / 23.44_f32.to_radians()).clamp(0.0, 1.5);
    let mut systems = Vec::with_capacity(MAX_CLOUD_SYSTEMS);

    // Baroclinic cyclones. The Coriolis parameter at the track latitude sets
    // the Rossby radius, so the wavelength follows 1 / (Omega sin(lat)).
    // Heavier air shrinks the eddies with the jets, not with the latitude the
    // track moves to.
    let track_rad = storm_track_deg(rotation, snapshot.base_temp_c, 1.0).to_radians();
    let wavelength_km = (EARTH_EADY_WAVELENGTH_KM / rotation
        * cell_scale(rotation, pressure)
        * (45.0_f32.to_radians().sin() / track_rad.sin().max(0.2)))
    .clamp(600.0, 12_000.0);
    // Cold, dry planets have weak baroclinic storms; hot ones keep them. They
    // feed on the temperature contrast (`climate_contrast`).
    let vigor = (snapshot.moisture.clamp(0.0, 1.0) * 0.6 + 0.4)
        * ((snapshot.base_temp_c + 40.0) / 55.0).clamp(0.2, 1.0)
        * temperature_contrast(pressure).min(1.2)
        * (1.0 - 0.8 * dense);
    for hemisphere in [1.0_f32, -1.0] {
        let mut rng = Rng::new(snapshot.seed, if hemisphere > 0.0 { 11 } else { 12 });
        // Winter hemisphere: stronger, more numerous, further equatorward.
        let winter = (-season_sign * hemisphere).clamp(-1.0, 1.0);
        let lat_center = track - 3.0 * winter;
        let circumference = std::f32::consts::TAU * radius_km * lat_center.to_radians().cos();
        let count = ((circumference / wavelength_km) * (1.0 + 0.12 * winter))
            .round()
            .clamp(2.0, 13.0) as usize;
        let phase = rng.unit() * std::f32::consts::TAU;
        let mut longitudes = Vec::with_capacity(count);
        for index in 0..count {
            if systems.len() >= MAX_TRACK_SYSTEMS {
                break;
            }
            let stage = rng.range(0.05, 1.0);
            // Young waves near the equatorward flank, occluded lows poleward.
            let latitude = (lat_center - 7.0 + 14.0 * stage + rng.range(-4.0, 4.0))
                .clamp(hadley + 4.0, 80.0)
                * hemisphere;
            let longitude = phase
                + std::f32::consts::TAU * (index as f32 + rng.range(-0.3, 0.3)) / count as f32;
            longitudes.push(longitude);
            let center = circulation_direction(latitude.to_radians(), longitude, tilt);
            let size_km = wavelength_km * 0.32 * rng.range(0.7, 1.3) * (1.0 - 0.15 * stage);
            let intensity = (rng.range(0.55, 1.0) * vigor * (1.0 + 0.15 * winter)).clamp(0.0, 1.0);
            let front_length = rng.range(2.0, 3.2);
            let curvature = rng.range(0.06, 0.2);
            let primary = CloudSystemGpu {
                center: [center[0], center[1], center[2], size_km / radius_km],
                frame: {
                    let east = east_at(center, tilt);
                    [east[0], east[1], east[2], SYSTEM_EXTRATROPICAL]
                },
                shape: [stage, intensity, hemisphere, rng.unit()],
                extra: [
                    front_length,
                    curvature,
                    rng.range(1.0, 1.45),
                    rng.range(-0.25, 0.3),
                ],
            };
            systems.push(primary);
            // Secondary frontal wave: mature lows often spawn a young wave on
            // their trailing cold front, 1.2-1.9 radii (1000-2000 km) away.
            if stage > 0.45 && rng.unit() < 0.55 && systems.len() < MAX_TRACK_SYSTEMS {
                let along = rng
                    .range(1.2, 1.9)
                    .min(0.8 * front_length)
                    .min(2_000.0 / size_km);
                let local = [0.06 - 0.32 * along - curvature * along * along, -along];
                let angle_radius = size_km / radius_km;
                let east = east_at(center, tilt);
                let north = cross(center, east);
                let offset = [
                    local[0] * east[0] + local[1] * hemisphere * north[0],
                    local[0] * east[1] + local[1] * hemisphere * north[1],
                    local[0] * east[2] + local[1] * hemisphere * north[2],
                ];
                let wave_center = normalize([
                    center[0] + angle_radius * offset[0],
                    center[1] + angle_radius * offset[1],
                    center[2] + angle_radius * offset[2],
                ]);
                let wave_east = east_at(wave_center, tilt);
                let wave_latitude = (wave_center[1] * tilt.cos() + wave_center[2] * tilt.sin())
                    .clamp(-1.0, 1.0)
                    .asin()
                    .to_degrees();
                // Waves only form on the baroclinic flank, poleward of the Hadley edge.
                if wave_latitude.abs() < hadley {
                    continue;
                }
                systems.push(CloudSystemGpu {
                    center: [
                        wave_center[0],
                        wave_center[1],
                        wave_center[2],
                        angle_radius * rng.range(0.5, 0.75),
                    ],
                    frame: [
                        wave_east[0],
                        wave_east[1],
                        wave_east[2],
                        SYSTEM_EXTRATROPICAL,
                    ],
                    shape: [
                        rng.range(0.0, 0.25),
                        intensity * rng.range(0.6, 0.9),
                        hemisphere,
                        rng.unit(),
                    ],
                    extra: [
                        rng.range(1.6, 2.6),
                        rng.range(0.04, 0.18),
                        rng.range(1.1, 1.5),
                        rng.range(-0.2, 0.3),
                    ],
                });
            }
        }
        // Ridges between consecutive lows, on the equatorward side of the track.
        for (index, &longitude) in longitudes.iter().enumerate() {
            if systems.len() >= MAX_TRACK_SYSTEMS {
                break;
            }
            let next = longitudes[(index + 1) % longitudes.len()]
                + if index + 1 == longitudes.len() {
                    std::f32::consts::TAU
                } else {
                    0.0
                };
            let latitude = (lat_center - 6.0 + rng.range(-4.0, 4.0)) * hemisphere;
            let center =
                circulation_direction(latitude.to_radians(), 0.5 * (longitude + next), tilt);
            let east = east_at(center, tilt);
            systems.push(CloudSystemGpu {
                center: [
                    center[0],
                    center[1],
                    center[2],
                    wavelength_km * 0.3 * rng.range(0.7, 1.2) / radius_km,
                ],
                frame: [east[0], east[1], east[2], SYSTEM_ANTICYCLONE],
                shape: [0.0, rng.range(0.5, 1.0), hemisphere, rng.unit()],
                extra: [0.0, 0.0, rng.range(1.2, 1.8), 0.0],
            });
        }
    }

    // Tropical cyclones over warm ocean (Storms > count, size, intensity).
    // The climate decides whether there can be any; the controls decide how
    // many, how large and how strong.
    let wanted = match storm_obstacle(snapshot) {
        Some(_) => 0,
        None => snapshot.storm_count.min(MAX_TROPICAL_CYCLONES) as usize,
    };
    if wanted > 0 {
        let mut rng = Rng::new(snapshot.seed, 21);
        let storm_size = if snapshot.storm_size.is_finite() {
            snapshot.storm_size.clamp(0.3, 3.0)
        } else {
            1.0
        };
        let size_km =
            (EARTH_TROPICAL_RADIUS_KM / rotation.sqrt() * storm_size).clamp(150.0, 2_400.0);
        // Genesis needs the Coriolis force (beyond ~8 degrees) and stays
        // equatorward of the Hadley edge, where the trades steer storms.
        let poleward_limit = (0.8 * hadley).clamp(14.0, 30.0);
        // Where that belt is narrow or mostly land, later tries reach further
        // poleward, as storms do that recurve into the westerlies.
        const MAX_ATTEMPTS: u32 = 480;
        const BELT_ATTEMPTS: u32 = 64;
        let mut attempts = 0;
        let mut placed: Vec<[f32; 3]> = Vec::with_capacity(wanted);
        while placed.len() < wanted && attempts < MAX_ATTEMPTS && systems.len() < MAX_CLOUD_SYSTEMS
        {
            attempts += 1;
            // Mostly the summer hemisphere.
            let hemisphere = if rng.unit() < 0.5 + 0.35 * season_sign {
                1.0
            } else {
                -1.0
            };
            let reach_out = attempts.saturating_sub(BELT_ATTEMPTS) as f32
                / (MAX_ATTEMPTS - BELT_ATTEMPTS) as f32;
            let limit = poleward_limit + (38.0 - poleward_limit) * reach_out;
            let latitude = rng.range(8.0, limit) * hemisphere;
            let longitude = rng.unit() * std::f32::consts::TAU;
            // Per-storm draws come first so a rejected site never shifts the
            // look of the storms placed after it.
            let radius_scale = rng.range(0.75, 1.25);
            let intensity = (storm_intensity * rng.range(0.7, 1.2)).clamp(0.05, 1.0);
            let variant = rng.unit();
            let tightness = rng.range(1.9, 3.0);
            let shear_direction = rng.unit() * std::f32::consts::TAU;
            let shear = rng.range(0.0, 1.0);
            let eye_draw = rng.range(0.7, 1.4);
            let center = circulation_direction(latitude.to_radians(), longitude, tilt);
            let radius = size_km * radius_scale / radius_km;
            // Storms keep apart: two shields never overlap.
            if placed.iter().any(|other| {
                let cos = center[0] * other[0] + center[1] * other[1] + center[2] * other[2];
                cos.clamp(-1.0, 1.0).acos() < 2.2 * radius
            }) {
                continue;
            }
            let east = east_at(center, tilt);
            // Open water around the eye too, so preview and export terrain of
            // different resolutions agree near coasts.
            let north = cross(center, east);
            let reach = 300.0 / radius_km;
            let open_water = is_ocean(center)
                && [(1.0, 0.0), (-1.0, 0.0), (0.0, 1.0), (0.0, -1.0)]
                    .iter()
                    .all(|(a, b)| {
                        is_ocean(normalize([
                            center[0] + reach * (a * east[0] + b * north[0]),
                            center[1] + reach * (a * east[1] + b * north[1]),
                            center[2] + reach * (a * east[2] + b * north[2]),
                        ]))
                    });
            if !open_water {
                continue;
            }
            // Eye radius: 20-75 km on Earth, smaller in stronger storms
            // (pinhole eyes), in units of the system radius.
            let eye_km = (55.0 - 27.0 * intensity) * eye_draw * size_km.sqrt()
                / EARTH_TROPICAL_RADIUS_KM.sqrt();
            systems.push(CloudSystemGpu {
                center: [center[0], center[1], center[2], radius],
                frame: [east[0], east[1], east[2], SYSTEM_TROPICAL],
                shape: [variant, intensity, hemisphere, rng.unit()],
                extra: [
                    eye_km / (size_km * radius_scale),
                    tightness,
                    shear_direction,
                    shear,
                ],
            });
            placed.push(center);
        }
    }

    // Polar lows and decaying occluded lows poleward of the subpolar low:
    // small comma clouds wound about once, with a short trailing front, mostly
    // over open water where cold air streams over warmer sea. They are the
    // circulation that organizes polar cloud; without them the caps have none.
    let polar_edge = (subpolar.max(hadley + 10.0) + 3.0).min(84.0);
    for hemisphere in [1.0_f32, -1.0] {
        let mut rng = Rng::new(snapshot.seed, if hemisphere > 0.0 { 31 } else { 32 });
        let wanted = rng.range(2.0, 4.6) as usize;
        let mut placed = 0;
        let mut attempts = 0;
        while placed < wanted && attempts < 12 && systems.len() < MAX_CLOUD_SYSTEMS {
            attempts += 1;
            // Uniform in area over the cap, short of the pole itself.
            let sin_edge = polar_edge.to_radians().sin();
            let latitude = (sin_edge + (1.0 - sin_edge) * rng.unit())
                .asin()
                .to_degrees()
                .min(86.0);
            let longitude = rng.unit() * std::f32::consts::TAU;
            let center =
                circulation_direction((latitude * hemisphere).to_radians(), longitude, tilt);
            if !is_ocean(center) && rng.unit() > 0.3 {
                continue;
            }
            let east = east_at(center, tilt);
            systems.push(CloudSystemGpu {
                center: [
                    center[0],
                    center[1],
                    center[2],
                    wavelength_km * rng.range(0.15, 0.3) / radius_km,
                ],
                frame: [east[0], east[1], east[2], SYSTEM_POLAR_LOW],
                shape: [
                    rng.range(0.7, 1.0),
                    rng.range(0.5, 0.9) * vigor,
                    hemisphere,
                    rng.unit(),
                ],
                extra: [
                    rng.range(0.7, 1.3),
                    rng.range(0.1, 0.3),
                    rng.range(1.0, 1.2),
                    rng.range(-0.3, 0.3),
                ],
            });
            placed += 1;
        }
    }

    data.control[1] = systems.len() as f32;
    for (slot, system) in data.systems.iter_mut().zip(systems) {
        *slot = system;
    }
    data
}

#[cfg(test)]
mod tests {
    use super::*;

    fn earth() -> WeatherSnapshot {
        WeatherSnapshot {
            seed: 1042,
            coverage: 0.5,
            moisture: 1.0,
            axial_tilt_rad: 23.44_f32.to_radians(),
            ..WeatherSnapshot::default()
        }
    }

    fn latitude_deg(center: [f32; 4], tilt: f32) -> f32 {
        (center[1] * tilt.cos() + center[2] * tilt.sin())
            .clamp(-1.0, 1.0)
            .asin()
            .to_degrees()
    }

    #[test]
    fn layout_matches_the_shader_uniform_block() {
        assert_eq!(std::mem::size_of::<CloudSystemGpu>(), 64);
        assert_eq!(
            std::mem::size_of::<CloudSynthesisGpu>(),
            48 + 64 * MAX_CLOUD_SYSTEMS
        );
    }

    #[test]
    fn earth_gets_storm_track_cyclones_in_both_hemispheres() {
        for seed in [1042, 7, 73, 137, 509, 997] {
            earth_storm_tracks(WeatherSnapshot { seed, ..earth() });
        }
    }

    fn earth_storm_tracks(snapshot: WeatherSnapshot) {
        let data = weather_systems(&snapshot, 1.0, |_| true);
        let systems = &data.systems[..data.system_count()];
        for hemisphere in [1.0, -1.0] {
            let of_kind = |kind: f32| {
                systems
                    .iter()
                    .filter(|s| s.frame[3] == kind && s.shape[2] == hemisphere)
                    .collect::<Vec<_>>()
            };
            // One ridge between each pair of primary lows: five to eight per
            // hemisphere, as on Earth; secondary waves add at most one each.
            let ridges = of_kind(SYSTEM_ANTICYCLONE).len();
            let lows = of_kind(SYSTEM_EXTRATROPICAL);
            assert!((5..=9).contains(&ridges), "ridges {ridges}");
            assert!(
                (ridges..=2 * ridges).contains(&lows.len()),
                "lows {}",
                lows.len()
            );
            for system in lows {
                let latitude = latitude_deg(system.center, snapshot.axial_tilt_rad);
                assert!(
                    (25.0..=75.0).contains(&latitude.abs()),
                    "latitude {latitude}"
                );
                assert_eq!(latitude.signum(), hemisphere);
                let radius_km = system.center[3] * snapshot.radius_km;
                assert!((300.0..=2000.0).contains(&radius_km), "radius {radius_km}");
            }
        }
    }

    #[test]
    fn faster_rotation_makes_more_smaller_cyclones() {
        let earth = earth();
        let fast = WeatherSnapshot {
            rotation_rate_rad_s: earth.rotation_rate_rad_s * 3.0,
            ..earth
        };
        let count = |s: &WeatherSnapshot| {
            let data = weather_systems(s, 1.0, |_| false);
            let lows: Vec<_> = data.systems[..data.system_count()]
                .iter()
                .filter(|s| s.frame[3] == SYSTEM_EXTRATROPICAL)
                .collect();
            let mean_radius = lows.iter().map(|s| s.center[3]).sum::<f32>() / lows.len() as f32;
            (lows.len(), mean_radius)
        };
        let (earth_count, earth_radius) = count(&earth);
        let (fast_count, fast_radius) = count(&fast);
        assert!(fast_count > earth_count);
        assert!(fast_radius < earth_radius * 0.6);
    }

    #[test]
    fn polar_lows_circulate_in_both_caps() {
        for seed in [1042, 7, 73, 137] {
            let snapshot = WeatherSnapshot { seed, ..earth() };
            let data = weather_systems(&snapshot, 1.0, |_| true);
            for hemisphere in [1.0, -1.0] {
                let polar: Vec<_> = data.systems[..data.system_count()]
                    .iter()
                    .filter(|s| s.frame[3] == SYSTEM_POLAR_LOW && s.shape[2] == hemisphere)
                    .collect();
                assert!((2..=4).contains(&polar.len()), "polar lows {}", polar.len());
                for system in polar {
                    let latitude = latitude_deg(system.center, snapshot.axial_tilt_rad);
                    assert_eq!(latitude.signum(), hemisphere);
                    assert!(
                        (62.9..=86.1).contains(&latitude.abs()),
                        "latitude {latitude}"
                    );
                    let radius_km = system.center[3] * snapshot.radius_km;
                    assert!((400.0..=1300.0).contains(&radius_km), "radius {radius_km}");
                }
            }
        }
    }

    #[test]
    fn tropical_cyclones_need_warm_ocean() {
        let earth = earth();
        let warm = WeatherSnapshot {
            base_temp_c: 22.0,
            storm_count: 2,
            ..earth
        };
        let tropical = |s: &WeatherSnapshot, ocean: bool| {
            let data = weather_systems(s, 1.0, |_| ocean);
            data.systems[..data.system_count()]
                .iter()
                .filter(|s| s.frame[3] == SYSTEM_TROPICAL)
                .count()
        };
        assert_eq!(tropical(&warm, false), 0);
        let cold = WeatherSnapshot {
            base_temp_c: -10.0,
            ..earth
        };
        assert_eq!(tropical(&cold, true), 0);
        let total: usize = (0..16)
            .map(|seed| tropical(&WeatherSnapshot { seed, ..warm }, true))
            .sum();
        assert!(
            total >= 16,
            "warm oceans should average one or more ({total})"
        );
    }

    fn tropical(data: &CloudSynthesisGpu) -> Vec<CloudSystemGpu> {
        data.systems[..data.system_count()]
            .iter()
            .filter(|s| s.frame[3] == SYSTEM_TROPICAL)
            .copied()
            .collect()
    }

    #[test]
    fn thick_air_quiets_the_storms_and_narrows_the_hadley_cells() {
        let under = |surface_pressure_bar: f32| {
            weather_systems(
                &WeatherSnapshot {
                    surface_pressure_bar,
                    base_temp_c: 16.0,
                    storm_count: 4,
                    ..earth()
                },
                1.0,
                |_| true,
            )
        };
        let (earth, thick, venus) = (under(1.0), under(8.0), under(92.0));
        // Earth's air, and any thinner, keeps the regime the look is tuned on.
        assert_eq!(earth.air[0], 0.0);
        assert_eq!(dense_air(1.5), 0.0);
        assert!((0.3..0.8).contains(&thick.air[0]), "8 bar {}", thick.air[0]);
        assert_eq!(venus.air[0], 1.0);
        // Heavier air narrows the cells at Earth's rotation; thin air widens
        // them, and Venus's slow rotation keeps one wide cell under 92 bar.
        assert!(earth.climate[0] > thick.climate[0] && thick.climate[0] > venus.climate[0]);
        assert_eq!(hadley_edge_deg(1.0, 15.0, 1.0), 30.0);
        assert_eq!(subpolar_low_deg(1.0, 1.0), 60.0);
        assert!((hadley_edge_deg(1.0, 15.0, 10.0) - 20.8).abs() < 0.1);
        assert!(hadley_edge_deg(1.0, 15.0, 0.25) > 35.0);
        assert!(hadley_edge_deg(24.0 / 5832.5, 15.0, 92.0) > 55.0);
        // The belts keep their order however wide the cells grow.
        for data in [&earth, &thick, &venus] {
            assert!(data.climate[0] < data.climate[2] && data.climate[2] < data.climate[1]);
        }
        let vigor = |data: &CloudSynthesisGpu| {
            data.systems[..data.system_count()]
                .iter()
                .filter(|system| system.frame[3] == SYSTEM_EXTRATROPICAL)
                .map(|system| system.shape[1])
                .fold(0.0, f32::max)
        };
        assert!(vigor(&venus) < 0.4 * vigor(&earth));
        assert!(!tropical(&earth).is_empty());
        assert!(tropical(&thick).is_empty() && tropical(&venus).is_empty());
    }

    #[test]
    fn storm_controls_set_count_size_and_intensity() {
        let warm = WeatherSnapshot {
            base_temp_c: 18.0,
            ..earth()
        };
        for count in 0..=MAX_TROPICAL_CYCLONES {
            let snapshot = WeatherSnapshot {
                storm_count: count,
                ..warm
            };
            let storms = tropical(&weather_systems(&snapshot, 1.0, |_| true));
            assert_eq!(storms.len(), count as usize, "count {count}");
            // Storms keep apart: their shields never overlap.
            for (i, a) in storms.iter().enumerate() {
                for b in &storms[i + 1..] {
                    let cos = a.center[0] * b.center[0]
                        + a.center[1] * b.center[1]
                        + a.center[2] * b.center[2];
                    assert!(cos.acos() >= 2.2 * a.center[3].max(b.center[3]) * 0.99);
                }
            }
        }
        let mean_radius = |size: f32| {
            let storms = tropical(&weather_systems(
                &WeatherSnapshot {
                    storm_count: 4,
                    storm_size: size,
                    ..warm
                },
                1.0,
                |_| true,
            ));
            storms.iter().map(|s| s.center[3]).sum::<f32>() / storms.len() as f32
        };
        assert!(mean_radius(2.0) > 1.8 * mean_radius(1.0));
        assert!(mean_radius(0.5) < 0.6 * mean_radius(1.0));
        let snapshot = WeatherSnapshot {
            storm_count: 6,
            ..warm
        };
        let intensity = |value: f32| {
            let storms = tropical(&weather_systems_with_storms(&snapshot, 1.0, value, |_| {
                true
            }));
            storms.iter().map(|s| s.shape[1]).sum::<f32>() / storms.len() as f32
        };
        assert!(intensity(0.2) < 0.3);
        assert!(intensity(1.0) > 0.85);
        // Stronger storms have smaller eyes (pinhole eyes), relative to the storm.
        let eye = |value: f32| {
            let storms = tropical(&weather_systems_with_storms(&snapshot, 1.0, value, |_| {
                true
            }));
            storms.iter().map(|s| s.extra[0]).sum::<f32>() / storms.len() as f32
        };
        assert!(eye(1.0) < eye(0.6));
    }

    #[test]
    fn a_climate_gives_all_the_requested_storms_or_none() {
        let stormy = WeatherSnapshot {
            base_temp_c: 16.0,
            storm_count: 8,
            ..earth()
        };
        let check = |snapshot: WeatherSnapshot, obstacle: Option<StormObstacle>| {
            assert_eq!(storm_obstacle(&snapshot), obstacle);
            let storms = tropical(&weather_systems(&snapshot, 1.0, |_| true)).len();
            assert_eq!(storms, if obstacle.is_none() { 8 } else { 0 });
        };
        check(stormy, None);
        let cool = |base_temp_c| WeatherSnapshot {
            base_temp_c,
            ..stormy
        };
        check(cool(11.0), None);
        check(cool(9.0), Some(StormObstacle::ColdSea));
        let dry = |moisture| WeatherSnapshot { moisture, ..stormy };
        check(dry(0.3), None);
        check(dry(0.1), Some(StormObstacle::DryAir));
        let thick = |surface_pressure_bar| WeatherSnapshot {
            surface_pressure_bar,
            ..stormy
        };
        check(thick(4.0), None);
        check(thick(8.0), Some(StormObstacle::ThickAir));
    }

    #[test]
    fn tropical_cyclones_form_in_the_belt_and_reach_poleward_only_for_want_of_room() {
        for seed in 0..12 {
            let snapshot = WeatherSnapshot {
                seed,
                storm_count: 8,
                ..earth()
            };
            // Two storms always find room in the belt itself.
            let two = WeatherSnapshot {
                storm_count: 2,
                ..snapshot
            };
            for storm in tropical(&weather_systems(&two, 1.0, |_| true)) {
                let latitude = latitude_deg(storm.center, snapshot.axial_tilt_rad).abs();
                assert!(latitude <= 24.1, "latitude {latitude}");
            }
            for storm in tropical(&weather_systems(&snapshot, 1.0, |_| true)) {
                let latitude = latitude_deg(storm.center, snapshot.axial_tilt_rad).abs();
                assert!((7.9..=38.1).contains(&latitude), "latitude {latitude}");
            }
        }
    }

    #[test]
    fn catalogue_is_deterministic_and_off_when_disabled() {
        let snapshot = earth();
        assert_eq!(
            weather_systems(&snapshot, 1.0, |_| true),
            weather_systems(&snapshot, 1.0, |_| true)
        );
        let off = weather_systems(&snapshot, 0.0, |_| true);
        assert_eq!(off.system_count(), 0);
        assert_eq!(off.strength(), 0.0);
        let dry = weather_systems(
            &WeatherSnapshot {
                moisture: 0.0,
                ..snapshot
            },
            1.0,
            |_| true,
        );
        assert_eq!(dry.system_count(), 0);
        let other_seed = weather_systems(
            &WeatherSnapshot {
                seed: 7,
                ..snapshot
            },
            1.0,
            |_| true,
        );
        assert_ne!(
            other_seed.systems,
            weather_systems(&snapshot, 1.0, |_| true).systems
        );
    }

    #[test]
    fn wind_strength_and_rotation_reach_the_shader() {
        let snapshot = earth();
        let calm = weather_systems(
            &WeatherSnapshot {
                wind_scale: 0.0,
                ..snapshot
            },
            1.0,
            |_| true,
        );
        let windy = weather_systems(
            &WeatherSnapshot {
                wind_scale: 3.0,
                ..snapshot
            },
            1.0,
            |_| true,
        );
        assert_eq!(calm.control[3], 0.0);
        assert_eq!(windy.control[3], 3.0);
        let fast = weather_systems(
            &WeatherSnapshot {
                rotation_rate_rad_s: snapshot.rotation_rate_rad_s * 3.0,
                ..snapshot
            },
            1.0,
            |_| true,
        );
        assert!((fast.climate[3] / windy.climate[3] - 3.0).abs() < 1.0e-3);
    }
}
