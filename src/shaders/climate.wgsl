// Shared planetary climate baseline. Concatenate after noise.wgsl.
// base_temp_c is a global reference temperature (Earth ~15 C), not the
// equatorial temperature. Terrain height units represent 5 km independently
// of sea level: changing water coverage must not stretch mountain altitude.

fn climate_latitude(pos: vec3<f32>, axial_tilt_rad: f32) -> f32 {
    let pole_component = pos.y * cos(axial_tilt_rad) + pos.z * sin(axial_tilt_rad);
    return asin(clamp(pole_component, -1.0, 1.0));
}

fn climate_thermal_latitude(pos: vec3<f32>, axial_tilt_rad: f32, season: f32) -> f32 {
    let subsolar_latitude = axial_tilt_rad * clamp((season - 0.5) * 2.0, -1.0, 1.0);
    return climate_latitude(pos, axial_tilt_rad) - subsolar_latitude;
}

fn climate_elevation_km(height: f32, ocean_level: f32) -> f32 {
    return max(height - ocean_level, 0.0) * 5.0;
}

fn climate_sea_level_temperature(
    pos: vec3<f32>, base_temp_c: f32, axial_tilt_rad: f32, season: f32, pressure: f32,
) -> f32 {
    let thermal_latitude = climate_thermal_latitude(pos, axial_tilt_rad, season);
    let latitude_fraction = min(abs(thermal_latitude) / 1.57079632679, 1.0);
    var drop = 50.0 * (0.4 * latitude_fraction + 0.6 * latitude_fraction * latitude_fraction);
    // Heavy air evens the drop out around its mean over the sphere, 12.95 C, so
    // the global mean does not move.
    drop += (1.0 - climate_contrast(pressure)) * (12.95 - drop);
    // These stationary regional anomalies are shared with weather/export;
    // they do not change when the viewing direction or cloud seed changes.
    return base_temp_c + 15.0 - drop
        + climate_regional_anomaly(pos, vec3<f32>(0.0), vec3<f32>(0.0, 400.0, 0.0));
}

// Warm and cold regions as wide as a continent, in C.
fn climate_regional_anomaly(pos: vec3<f32>, near: vec3<f32>, far: vec3<f32>) -> f32 {
    return snoise(pos * 2.0 + near) * 2.0 + snoise(pos * 0.6 + far) * 4.0;
}

fn climate_temperature(
    pos: vec3<f32>, height: f32, ocean_level: f32,
    base_temp_c: f32, axial_tilt_rad: f32, season: f32, pressure: f32,
) -> f32 {
    return climate_sea_level_temperature(pos, base_temp_c, axial_tilt_rad, season, pressure)
        - 6.5 * climate_elevation_km(height, ocean_level);
}

// ---- Circulation under the weight of the air ----
// Every term is exactly neutral at Earth's 1 bar. The scalings come from
// Chemke & Kaspi (2017), idealized GCM runs from 0.5 to 100 bar, and agree
// with the ExoPlaSim runs from 0.1 to 10 bar in docs/research: a heavier
// column holds more heat, so the equator-to-pole contrast shrinks and with it
// the Hadley cells, the eddies and the jets. `pressure` is in bar.
fn climate_air_mass(pressure: f32) -> f32 {
    return clamp(pressure, 0.1, 100.0);
}

// Hadley width scales with rotation^-0.3 here and with pressure^-0.16, so the
// weight of the air acts like a faster rotation. Slow rotators such as Venus
// stay below the floor, where one wide cell fills each hemisphere.
fn climate_effective_rotation(rotation: f32, pressure: f32) -> f32 {
    return max(rotation * pow(climate_air_mass(pressure), 0.16 / 0.3), 0.1);
}

// 0 where one cell spans the hemisphere, 1 where rotation breaks it into jets.
fn climate_jet_regime(rotation: f32, pressure: f32) -> f32 {
    return smoothstep(0.1, 0.3, climate_effective_rotation(rotation, pressure));
}

