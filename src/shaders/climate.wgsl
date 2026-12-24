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
    pos: vec3<f32>, base_temp_c: f32, axial_tilt_rad: f32, season: f32,
) -> f32 {
    let thermal_latitude = climate_thermal_latitude(pos, axial_tilt_rad, season);
    let latitude_fraction = min(abs(thermal_latitude) / 1.57079632679, 1.0);
    let drop = 50.0 * (0.4 * latitude_fraction + 0.6 * latitude_fraction * latitude_fraction);
    // These stationary regional anomalies are shared with weather/export;
    // they do not change when the viewing direction or cloud seed changes.
    let local_anomaly = snoise(pos * 2.0) * 2.0;
    let regional_anomaly = snoise(pos * 0.6 + vec3<f32>(0.0, 400.0, 0.0)) * 4.0;
    return base_temp_c + 15.0 - drop + local_anomaly + regional_anomaly;
}

fn climate_temperature(
    pos: vec3<f32>, height: f32, ocean_level: f32,
    base_temp_c: f32, axial_tilt_rad: f32, season: f32,
) -> f32 {
    return climate_sea_level_temperature(pos, base_temp_c, axial_tilt_rad, season)
        - 6.5 * climate_elevation_km(height, ocean_level);
}

fn climate_hadley_moisture(latitude_rad: f32, hadley_lat: f32, polar_lat: f32) -> f32 {
    let lat_deg = abs(latitude_rad) * 180.0 / 3.14159;
    let itcz = 200.0 * exp(-lat_deg * lat_deg / 200.0);
    let subtropical = -80.0 * exp(-pow(lat_deg - hadley_lat, 2.0) / 60.0);
    let midlatitude = 90.0 * exp(-pow(lat_deg - (hadley_lat + polar_lat) * 0.5, 2.0) / 200.0);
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
    padding: u32,
}

// Equilibrium envelope, not a time-integrated ice-flow solver. Land ice uses
// annual snowfall minus warm-season melt; sea ice uses the saline freezing
// point. Heights retain the climate convention of one terrain unit = 5 km.
fn climate_ice_surface(
    p: vec3<f32>, bed: f32, sea: f32, base_temp: f32,
    tilt: f32, season: f32, seed: u32, ocean_fraction: f32,
) -> IceSurface {
    let elevation_cooling = 6.5 * climate_elevation_km(bed, sea);
    let annual = climate_sea_level_temperature(p, base_temp, tilt, 0.5) - elevation_cooling;
    let winter = min(climate_sea_level_temperature(p, base_temp, tilt, 0.0),
        climate_sea_level_temperature(p, base_temp, tilt, 1.0)) - elevation_cooling;
    let summer = max(climate_sea_level_temperature(p, base_temp, tilt, 0.0),
        climate_sea_level_temperature(p, base_temp, tilt, 1.0)) - elevation_cooling;
    let current = climate_sea_level_temperature(p, base_temp, tilt, season);
    let latitude = climate_latitude(p, tilt);
    let moisture = climate_regional_moisture(p, latitude, 30.0, 60.0, seed,
        clamp(ocean_fraction, 0.0, 1.0));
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
        ice.coverage = ice_ramp(-1.8, -5.0, current) * water;
        let thickness_m = clamp(0.3 + 0.12 * max(-1.8 - current, 0.0), 0.0, 4.0);
        // Hydrostatic freeboard is about a tenth of total sea-ice thickness.
        ice.height = sea + ice.coverage * thickness_m * 0.1 / 5000.0;
        ice.snow = ice_ramp(-3.0, -14.0, current) * (1.0 - 0.75 * bare);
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
    tilt: f32, season: f32, seed: u32, ocean_fraction: f32,
) -> f32 {
    // Height exports retain bathymetry; floating sea ice is a surface material.
    if (bed < sea) { return bed; }
    return climate_ice_surface(p, bed, sea, base_temp, tilt, season, seed, ocean_fraction).height;
}
