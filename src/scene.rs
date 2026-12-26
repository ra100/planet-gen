//! Planet settings to pipeline inputs. The app and the headless capture tool
//! both go through these functions, so a capture renders a planet file the
//! way the app does.

use crate::air_layers;
use crate::aurora::AuroraUniforms;
use crate::camera;
use crate::planet::{AtmosphereType, DerivedProperties, PlanetParams, SurfaceOverrides};
use crate::planet_file::PlanetFile;
use crate::plates::PlateGenParams;
use crate::preview::{GiantUniforms, PreviewUniforms, RockyUniforms};
use crate::rivers::Rivers;
use crate::star::Star;
use crate::terrain_compute::{
    RockyTerrainParams, TerrainGenerationParams, earth_relative_rotation_rate,
};
use crate::weather::{WeatherSnapshot, transport_resolution};

pub fn planet_params(file: &PlanetFile) -> PlanetParams {
    PlanetParams {
        star_distance_au: file.star_distance_au,
        star: Star {
            temperature_k: file.star_temperature_k,
            radius: file.star_radius,
        },
        mass_earth: file.mass_earth,
        metallicity: file.metallicity,
        axial_tilt_deg: file.axial_tilt_deg,
        rotation_period_h: file.rotation_period_h,
        seed: file.seed,
    }
}

pub fn surface_overrides(file: &PlanetFile) -> SurfaceOverrides {
    SurfaceOverrides {
        pressure_bar: file.pressure_override,
        tectonics: file.tectonics_override,
        crater_age_gyr: file.crater_age_override,
        mare_flooding: file.mare_override,
        shield_volcanism: file.volcanism_override,
        dichotomy: file.dichotomy,
        dust: file.dust_override,
        envelope: file.envelope_override,
        ice_crust: file.ice_override,
        gases: file.gases,
    }
}

pub fn derived(file: &PlanetFile) -> DerivedProperties {
    DerivedProperties::from_params_with(&planet_params(file), &surface_overrides(file))
}

/// Rainfall and strength of the rivers and glaciers that carve the terrain.
pub fn rivers(
    params: &PlanetParams,
    derived: &DerivedProperties,
    valleys: f32,
    glaciers: f32,
) -> Rivers {
    Rivers {
        // Rivers need liquid water.
        strength: valleys.clamp(0.0, 2.0) * derived.liquid_water,
        glaciers: glaciers.clamp(0.0, 2.0) * derived.liquid_water,
        seed: params.seed,
        base_temp_c: derived.base_temperature_c,
        axial_tilt_rad: params.axial_tilt_deg.to_radians(),
        ocean_fraction: derived.ocean_fraction,
        surface_pressure_bar: derived.surface_pressure_bar,
        rotation_rate: earth_relative_rotation_rate(derived.rotation_rate_rad_s),
    }
}

/// Sea level of a world that cannot hold liquid water: far below any relief.
const DRY_SEA_LEVEL: f32 = -4.0;

fn sea_level_base(derived: &DerivedProperties) -> f32 {
    if derived.liquid_water >= 1.0 {
        -0.5
    } else {
        DRY_SEA_LEVEL + (-0.5 - DRY_SEA_LEVEL) * derived.liquid_water
    }
}

/// Sea level in terrain units (1 unit = 5 km) for a water-loss setting, as
/// the preview shades and the weather sees it. Below water's triple point
/// the basins stay dry whatever the inventory.
pub fn sea_level(derived: &DerivedProperties, water_loss: f32) -> f32 {
    sea_level_base(derived) + 1.7 * derived.ocean_fraction * (1.0 - water_loss)
}

/// The same sea level as the terrain build and export compute it:
/// from the effective ocean fraction, which rounds differently in f32 for
/// some water-loss values. Kept separate so plate worlds stay bit-identical.
pub fn terrain_sea_level(derived: &DerivedProperties, water_loss: f32) -> f32 {
    sea_level_base(derived) + 1.7 * (derived.ocean_fraction * (1.0 - water_loss))
}

