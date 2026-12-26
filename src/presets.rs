//! Curated parameter bundles behind the PRESETS chips. Shared with the
//! headless capture tool so a preset renders the same there as in the app.

use crate::cloud_synthesis::DEFAULT_STORM_INTENSITY;
use crate::planet::PlanetParams;
use crate::planet_file::PlanetFile;
use crate::star::Star;

pub const PRESETS: [&str; 28] = [
    "EARTH",
    "MARS",
    "MOON",
    "MERCURY",
    "VENUS",
    "TITAN",
    "OCEAN",
    "ARCHEAN",
    "PANGEA",
    "DESERT",
    "SNOWBALL",
    "HOTHOUSE",
    "VOLCANIC",
    "RINGED",
    "EARLY MARS",
    "EYEBALL",
    "LAVA WORLD",
    "SUB-NEPTUNE",
    "JUPITER",
    "SATURN",
    "URANUS",
    "NEPTUNE",
    "WARM JUPITER",
    "HOT JUPITER",
    "IO",
    "EUROPA",
    "GANYMEDE",
    "CALLISTO",
];

/// Reset the generation settings a preset owns to factory defaults. Layer
/// toggles, lighting and the view are left as they are.
fn preset_base(file: &mut PlanetFile) {
    let params = PlanetParams::default();
    file.star_distance_au = params.star_distance_au;
    file.star_temperature_k = params.star.temperature_k;
    file.star_radius = params.star.radius;
    file.mass_earth = params.mass_earth;
    file.metallicity = params.metallicity;
    file.axial_tilt_deg = params.axial_tilt_deg;
    file.rotation_period_h = params.rotation_period_h;
    file.seed = params.seed;
    file.continental_scale = 1.0;
    file.water_loss = 0.5;
    file.climate_moisture = 1.0;
    file.season = 0.5;
    file.erosion_iterations = 25;
    file.height_scale = 3.0;
    file.mountain_scale = 1.0;
    file.boundary_width = 0.10;
    file.warp_strength = 1.0;
    file.detail_scale = 1.0;
    file.age_override = None;
    file.num_plates_override = 0;
    file.num_continents = 4;
    file.continent_size_variety = 0.35;
    file.geologic_time_myr = 0.0;
    file.river_valleys = 1.0;
    file.glaciers = 1.0;
    file.mantle_flow = false;
    file.pressure_override = None;
    file.tectonics_override = None;
    file.crater_age_override = None;
    file.mare_override = None;
    file.volcanism_override = None;
    file.dichotomy = 0.0;
    file.dust_override = None;
    file.envelope_override = None;
    file.ice_override = None;
    file.gases = None;
    file.haze = 0.0;
    file.haze_tint = 0.0;
    file.cloud_coverage = 0.5;
    file.cloud_opacity = 1.0;
    file.cloud_detail = 1.0;
    file.cloud_thin_lift = 0.0;
    file.cloud_synthesis = 1.0;
    file.wind_scale = 1.0;
    file.lava_glow = 0.0;
    file.ring_inner = 0.0;
    file.ring_outer = 0.0;
    file.ring_tilt = 15.0;
    file.ring_opacity = 0.7;
    file.storm_count = 2;
    file.storm_size = 1.0;
    file.storm_intensity = DEFAULT_STORM_INTENSITY;
    file.aurora = 0.0;
    file.high_layers = 0.0;
    file.night_lights = 0.0;
    file.city_light_hue = 0.0;
}