// Width of jets, eddies and cell edges relative to 1 bar: pressure^-0.2.
fn climate_cell_scale(rotation: f32, pressure: f32) -> f32 {
    return mix(1.0, pow(climate_air_mass(pressure), -0.2), climate_jet_regime(rotation, pressure));
}

// Hadley cell edge in degrees: 30 on Earth, wider on slow rotators, +1 per
// 4 C of warming up to a global mean of 21 C, then narrowing again.
fn climate_hadley_edge(rotation: f32, base_temp_c: f32, pressure: f32) -> f32 {
    var edge = min(30.0 / pow(climate_effective_rotation(rotation, pressure), 0.3), 70.0);
    if (base_temp_c <= 21.0) {
        edge += clamp(base_temp_c - 15.0, -20.0, 6.0) * 0.25;
    } else {
        edge += 1.5 - clamp(base_temp_c - 21.0, 0.0, 14.0) * 0.25;
    }
    return clamp(edge, 10.0, 70.0);
}

// Subpolar low in degrees: the first jet's width beyond the Hadley edge.
fn climate_subpolar_low(rotation: f32, pressure: f32) -> f32 {
    let omega = max(rotation, 0.1);
    let at_one_bar = min(60.0 / pow(omega, 0.2), 80.0);
    if (pressure == 1.0) { return at_one_bar; }
    let hadley = min(30.0 / pow(climate_effective_rotation(rotation, pressure), 0.3), 70.0);
    let jet = at_one_bar - min(30.0 / pow(omega, 0.3), 70.0);
    return min(hadley + jet * climate_cell_scale(rotation, pressure), 80.0);
}

// Speed of the Hadley overturning relative to 1 bar.
fn climate_overturning(pressure: f32) -> f32 {
    return pow(climate_air_mass(pressure), -0.41);
}

// Equator-to-pole and seasonal temperature contrast relative to 1 bar. Four
// fifths of the Hadley narrowing comes from the contrast (width ~ contrast^0.5).
fn climate_contrast(pressure: f32) -> f32 {
    return pow(climate_air_mass(pressure), -0.26);
}

// Rain relative to 1 bar: thin air cycles its water faster, heavy air holds
// on to its cloud (ExoPlaSim precipitation ~ pressure^-0.5).
fn climate_water_cycle(pressure: f32) -> f32 {
    return pow(climate_air_mass(pressure), -0.5);
}

// Vigor of deep convection relative to 1 bar. The same vapor is a smaller
// share of a heavier column, so its latent heat lifts the air less.
fn climate_convection(pressure: f32) -> f32 {
    return pow(climate_air_mass(pressure), -0.4);
}

fn climate_hadley_moisture(latitude_rad: f32, hadley_lat: f32, polar_lat: f32) -> f32 {
    let lat_deg = abs(latitude_rad) * 180.0 / 3.14159;
    let itcz = 200.0 * exp(-lat_deg * lat_deg / 200.0);
    // Squared by hand: pow() is undefined for a negative base.
    let from_dry = lat_deg - hadley_lat;
    let from_middle = lat_deg - (hadley_lat + polar_lat) * 0.5;
    let subtropical = -80.0 * exp(-from_dry * from_dry / 60.0);
    let midlatitude = 90.0 * exp(-from_middle * from_middle / 200.0);
    let polar = -60.0 * smoothstep(polar_lat + 5.0, polar_lat + 25.0, lat_deg);
    return max(itcz + subtropical + midlatitude + polar + 90.0, 10.0);
}

// Annual moisture used by both surface vegetation and land vapor supply.
fn climate_regional_moisture(
    pos: vec3<f32>, latitude: f32, hadley_lat: f32, polar_lat: f32,
    surface_seed: u32, ocean_fraction: f32,
) -> f32 {
    let ocean_scale = 0.25 + 0.75 * ocean_fraction;
    let local = snoise(pos * 3.0 + noise_seed_offset(surface_seed, 73u)) * 0.5;
    let baseline = climate_hadley_moisture(latitude, hadley_lat, polar_lat) * ocean_scale;
    let region = snoise(pos * 0.7 + noise_seed_offset(surface_seed, 74u));
    return (baseline * (0.55 + 0.45 * (local + 0.5)) + 50.0 * (local + 0.5) * ocean_scale)
        * (1.0 + region * 0.25) * (0.5 + ocean_fraction);
}