pub fn plate_params(file: &PlanetFile, derived: &DerivedProperties) -> PlateGenParams {
    PlateGenParams {
        seed: file.seed,
        mass_earth: file.mass_earth,
        ocean_fraction: derived.ocean_fraction * (1.0 - file.water_loss),
        tectonics_factor: derived.tectonics_factor,
        continental_scale: file.continental_scale,
        num_plates_override: file.num_plates_override,
        num_continents: file.num_continents,
        continent_size_variety: file.continent_size_variety,
    }
}

/// Which controls of the plates have an effect on a planet.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PlateControls {
    /// Where the plates are: continents, plate count, motion and outlines.
    pub plates: bool,
    /// The relief that plates build: mountains, detail, age.
    pub relief: bool,
    /// Why some controls have no effect.
    pub note: Option<&'static str>,
}

/// A full stagnant lid replaces the relief of the plates with its own crust
/// (`rocky_relief` in plates.wgsl), and a full gas envelope hides the ground.
/// Lava still follows the outlines of the plates under a lid.
pub fn plate_controls(derived: &DerivedProperties, lava_glow: f32) -> PlateControls {
    if derived.envelope >= 1.0 {
        return PlateControls {
            plates: false,
            relief: false,
            note: Some(
                "Gas hides the ground of this planet, so the grey controls do nothing here.",
            ),
        };
    }
    if derived.stagnant_lid >= 1.0 {
        return PlateControls {
            plates: lava_glow > 0.0,
            relief: false,
            note: Some(if lava_glow > 0.0 {
                "This planet has no moving plates, so it has no continents: these controls only \
                 move its lava, and the grey ones do nothing. For continents, raise Plate \
                 activity to 0.6 or more (advanced controls, Surface history)."
            } else {
                "This planet has no moving plates, so it has no continents and the grey \
                 controls do nothing here. For continents, raise Plate activity to 0.6 or more \
                 (advanced controls, Surface history)."
            }),
        };
    }
    PlateControls {
        plates: true,
        relief: true,
        note: None,
    }
}

pub fn terrain_params(file: &PlanetFile, derived: &DerivedProperties) -> TerrainGenerationParams {
    let rivers = rivers(
        &planet_params(file),
        derived,
        file.river_valleys,
        file.glaciers,
    );
    let gullies = if rivers.flow() { rivers.strength } else { 0.0 };
    let params = derive_terrain_params(
        &planet_params(file),
        derived,
        file.continental_scale,
        file.mountain_scale,
        file.boundary_width,
        file.warp_strength,
        file.detail_scale,
        file.age_override,
        file.num_plates_override,
        file.num_continents,
        file.continent_size_variety,
        file.geologic_time_myr,
        file.mantle_flow,
    );
    TerrainGenerationParams { gullies, ..params }
}

#[expect(
    clippy::too_many_arguments,
    reason = "maps each independent planet parameter onto terrain params one-to-one"
)]
pub fn derive_terrain_params(
    params: &PlanetParams,
    derived: &DerivedProperties,
    continental_scale: f32,
    mountain_scale: f32,
    boundary_width: f32,
    warp_strength: f32,
    detail_scale: f32,
    age_override: Option<f32>,
    num_plates_override: u32,
    num_continents: u32,
    continent_size_variety: f32,
    geologic_time_myr: f32,
    mantle_flow: bool,
) -> TerrainGenerationParams {
    let dist_factor = (params.sunlike_distance_au().ln() / 3.0_f32.ln()).clamp(0.0, 1.0);
    let beta = (1.47 + 0.91 * dist_factor + 0.3 * params.metallicity).clamp(1.2, 3.0);
    let gain = 2.0_f32.powf(-(beta - 1.0) / 2.0);
    let amplitude = 0.6 + 0.6 * params.mass_earth.powf(0.3).min(2.0);
    let frequency = (1.0 + 0.5 * params.mass_earth.powf(0.2)) * continental_scale;
    let octaves = (8.0 + 4.0 * (params.axial_tilt_deg / 90.0) * derived.tectonics_factor) as u32;
    let lacunarity = 1.9 + 0.2 * (24.0 / params.rotation_period_h).clamp(0.5, 2.0);

    TerrainGenerationParams {
        seed: params.seed,
        amplitude,
        frequency,
        octaves,
        gain,
        lacunarity,
        mountain_scale,
        boundary_width,
        warp_strength,
        detail_scale,
        surface_gravity: derived.surface_gravity,
        tectonics_factor: derived.tectonics_factor,
        surface_age: age_override.unwrap_or(derived.surface_age),
        continental_scale,
        num_plates_override,
        num_continents,
        continent_size_variety,
        geologic_time_myr,
        mantle_flow,
        gullies: 0.0,
        rocky: RockyTerrainParams::from_derived(derived),
    }
}

