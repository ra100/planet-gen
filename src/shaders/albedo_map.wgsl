// Albedo map generation from heightmap + climate model.
// Shares surface_material.wgsl with the preview; neighborhoods use the tile halo.

struct AlbedoParams {
    face: u32,
    resolution: u32,
    seed: u32,
    base_temp_c: f32,
    ocean_level: f32,
    ocean_fraction: f32,
    axial_tilt_rad: f32,
    season: f32,
    tile_offset_x: u32,
    tile_offset_y: u32,
    full_resolution: u32,
    local_height: u32,
    // Rocky-world surface (rocky.wgsl), mirroring the preview uniforms.
    rocky_gravity: f32,
    rocky_crater_age: f32,
    rocky_erosion: f32,
    rocky_mare: f32,
    rocky_volcanism: f32,
    rocky_dichotomy: f32,
    rocky_lid: f32,
    rocky_airless: f32,
    rocky_dust: f32,
    rocky_water_ice: f32,
    rocky_insolation: f32,
    rocky_regolith: f32,
    rocky_ice: f32,
    radius_km: f32,
    // Giant-planet cloud deck (giant.wgsl), mirroring the preview uniforms.
    giant_envelope: f32,
    giant_ice: f32,
    giant_temperature: f32,
    giant_bands: f32,
    giant_haze: f32,
    giant_storms: f32,
    giant_equator: f32,
    surface_pressure_bar: f32,
    rotation_rate: f32, // relative to Earth
    _pad2: f32,
}

@group(0) @binding(0) var<storage, read> heightmap: array<f32>;
@group(0) @binding(1) var<storage, read_write> albedo: array<vec4<f32>>;
@group(0) @binding(2) var<uniform> params: AlbedoParams;
// The river map's six faces, one after the other, packed as 4x8unorm;
// a single word on planets without rivers.
@group(0) @binding(3) var<storage, read> river_map: array<u32>;

fn river_texel(cell: vec2<i32>, size: i32) -> vec3<f32> {
    let at = clamp(cell, vec2<i32>(0), vec2<i32>(size - 1));
    return unpack4x8unorm(river_map[(i32(params.face) * size + at.y) * size + at.x]).xyz;
}

// Banks, open water and glacier ice, filtered like the preview's cube map.
fn sample_river(uv: vec2<f32>) -> vec3<f32> {
    let size = i32(round(sqrt(f32(arrayLength(&river_map) / 6u))));
    if (size == 0) { return vec3<f32>(0.0); }
    let place = uv * f32(size) - 0.5;
    let base = vec2<i32>(floor(place));
    let f = fract(place);
    return mix(
        mix(river_texel(base, size), river_texel(base + vec2<i32>(1, 0), size), f.x),
        mix(river_texel(base + vec2<i32>(0, 1), size), river_texel(base + vec2<i32>(1, 1), size), f.x),
        f.y);
}

// ---- Temperature (matches preview shader) ----
fn compute_temperature(sphere_pos: vec3<f32>, height: f32) -> f32 {
    return climate_temperature(sphere_pos, height, params.ocean_level, params.base_temp_c, params.axial_tilt_rad, params.season,
        params.surface_pressure_bar);
}

// ---- Hadley cell moisture ----
fn hadley_cell_moisture(lat_rad: f32) -> f32 {
    return climate_hadley_moisture(lat_rad,
        climate_hadley_edge(params.rotation_rate, params.base_temp_c, params.surface_pressure_bar),
        climate_subpolar_low(params.rotation_rate, params.surface_pressure_bar));
}

fn compute_moisture(sphere_pos: vec3<f32>, height: f32) -> f32 {
    let tilt = params.axial_tilt_rad;
    let tilted_y = sphere_pos.y * cos(tilt) + sphere_pos.z * sin(tilt);
    let effective_lat = asin(clamp(tilted_y, -1.0, 1.0));

    // Shift Hadley cells with thermal equator (matches preview shader)
    let thermal_lat = effective_lat;

    let ocean_scale = 0.25 + 0.75 * params.ocean_fraction;
    let hadley_base = hadley_cell_moisture(thermal_lat) * ocean_scale;

    let noise1 = snoise(sphere_pos * 3.0 + noise_seed_offset(params.seed, 73u));
    let local_var = noise1 * 0.5;
    var moisture = hadley_base * (0.55 + 0.45 * (local_var + 0.5));
    moisture += 50.0 * (local_var + 0.5) * ocean_scale;

    // Simplified continentality (no cubemap sampling - use local height proxy)
    let is_land = height > params.ocean_level;
    if (is_land) {
        let land_height = (height - params.ocean_level) / max(1.0 - params.ocean_level, 0.01);
        moisture *= 0.6 + 0.4 * (1.0 - clamp(land_height, 0.0, 1.0));
    }

    // Tile-local export has no wind cubemap; elevation limits inland moisture.
    if (is_land) {
        let land_height = (height - params.ocean_level) / max(1.0 - params.ocean_level, 0.01);
        if (land_height > 0.3) {
            let shadow = clamp((land_height - 0.3) / 0.4, 0.0, 1.0);
            moisture *= 1.0 - shadow * 0.4;
        }
    }

    moisture *= 1.0 + snoise(sphere_pos * 0.7 + noise_seed_offset(params.seed, 74u)) * 0.25;
    moisture *= climate_water_cycle(params.surface_pressure_bar);
    return clamp(moisture * (0.5 + params.ocean_fraction), 0.0, 400.0);
}