fn ice_ramp(a: f32, b: f32, x: f32) -> f32 {
    let t = clamp((x - a) / (b - a), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// Global glaciation [0, 1]: with the equator far below freezing (its annual
// mean is base_temp + 15) nothing melts, so even sparse snowfall builds up
// and buries the highlands too. Zero for every climate with an open ocean,
// and for nearly dry worlds, whose water ends up in polar caps like Mars's.
fn climate_glaciation(base_temp_c: f32, ocean_fraction: f32) -> f32 {
    return ice_ramp(-17.0, -21.0, base_temp_c) * ice_ramp(0.10, 0.20, ocean_fraction);
}

struct IceSurface {
    coverage: f32,
    height: f32,
    snow: f32,
    roughness: f32,
}

struct IceMapClimate {
    base_temp_c: f32,
    ocean_level: f32,
    ocean_fraction: f32,
    axial_tilt_rad: f32,
    season: f32,
    seed: u32,
    face: u32,
    surface_pressure_bar: f32,
}

// Meanders and eddies along the edge of the sea ice, as a temperature offset
// in C. Currents fold the pack into lobes of about 1000 km and filaments down
// to 60 km. Longer waves stay weak: three or four of them around a pole make
// the pack a polygon. Winds pack its edge tight on some sides and fray it on
// others. Zero mean, so the ice keeps its area.
fn climate_sea_ice_eddies(p: vec3<f32>, seed: u32) -> f32 {
    let offset = noise_seed_offset(seed, 77u);
    let warp = vec3<f32>(
        snoise(p * 6.0 + offset.yzx), snoise(p * 6.0 + offset.zxy), snoise(p * 6.0 - offset));
    let q = p + warp * 0.03;
    // Each octave is turned against the last, so that no lattice lines up.
    let turn = mat3x3<f32>(0.0, 0.8, 0.6, -0.8, 0.36, -0.48, -0.6, -0.48, 0.64);
    let q1 = turn * q;
    let q2 = turn * q1;
    let q3 = turn * q2;
    let q4 = turn * q3;
    let fray = mix(0.5, 1.5, ice_ramp(-0.5, 0.6, snoise(p * 3.0 + offset.zyx)));
    return 1.2 * snoise(q * 5.0 + offset) + 2.4 * snoise(q1 * 10.0 + offset)
        + fray * (1.3 * snoise(q2 * 22.0 + offset) + 0.7 * snoise(q3 * 50.0 + offset)
            + 0.35 * snoise(q4 * 110.0 + offset));
}

// How far the water at the surface is from the temperature of the air above it,
// in C. The climate's regions are the same on every planet, so they drew one
// and the same outline around every pole; the sea has regions of its own.
fn climate_sea_ice_offset(p: vec3<f32>, seed: u32) -> f32 {
    return climate_regional_anomaly(p, noise_seed_offset(seed, 75u), noise_seed_offset(seed, 76u))
        - climate_regional_anomaly(p, vec3<f32>(0.0), vec3<f32>(0.0, 400.0, 0.0));
}

// Equilibrium envelope, not a time-integrated ice-flow solver. Land ice uses
// annual snowfall minus warm-season melt; sea ice uses the saline freezing
// point. Heights retain the climate convention of one terrain unit = 5 km.
fn climate_ice_surface(
    p: vec3<f32>, bed: f32, sea: f32, base_temp: f32,
    tilt: f32, season: f32, seed: u32, ocean_fraction: f32, pressure: f32,
) -> IceSurface {
    let elevation_cooling = 6.5 * climate_elevation_km(bed, sea);
    let annual = climate_sea_level_temperature(p, base_temp, tilt, 0.5, pressure) - elevation_cooling;
    let winter = min(climate_sea_level_temperature(p, base_temp, tilt, 0.0, pressure),
        climate_sea_level_temperature(p, base_temp, tilt, 1.0, pressure)) - elevation_cooling;
    let summer = max(climate_sea_level_temperature(p, base_temp, tilt, 0.0, pressure),
        climate_sea_level_temperature(p, base_temp, tilt, 1.0, pressure)) - elevation_cooling;
    let current = climate_sea_level_temperature(p, base_temp, tilt, season, pressure);
    let latitude = climate_latitude(p, tilt);
    let moisture = climate_regional_moisture(p, latitude,
        climate_hadley_edge(1.0, 15.0, pressure), climate_subpolar_low(1.0, pressure), seed,
        clamp(ocean_fraction, 0.0, 1.0)) * climate_water_cycle(pressure);
    let water = ice_ramp(0.01, 0.18, ocean_fraction);
    let glaciation = climate_glaciation(base_temp, ocean_fraction);
    // The tropics of a frozen planet lose more to sublimation than they get as
    // snow, which bares blue ice there.
    var bare = 0.0;
    if (glaciation > 0.0) {
        let edge = snoise(p * 2.5) + 0.5 * snoise(p * 7.0) + 0.25 * snoise(p * 19.0);
        bare = glaciation * ice_ramp(0.50, 0.12, abs(latitude) + 0.22 * edge);
    }
    var ice: IceSurface;
    if (bed < sea) {
        var surface = current + climate_sea_ice_offset(p, seed);
        // Water far warmer or colder than the ice edge does not show the eddies.
        let from_edge = abs(surface + 2.6);
        if (from_edge < 8.0) {
            surface += climate_sea_ice_eddies(p, seed) * ice_ramp(8.0, 4.0, from_edge);
        }
        ice.coverage = ice_ramp(-1.8, -3.4, surface) * water;
        let thickness_m = clamp(0.3 + 0.12 * max(-1.8 - surface, 0.0), 0.0, 4.0);
        // Hydrostatic freeboard is about a tenth of total sea-ice thickness.
        ice.height = sea + ice.coverage * thickness_m * 0.1 / 5000.0;
        ice.snow = ice_ramp(-3.0, -14.0, surface) * (1.0 - 0.75 * bare);
        ice.roughness = mix(0.28, 0.68, ice.snow);
        return ice;
    }
    let snowfall = max(moisture, 0.0) * 0.01 * ice_ramp(2.0, -12.0, winter) * water;
    // Degree-day melt proxy (m water equivalent per year). Noise is in the
    // climate/moisture fields, never an independent jagged latitude mask.
    let balance = snowfall - max(summer, 0.0) * 0.16;
    let stable = ice_ramp(0.0, 0.20, balance) * ice_ramp(2.0, -8.0, annual);
    let depth_km = min(3.2, sqrt(max(balance, 0.0)) * 2.4)
        * ice_ramp(2.0, -18.0, annual) * stable;
    let envelope = sea + depth_km / 5.0;
    let burial = ice_ramp(-0.015, 0.035, envelope - bed);
    // Peaks far above the ice stay partly bare: wind strips their snow.
    let peaks = ice_ramp(0.3, 0.8, bed - envelope);
    ice.coverage = max(stable * burial,
        glaciation * ice_ramp(2.0, -8.0, annual) * (1.0 - 0.6 * peaks));
    // Never lower bedrock; high peaks emerge as nunataks. The envelope fills
    // valleys instead of adding the same thickness to every rocky ridge.
    ice.height = max(bed, envelope);
    ice.snow = ice_ramp(1.0, -8.0, current - 6.5 * max(ice.height - sea, 0.0) * 5.0)
        * (1.0 - 0.45 * bare);
    ice.roughness = mix(0.32, 0.78, ice.snow);
    return ice;
}

fn climate_frozen_height(
    p: vec3<f32>, bed: f32, sea: f32, base_temp: f32,
    tilt: f32, season: f32, seed: u32, ocean_fraction: f32, pressure: f32,
) -> f32 {
    // Height exports retain bathymetry; floating sea ice is a surface material.
    if (bed < sea) { return bed; }
    return climate_ice_surface(p, bed, sea, base_temp, tilt, season, seed, ocean_fraction, pressure).height;
}