/// Cloud coverage the atmosphere can carry: below ~0.3 bar the air holds
/// too little vapour for decks (as the weather field's moisture supply), so
/// thin-air worlds like Mars stay clear apart from their dust.
/// Giants carry their clouds in the banded deck (giant.wgsl), not in the
/// weather layer.
pub fn cloud_coverage(file: &PlanetFile, derived: &DerivedProperties) -> f32 {
    let t = ((derived.surface_pressure_bar - 0.05) / 0.25).clamp(0.0, 1.0);
    let coverage = file.cloud_coverage * (t * t * (3.0 - 2.0 * t));
    if derived.envelope > 0.0 {
        coverage * (1.0 - derived.envelope)
    } else {
        coverage
    }
}

/// Air density of the visible sky. An opaque haze hides the lower air: the top
/// of Venus's cloud deck lies near 0.1 bar, and only the gas above scatters
/// blue.
fn hazy_sky_density(density: f32, haze: f32) -> f32 {
    const HAZE_TOP_BAR: f32 = 0.1;
    density + (density.min(HAZE_TOP_BAR) - density) * haze.clamp(0.0, 1.0)
}

/// Ozone needs the oxygen of photosynthesis: a nitrogen sky over liquid water,
/// without the organic haze that forms only where oxygen is absent.
fn ozone_column(haze: f32, derived: &DerivedProperties) -> f32 {
    if derived.gases_chosen {
        return derived.gases.ozone(derived.surface_pressure_bar)
            * (1.0 - derived.envelope)
            * (1.0 - 4.0 * haze).max(0.0);
    }
    if derived.atmosphere_type != AtmosphereType::Nitrogen {
        return 0.0;
    }
    let oxygen = (derived.surface_pressure_bar / 0.2).min(1.0) * derived.liquid_water;
    oxygen * (1.0 - derived.envelope) * (1.0 - 4.0 * haze).max(0.0)
}

/// Opacity and tint of the global haze: the one set by hand, or the one that
/// forms from the chosen gases where that is denser.
fn global_haze(file: &PlanetFile, derived: &DerivedProperties) -> (f32, f32) {
    if derived.gases_chosen && derived.envelope < 0.5 {
        let formed = derived.gases.haze(derived.surface_pressure_bar);
        if formed.0 > file.haze {
            return formed;
        }
    }
    (file.haze, file.haze_tint)
}

/// Weather inputs for the current settings; `ocean_level` is the sea level
/// the weather's terrain was generated against.
pub fn weather_snapshot(
    file: &PlanetFile,
    derived: &DerivedProperties,
    resolution: u32,
    ocean_level: f32,
) -> WeatherSnapshot {
    WeatherSnapshot {
        face: 0,
        resolution,
        seed: file.cloud_seed,
        surface_seed: file.seed,
        ocean_fraction: derived.ocean_fraction * file.climate_moisture,
        storm_count: file.storm_count,
        coverage: cloud_coverage(file, derived),
        moisture: file.climate_moisture,
        surface_pressure_bar: derived.surface_pressure_bar,
        base_temp_c: derived.base_temperature_c,
        ocean_level,
        axial_tilt_rad: file.axial_tilt_deg.to_radians(),
        season: file.season,
        storm_size: file.storm_size,
        radius_km: derived.radius_km,
        rotation_rate_rad_s: derived.rotation_rate_rad_s,
        wind_scale: if file.show_wind_effects {
            file.wind_scale
        } else {
            0.0
        },
        transport_resolution: transport_resolution(file.cloud_synthesis),
    }
}