/// Apply the preset named in `PRESETS` (unknown names leave the Earth base).
pub fn apply(file: &mut PlanetFile, name: &str) {
    preset_base(file);
    match name {
        "MARS" => {
            // Mars analog: small, cold, dry, dust-rough.
            file.star_distance_au = 1.52;
            file.mass_earth = 0.107;
            file.axial_tilt_deg = 25.2;
            file.rotation_period_h = 24.6;
            file.water_loss = 0.85;
            file.climate_moisture = 0.15;
            file.cloud_coverage = 0.15;
            file.erosion_iterations = 5;
            file.detail_scale = 1.3;
            file.mountain_scale = 1.2;
            file.height_scale = 4.0;
            // Northern lowlands 5 km below the southern highlands.
            file.dichotomy = 1.0;
        }
        "MOON" => {
            // Earth's Moon: airless, tidally locked (27.3 d), 1.5° obliquity.
            file.mass_earth = 0.0123;
            file.axial_tilt_deg = 1.5;
            file.rotation_period_h = 655.7;
            file.water_loss = 1.0;
            file.climate_moisture = 0.0;
            file.cloud_coverage = 0.0;
            file.erosion_iterations = 0;
            file.height_scale = 4.0;
        }
        "MERCURY" => {
            // Mercury: airless, 0.39 AU, 3:2 spin-orbit resonance (58.6 d).
            file.star_distance_au = 0.387;
            file.mass_earth = 0.055;
            file.axial_tilt_deg = 0.03;
            file.rotation_period_h = 1407.6;
            file.water_loss = 1.0;
            file.climate_moisture = 0.0;
            file.cloud_coverage = 0.0;
            file.erosion_iterations = 0;
            file.height_scale = 4.0;
        }
        "VENUS" => {
            // Venus: 92 bar under a deck of sulphuric acid clouds that hides
            // the ground, 243 d retrograde rotation.
            file.star_distance_au = 0.723;
            file.mass_earth = 0.815;
            file.axial_tilt_deg = 177.4;
            file.rotation_period_h = 5832.5;
            file.water_loss = 1.0;
            file.climate_moisture = 0.0;
            file.cloud_coverage = 0.0;
            file.erosion_iterations = 0;
            file.pressure_override = Some(92.0);
            file.tectonics_override = Some(0.1);
            file.volcanism_override = Some(0.8);
            file.haze = 1.0;
        }
        "TITAN" => {
            // Titan: 1.5 bar of nitrogen on a small ice moon, so the organic
            // smog stands a tenth of the radius above the ground.
            file.star_distance_au = 9.54;
            file.mass_earth = 0.0225;
            file.axial_tilt_deg = 26.7;
            file.rotation_period_h = 382.7;
            file.water_loss = 1.0;
            file.climate_moisture = 0.0;
            file.cloud_coverage = 0.0;
            file.erosion_iterations = 0;
            file.pressure_override = Some(1.47);
            file.haze = 1.0;
            file.haze_tint = 1.0;
        }
        "ARCHEAN" => {
            // Early Earth ~3 Gyr ago: short days, small continents in a wide
            // ocean, and a methane smog that tints the air orange.
            file.rotation_period_h = 14.0;
            file.water_loss = 0.45;
            file.num_continents = 7;
            // No plants yet: bare rock and soil.
            file.climate_moisture = 0.35;
            file.cloud_coverage = 0.45;
            file.haze = 0.13;
            file.haze_tint = 1.0;
        }
        "DESERT" => {
            // Desert world: Earth's air and plates, seas shrunk to the deepest
            // basins under a dusty sky.
            file.star_distance_au = 0.88;
            file.water_loss = 1.0;
            file.climate_moisture = 0.05;
            file.cloud_coverage = 0.12;
            file.erosion_iterations = 15;
            file.mountain_scale = 1.3;
            file.dust_override = Some(0.7);
        }
        "PANGEA" => {
            // One supercontinent with a dry interior in a single ocean.
            file.num_continents = 1;
            file.continental_scale = 0.6;
            file.water_loss = 0.8;
            file.cloud_coverage = 0.45;
        }
        "OCEAN" => {
            // Ocean world: no water loss, heavy cloud, few landmasses.
            file.water_loss = 0.0;
            file.cloud_coverage = 0.65;
            file.num_continents = 2;
            file.continent_size_variety = 0.25;
            file.erosion_iterations = 30;
        }
        "SNOWBALL" => {
            // Snowball: far and frozen over, with enough water to stay buried.
            file.star_distance_au = 2.7;
            file.mass_earth = 0.9;
            file.axial_tilt_deg = 8.0;
            file.water_loss = 0.0;
            file.climate_moisture = 0.9;
            file.cloud_coverage = 0.2;
            file.tectonics_override = Some(0.9);
            file.erosion_iterations = 10;
            file.season = 0.15;
        }
        "HOTHOUSE" => {
            // Hothouse: close-in, heavy atmosphere, overcast.
            file.star_distance_au = 0.72;
            file.mass_earth = 1.6;
            file.pressure_override = Some(8.0);
            file.climate_moisture = 0.95;
            file.cloud_coverage = 0.6;
            file.water_loss = 0.35;
            file.erosion_iterations = 40;
            file.season = 0.85;
        }
        "VOLCANIC" => {
            // Volcanic: tectonically violent, lava emission, sparse water.
            file.mass_earth = 1.3;
            file.lava_glow = 0.85;
            file.mountain_scale = 2.2;
            file.num_plates_override = 26;
            file.detail_scale = 1.6;
            file.water_loss = 0.65;
            file.cloud_coverage = 0.3;
            file.erosion_iterations = 8;
        }
        "RINGED" => {
            // Ringed world: massive planet with prominent ring system.
            file.star_distance_au = 1.05;
            file.mass_earth = 1.6;
            file.ring_inner = 1.35;
            file.ring_outer = 2.35;
            file.ring_tilt = 18.0;
            file.ring_opacity = 0.75;
            file.cloud_coverage = 0.6;
        }
        "EARLY MARS" => {
            // Mars ~3.8 Gyr ago: a northern ocean in the lowlands, rivers off
            // the southern highlands. The young Sun was fainter; the denser
            // greenhouse that must have made up for it shows as a nearer orbit.
            file.star_distance_au = 1.12;
            file.mass_earth = 0.107;
            file.axial_tilt_deg = 25.2;
            file.rotation_period_h = 24.6;
            file.pressure_override = Some(0.5);
            file.dichotomy = 1.0;
            file.water_loss = 0.6;
            file.climate_moisture = 0.35;
            file.cloud_coverage = 0.3;
            file.river_valleys = 1.6;
            file.mountain_scale = 1.2;
            file.dust_override = Some(0.6);
        }
        "EYEBALL" => {
            // A tidally locked ocean world of a red dwarf. The pole that the
            // season keeps under the star stands for the permanent day side:
            // open water there, ice everywhere else.
            // As close to its cool star as Proxima Centauri b.
            let star = Star {
                temperature_k: 3042.0,
                radius: None,
            };
            file.star_temperature_k = star.temperature_k;
            file.star_distance_au = star.distance_with_light_of(Star::default(), 1.15);
            file.axial_tilt_deg = 90.0;
            file.season = 1.0;
            file.rotation_period_h = 500.0;
            file.water_loss = 0.2;
            file.cloud_coverage = 0.12;
        }
        "LAVA WORLD" => {
            // Kepler-10 b: a 20 h year, one side always lit and hot enough to melt.
            file.star_distance_au = 0.0168;
            file.mass_earth = 3.3;
            file.axial_tilt_deg = 0.0;
            file.rotation_period_h = 20.1;
            file.water_loss = 1.0;
            file.climate_moisture = 0.0;
            file.cloud_coverage = 0.0;
            file.erosion_iterations = 0;
            file.pressure_override = Some(0.0);
            file.envelope_override = Some(0.0);
            file.crater_age_override = Some(0.1);
        }
        "SUB-NEPTUNE" => {
            // The most common size of planet found so far, missing from the
            // solar system: 8 M⊕ under hydrogen, veiled by haze (GJ 1214 b).
            file.star_distance_au = 0.3;
            file.mass_earth = 8.0;
            file.axial_tilt_deg = 5.0;
            file.rotation_period_h = 60.0;
            file.envelope_override = Some(1.0);
            file.haze = 0.35;
        }
        "IO" => {
            // Io: tides from Jupiter keep it volcanic, so no crater survives
            // and sulphur covers the rock.
            file.star_distance_au = 5.2;
            file.mass_earth = 0.015;
            file.axial_tilt_deg = 0.0;
            file.rotation_period_h = 42.5;
            file.water_loss = 1.0;
            file.climate_moisture = 0.0;
            file.cloud_coverage = 0.0;
            file.erosion_iterations = 0;
            file.height_scale = 1.5;
            file.pressure_override = Some(0.0);
            file.ice_override = Some(0.0);
            file.crater_age_override = Some(0.0);
            file.volcanism_override = Some(1.0);
        }
        "JUPITER" => {
            // Jupiter: 318 M⊕ at 5.2 AU, 9.9 h day, nearly upright.
            file.star_distance_au = 5.2;
            file.mass_earth = 317.8;
            file.axial_tilt_deg = 3.1;
            file.rotation_period_h = 9.925;
        }
        "SATURN" => {
            // Saturn: 95 M⊕ at 9.5 AU, hazy bands, main rings C to A
            // (1.24-2.27 Saturn radii) opened by its 26.7° tilt.
            file.star_distance_au = 9.54;
            file.mass_earth = 95.2;
            file.axial_tilt_deg = 26.7;
            file.rotation_period_h = 10.66;
            file.ring_inner = 1.24;
            file.ring_outer = 2.27;
            file.ring_opacity = 1.0;
        }
        "URANUS" => {
            // Uranus: ice giant on its side (97.8°), 17.2 h day.
            file.star_distance_au = 19.2;
            file.mass_earth = 14.5;
            file.axial_tilt_deg = 97.8;
            file.rotation_period_h = 17.24;
        }
        "NEPTUNE" => {
            // Neptune: ice giant at 30 AU, 16.1 h day.
            file.star_distance_au = 30.1;
            file.mass_earth = 17.1;
            file.axial_tilt_deg = 28.3;
            file.rotation_period_h = 16.11;
        }
        "WARM JUPITER" => {
            // A Jupiter at 1 AU (~330 K at 1 bar): Sudarsky class II, bright
            // water clouds over muted bands.
            file.star_distance_au = 1.0;
            file.mass_earth = 300.0;
            file.axial_tilt_deg = 3.0;
            file.rotation_period_h = 10.0;
        }
        "HOT JUPITER" => {
            // A warm-to-hot Jupiter at 0.1 AU (~790 K): clear, dark blue
            // skies over a deep deck, tidally locked.
            file.star_distance_au = 0.1;
            file.mass_earth = 300.0;
            file.axial_tilt_deg = 0.0;
            file.rotation_period_h = 276.0;
        }
        "EUROPA" | "GANYMEDE" | "CALLISTO" => {
            // Galilean ice moons at Jupiter's distance, tidally locked.
            // Their crusts differ by age: Europa's ~60 Myr surface keeps
            // few craters under lineae and chaos, Ganymede's grooved bright
            // terrain cuts ~4 Gyr dark terrain, Callisto is saturated.
            file.star_distance_au = 5.2;
            file.axial_tilt_deg = 0.2;
            file.water_loss = 1.0;
            file.climate_moisture = 0.0;
            file.cloud_coverage = 0.0;
            file.erosion_iterations = 0;
            file.height_scale = 4.0;
            let (mass, day_h, crater_age, resurfaced) = match name {
                "EUROPA" => (0.008, 85.2, 0.06, 0.3),
                "GANYMEDE" => (0.0248, 171.7, 3.6, 0.65),
                _ => (0.018, 400.5, 4.4, 0.0),
            };
            file.mass_earth = mass;
            file.rotation_period_h = day_h;
            file.crater_age_override = Some(crater_age);
            file.mare_override = Some(resurfaced);
            // Ganymede and Callisto sit on the cosmic shoreline, where the
            // fit leaves a few mbar; their real O₂ exospheres are ~1e-12 bar.
            file.pressure_override = Some(0.0);
        }
        _ => {} // EARTH: factory defaults.
    }
    file.cloud_seed = file.seed.wrapping_add(1000);
    file.planet_name = format!("planet_{}", file.seed);
}