fn smooth_step(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = clamp((x - edge0) / (edge1 - edge0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn albedo_height(x: i32, y: i32) -> f32 {
    let px = u32(clamp(x, 0, i32(params.resolution) - 1));
    let py = u32(clamp(y, 0, i32(params.local_height) - 1));
    return heightmap[py * params.resolution + px];
}

fn albedo_relief(x: u32, y: u32, height: f32, uv: vec2<f32>) -> vec2<f32> {
    let radius = max(1, i32(params.full_resolution / 500u));
    let e = albedo_height(i32(x) + radius, i32(y));
    let w = albedo_height(i32(x) - radius, i32(y));
    let n = albedo_height(i32(x), i32(y) + radius);
    let s = albedo_height(i32(x), i32(y) - radius);
    let du = f32(radius) / f32(params.full_resolution - 1u);
    let dx = distance(cube_to_sphere(params.face, uv + vec2<f32>(du, 0.0)),
        cube_to_sphere(params.face, uv - vec2<f32>(du, 0.0)));
    let dy = distance(cube_to_sphere(params.face, uv + vec2<f32>(0.0, du)),
        cube_to_sphere(params.face, uv - vec2<f32>(0.0, du)));
    let tangent_x = (cube_to_sphere(params.face, uv + vec2<f32>(du, 0.0))
        - cube_to_sphere(params.face, uv - vec2<f32>(du, 0.0))) / max(dx, 0.00001);
    let tangent_y = (cube_to_sphere(params.face, uv + vec2<f32>(0.0, du))
        - cube_to_sphere(params.face, uv - vec2<f32>(0.0, du))) / max(dy, 0.00001);
    let correlation = dot(tangent_x, tangent_y);
    let gradient = vec2<f32>((e - w) / max(dx, 0.00001), (n - s) / max(dy, 0.00001));
    // Cube-face axes are oblique away from their centers. The inverse metric
    // keeps rock exposure and snow retention independent of the selected face.
    let slope = sqrt(max((dot(gradient, gradient) - 2.0 * correlation * gradient.x * gradient.y)
        / max(1.0 - correlation * correlation, 0.00001), 0.0));
    let valley = material_ramp(0.001, 0.012, max(min(e, w), min(n, s)) - height);
    return vec2<f32>(slope, valley);
}

// Same parameters as the terrain pass at this face resolution.
fn map_rocky_params() -> RockyParams {
    var prm: RockyParams;
    prm.seed = params.seed;
    prm.radius_km = max(params.radius_km, 100.0);
    prm.gravity = params.rocky_gravity;
    prm.crater_age = params.rocky_crater_age;
    prm.erosion = params.rocky_erosion;
    prm.mare = params.rocky_mare;
    prm.volcanism = params.rocky_volcanism;
    prm.dichotomy = params.rocky_dichotomy;
    prm.lid = params.rocky_lid;
    prm.min_crater_km = 4.0 * 1.5707963 * prm.radius_km / f32(params.full_resolution);
    prm.airless = params.rocky_airless;
    prm.dust = params.rocky_dust;
    prm.ice = params.rocky_ice;
    return prm;
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let res = params.resolution;
    if (id.x >= res || id.y >= params.local_height) {
        return;
    }

    let idx = id.y * res + id.x;

    // Compute global UV using tile offsets
    let full_res = params.full_resolution;
    let global_x = params.tile_offset_x + id.x;
    let global_y = params.tile_offset_y + id.y;
    let uv = vec2<f32>(
        f32(global_x) / f32(full_res - 1u),
        f32(global_y) / f32(full_res - 1u)
    );
    let sphere_pos = cube_to_sphere(params.face, uv);

    let height = heightmap[idx];
    let is_ocean = height < params.ocean_level;

    let color_var = snoise(sphere_pos * 8.0 + noise_seed_offset(params.seed, 72u));
    let temp = compute_temperature(sphere_pos, height);
    let cap = climate_ice_surface(sphere_pos, height, params.ocean_level, params.base_temp_c,
        params.axial_tilt_rad, params.season, params.seed, params.ocean_fraction,
        params.surface_pressure_bar);
    var surface_color: vec3<f32>;
    if (is_ocean) {
        let depth = clamp((params.ocean_level - height) / max(params.ocean_level + 1.0, 0.5), 0.0, 1.0);
        let ocean_color = surface_ocean_albedo(sphere_pos, params.seed, depth, temp);
        surface_color = ocean_color;
    } else {
        let mean_temp = climate_temperature(sphere_pos, height, params.ocean_level,
            params.base_temp_c, params.axial_tilt_rad, 0.5, params.surface_pressure_bar);
        let moisture = compute_moisture(sphere_pos, height);
        let land_height = clamp((height - params.ocean_level) / max(1.0 - params.ocean_level, 0.01), 0.0, 1.0);
        let relief = albedo_relief(id.x, id.y, height, uv);
        let river = sample_river(uv);
        surface_color = surface_land_albedo(sphere_pos, params.seed, mean_temp,
            moisture, temp, land_height, relief.x, relief.y, params.ocean_fraction, river.xy);
        surface_color = surface_sand_seas(surface_color, sphere_pos, params.seed, land_height,
            relief.x, params.ocean_fraction, params.rocky_dust);
        let snow = material_ramp(0.34, 0.82, land_height) * material_ramp(2.0, -14.0, temp)
            * material_ramp(5.5, 1.5, relief.x) * mix(0.12, 1.0, material_ramp(15.0, 75.0, moisture));
        let snow_color = mix(vec3<f32>(0.90, 0.93, 0.96), vec3<f32>(0.78, 0.86, 0.93), land_height * snow);
        var snow_cover = snow;
        if (params.rocky_regolith > 0.0) {
            // Bare regolith, as in the preview; no mountain snow without water.
            let prm = map_rocky_params();
            let units = rk_material(sphere_pos, prm);
            let regolith = rk_albedo(sphere_pos, prm, units, relief.x * 5.0 / prm.radius_km,
                relief.y, height * 5.0, params.rocky_insolation);
            surface_color = mix(surface_color, regolith, params.rocky_regolith);
            snow_cover *= 1.0 - params.rocky_regolith;
        }
        surface_color = mix(surface_color, snow_color + vec3<f32>(color_var * 0.012), snow_cover);
        surface_color = mix(surface_color, surface_glacier_albedo(temp, color_var), river.z);
    }
    var ice_albedo = mix(vec3<f32>(0.56, 0.72, 0.82), vec3<f32>(0.90, 0.93, 0.96), cap.snow)
        + vec3<f32>(color_var * 0.012);
    var ice_coverage = cap.coverage;
    if (params.rocky_regolith > 0.0) {
        // Dusty polar frost, as in the preview.
        let frost = rk_frost(sphere_pos, map_rocky_params(),
            climate_latitude(sphere_pos, params.axial_tilt_rad), params.axial_tilt_rad,
            params.season, params.base_temp_c - 35.0, params.rocky_water_ice);
        ice_coverage = mix(ice_coverage, frost, params.rocky_regolith);
        let frost_snow = mix(cap.snow, 1.0, params.rocky_regolith);
        let ice = mix(vec3<f32>(0.56, 0.72, 0.82), vec3<f32>(0.90, 0.93, 0.96), frost_snow)
            + vec3<f32>(color_var * 0.012);
        let frost_albedo = vec3<f32>(0.74, 0.71, 0.67) * (1.0 + 0.05 * color_var);
        ice_albedo = mix(ice, frost_albedo, params.rocky_regolith);
    }
    surface_color = mix(surface_color, ice_albedo, ice_coverage);
    if (params.giant_envelope > 0.0) {
        var prm: GiantParams;
        prm.seed = params.seed;
        prm.envelope = params.giant_envelope;
        prm.ice = params.giant_ice;
        prm.temperature = params.giant_temperature;
        prm.bands = params.giant_bands;
        prm.haze = params.giant_haze;
        prm.storms = params.giant_storms;
        prm.equator = params.giant_equator;
        prm.tilt = params.axial_tilt_rad;
        prm.season = params.season;
        let texel = 2.0 / f32(full_res);
        surface_color = mix(surface_color, gg_albedo(sphere_pos, prm, texel), params.giant_envelope);
    }

    albedo[idx] = vec4<f32>(surface_color, 1.0);
}