fn flag(value: bool) -> f32 {
    if value { 1.0 } else { 0.0 }
}

/// Direction of the star as the viewer sees it.
fn light_direction(file: &PlanetFile) -> [f32; 3] {
    [
        file.light_azimuth.cos() * file.light_elevation.cos(),
        file.light_elevation.sin(),
        file.light_azimuth.sin() * file.light_elevation.cos(),
    ]
}

/// Unit vector from the planet to its star in planet space, for the view that
/// `file` holds: the point below it is the brightest one in the preview.
pub fn star_direction(file: &PlanetFile) -> [f32; 3] {
    let light = light_direction(file);
    std::array::from_fn(|axis| {
        file.rot
            .iter()
            .zip(light)
            .map(|(column, amount)| column[axis] * amount)
            .sum()
    })
}

/// Where the star stands in a ready-made view of the planet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SunView {
    /// Behind the viewer's shoulder, seen from far away.
    Day,
    /// Just clear of the planet's edge, seen from a low orbit.
    Dawn,
    /// Half set, flattened and reddened by the air.
    Dusk,
}

/// `file` with its camera, light and exposure set for `view`.
pub fn sun_view(file: &PlanetFile, view: SunView) -> PlanetFile {
    const ORBIT: f32 = 0.08;
    const ZOOM: f32 = 3.0;
    /// Where the picture's middle looks: a little above the planet's edge.
    const AIM: f32 = 1.2;
    let factory = PlanetFile::default();
    let framed = PlanetFile {
        view_mode: 0,
        pan: [0.0, 0.0],
        light_azimuth: factory.light_azimuth,
        light_elevation: factory.light_elevation,
        exposure: factory.exposure,
        camera_height: factory.camera_height,
        zoom: factory.zoom,
        ..file.clone()
    };
    if view == SunView::Day {
        return framed;
    }
    let derived = derived(file);
    // Under thick haze the edge is that of the haze, far above the ground.
    let edge = if file.show_atmosphere {
        let (opacity, tint) = global_haze(file, &derived);
        air_layers::Haze { opacity, tint }.visible_radius(&derived)
    } else {
        1.0
    };
    let height = edge - 1.0 + ORBIT;
    let distance = camera::distance(height, derived.atmosphere_shell_height());
    let above = if view == SunView::Dawn {
        planet_params(file)
            .star
            .angular_radius(file.star_distance_au)
    } else if file.show_atmosphere && edge <= 1.0 {
        -0.45 * derived.refraction()
    } else {
        0.0
    };
    PlanetFile {
        camera_height: height,
        zoom: ZOOM,
        // The picture's unit is the ground's edge.
        pan: [
            0.0,
            AIM * ZOOM * (edge / distance).asin().tan() / (1.0 / distance).asin().tan(),
        ],
        // Straight behind the planet, then up to the edge at the top.
        light_azimuth: -std::f32::consts::FRAC_PI_2,
        light_elevation: -((edge / distance).asin() + above),
        exposure: 3.0,
        ..framed
    }
}