/// A preset as a complete planet file with the factory view.
pub fn preset_file(name: &str) -> PlanetFile {
    let mut file = PlanetFile::default();
    apply(&mut file, name);
    file
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn earth_preset_is_the_factory_planet() {
        assert_eq!(preset_file("EARTH"), PlanetFile::default());
    }

    #[test]
    fn a_preset_replaces_the_terrain_of_an_older_planet() {
        let mut file = crate::planet_file::empty().expect("an empty file loads");
        file.num_continents = 9;
        apply(&mut file, "EARTH");
        assert_eq!(file, PlanetFile::default());
    }

    #[test]
    fn new_worlds_are_what_their_names_say() {
        let derived = |name: &str| crate::scene::derived(&preset_file(name));
        let lava = derived("LAVA WORLD");
        assert_eq!(lava.envelope, 0.0);
        assert_eq!(lava.surface_pressure_bar, 0.0);
        let io = derived("IO");
        assert_eq!((io.ice_crust, io.envelope), (0.0, 0.0));
        assert_eq!(derived("SUB-NEPTUNE").envelope, 1.0);
        let early_mars = derived("EARLY MARS").base_temperature_c;
        assert!((0.0..30.0).contains(&early_mars), "{early_mars}");
    }

    #[test]
    fn every_preset_passes_validation() {
        for name in PRESETS {
            let file = preset_file(name);
            assert!(
                crate::scene::planet_params(&file).validate().is_ok(),
                "{name} preset is out of range"
            );
        }
    }
}