/// Preview uniforms for the current settings. `weather` is the snapshot whose
/// cubemaps are bound, when one has finished.
pub fn preview_uniforms(
    file: &PlanetFile,
    derived: &DerivedProperties,
    weather: Option<WeatherSnapshot>,
) -> PreviewUniforms {
    let rot = file.rot;
    let (haze, haze_tint) = global_haze(file, derived);
    let params = planet_params(file);
    let [star_red, star_green, star_blue] = params
        .star
        .color()
        .map(|channel| channel * file.exposure.exp2());
    let chosen_gases = (derived.gases_chosen && derived.envelope < 0.5).then_some(derived.gases);
    PreviewUniforms {
        rotation: [
            [rot[0][0], rot[0][1], rot[0][2], 0.0],
            [rot[1][0], rot[1][1], rot[1][2], 0.0],
            [rot[2][0], rot[2][1], rot[2][2], 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        light_dir: light_direction(file),
        ocean_level: sea_level(derived, file.water_loss),
        base_temp_c: derived.base_temperature_c,
        // Climate moisture: physics ocean_fraction scaled by user's moisture slider.
        // water_loss controls sea level only; climate_moisture controls atmosphere wetness.
        ocean_fraction: derived.ocean_fraction * file.climate_moisture,
        axial_tilt_rad: file.axial_tilt_deg.to_radians(),
        view_mode: file.view_mode,
        season: file.season,
        atmosphere_density: if file.show_atmosphere {
            hazy_sky_density(derived.rayleigh_density(), haze)
        } else {
            0.0
        },
        atmosphere_height: derived.atmosphere_shell_height(),
        height_scale: file.height_scale,
        zoom: file.zoom,
        pan_x: file.pan[0],
        pan_y: file.pan[1],
        cloud_coverage: weather
            .map(|snapshot| snapshot.coverage)
            .unwrap_or(cloud_coverage(file, derived)),
        cloud_seed: weather
            .map(|snapshot| snapshot.seed)
            .unwrap_or(file.cloud_seed),
        night_lights: file.night_lights,
        star_radius: params.star.angular_radius(file.star_distance_au),
        city_light_hue: file.city_light_hue,
        show_ao: flag(file.show_ao),
        show_water: flag(file.show_water),
        show_ice: flag(file.show_ice),
        show_biomes: flag(file.show_biomes),
        show_clouds: flag(file.show_clouds),
        show_atmosphere_layer: flag(file.show_atmosphere),
        show_cities: flag(file.show_cities),
        cloud_opacity: file.cloud_opacity,
        cloud_advection: flag(file.show_wind_effects),
        rotation_rate: derived.rotation_rate_rad_s / (std::f32::consts::TAU / 86400.0),
        atm_pressure: derived.surface_pressure_bar,
        cloud_detail: file.cloud_detail,
        cloud_thin_lift: file.cloud_thin_lift,
        rocky: RockyUniforms::from_derived(derived, params.sunlike_distance_au()),
        giant: GiantUniforms::from_derived(
            derived,
            file.rotation_period_h,
            file.storm_count,
            file.storm_intensity,
        ),
        storm_size: file.storm_size,
        haze: if file.show_atmosphere { haze } else { 0.0 },
        haze_tint,
        ozone: ozone_column(haze, derived),
        rayleigh: chosen_gases.map_or(1.0, |gases| gases.relative_scattering()),
        methane: chosen_gases.map_or(0.0, |gases| gases.ch4),
        aurora: if file.show_atmosphere {
            AuroraUniforms::from_derived(
                derived,
                file.aurora,
                file.star_distance_au,
                file.axial_tilt_deg,
                file.seed,
            )
        } else {
            AuroraUniforms::default()
        },
        cloud_column_margin: 0.0,
        camera_distance: camera::distance(file.camera_height, derived.atmosphere_shell_height()),
        star_red,
        star_green,
        star_blue,
        air_refraction: if file.show_atmosphere {
            derived.refraction()
        } else {
            0.0
        },
        star_glare: flag(file.lens_glare),
        high_layers: air_layers::from_derived(
            derived,
            air_layers::Haze {
                opacity: haze,
                tint: haze_tint,
            },
            if file.show_atmosphere {
                file.high_layers
            } else {
                0.0
            },
            file.season,
            file.axial_tilt_deg,
        ),
        lava_glow: file.lava_glow,
        ring_inner: file.ring_inner,
        ring_outer: file.ring_outer,
        ring_opacity: file.ring_opacity,
        planet_radius_km: weather
            .map(|snapshot| snapshot.radius_km)
            .unwrap_or(derived.radius_km),
        show_cloud_shadows: flag(file.show_cloud_shadows),
        surface_seed: file.seed,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn dawn_stands_over_the_edge_and_dusk_behind_it() {
        let file = PlanetFile::default();
        let edge = |file: &PlanetFile| {
            let distance =
                camera::distance(file.camera_height, derived(file).atmosphere_shell_height());
            let [_, _, z] = light_direction(file);
            (-z).acos() - (1.0 / distance).asin()
        };
        let (dawn, dusk) = (
            sun_view(&file, SunView::Dawn),
            sun_view(&file, SunView::Dusk),
        );
        assert!(edge(&dawn) > 0.0, "{}", edge(&dawn));
        assert!(edge(&dusk) < 0.0, "{}", edge(&dusk));
        assert_eq!(sun_view(&dusk, SunView::Day), file);
    }

    #[test]
    fn the_star_stands_over_the_point_that_faces_the_light() {
        // A quarter turn about the vertical axis, light from the viewer's right.
        let file = PlanetFile {
            rot: [[0.0, 0.0, -1.0], [0.0, 1.0, 0.0], [1.0, 0.0, 0.0]],
            light_azimuth: 0.0,
            light_elevation: 0.0,
            ..PlanetFile::default()
        };
        assert_eq!(star_direction(&file), [0.0, 0.0, -1.0]);
    }

    fn controls(preset: &str) -> PlateControls {
        let file = crate::presets::preset_file(preset);
        plate_controls(&derived(&file), file.lava_glow)
    }

    #[test]
    fn plate_controls_work_where_plates_shape_the_ground() {
        for preset in ["EARTH", "DESERT", "ARCHEAN", "PANGEA", "VOLCANIC"] {
            let works = controls(preset);
            assert!(works.plates && works.relief, "{preset}");
            assert_eq!(works.note, None, "{preset}");
        }
        for preset in ["MARS", "EARLY MARS", "MOON", "VENUS", "EUROPA", "JUPITER"] {
            let works = controls(preset);
            assert!(!works.plates && !works.relief, "{preset}");
            assert!(works.note.is_some(), "{preset}");
        }
    }

    #[test]
    fn lava_and_plate_activity_bring_plate_controls_back() {
        let mut mars = crate::presets::preset_file("MARS");
        let lava = plate_controls(&derived(&mars), 0.5);
        assert!(lava.plates && !lava.relief);

        mars.tectonics_override = Some(0.25);
        let active = plate_controls(&derived(&mars), 0.0);
        assert!(active.plates && active.relief);
    }

    #[test]
    fn mantle_flow_places_continents_whatever_their_size_variety() {
        let records = |continent_size_variety| {
            let file = PlanetFile {
                continent_size_variety,
                ..PlanetFile::default()
            };
            let params = plate_params(&file, &derived(&file));
            let records = crate::tectonic_history::planet_records(&params, true, 0.0);
            bytemuck::cast_slice::<_, u8>(&records).to_vec()
        };
        assert!(records(0.0) == records(1.0));
    }

    #[test]
    fn storm_count_and_intensity_set_different_things_on_giants() {
        let giant = |storm_count, storm_intensity| {
            let file = PlanetFile {
                storm_count,
                storm_intensity,
                ..crate::presets::preset_file("JUPITER")
            };
            let giant = preview_uniforms(&file, &derived(&file), None).giant;
            (giant.storms, giant.storm_strength)
        };
        assert_eq!(giant(2, 0.7), (1.0, 1.0));
        assert_eq!(giant(0, 0.7), (0.0, 1.0));
        assert_eq!(giant(8, 0.7), (2.0, 1.0));
        assert_eq!(giant(2, 0.0), (1.0, 0.0));
        assert!(giant(2, 1.0).1 > 1.4);
    }
}
