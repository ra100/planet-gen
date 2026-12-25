struct WeatherSnapshot {
    face: u32,
    resolution: u32,
    seed: u32,
    storm_count: u32,
    coverage: f32,
    moisture: f32,
    surface_pressure_bar: f32,
    base_temp_c: f32,
    ocean_level: f32,
    axial_tilt_rad: f32,
    season: f32,
    storm_size: f32,
    radius_km: f32,
    rotation_rate_rad_s: f32,
    wind_scale: f32,
    surface_seed: u32,
    ocean_fraction: f32,
}

@group(0) @binding(0) var<uniform> params: WeatherSnapshot;
@group(0) @binding(1) var wind_tex: texture_cube<f32>;
@group(0) @binding(2) var pressure_tex: texture_cube<f32>;
@group(0) @binding(3) var weather_sampler: sampler;
@group(0) @binding(4) var<storage, read> height_data: array<f32>;
@group(0) @binding(5) var mass_tex: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(6) var geometry_tex: texture_storage_2d_array<rgba16float, write>;
@group(0) @binding(7) var spinup_state: texture_cube<f32>;

fn weather_face() -> u32 {
    return params.face & 0xffu;
}

fn smooth_step(edge0: f32, edge1: f32, value: f32) -> f32 {
    let t = clamp((value - edge0) / (edge1 - edge0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn soft_bound(value: f32, bound: f32) -> f32 {
    let nonnegative = max(value, 0.0);
    return bound * nonnegative / (bound + nonnegative);
}

fn sphere_to_face_uv(dir: vec3<f32>) -> vec3<f32> {
    let a = abs(dir);
    if (a.x >= a.y && a.x >= a.z) {
        return select(vec3<f32>(1.0, dir.z / a.x * 0.5 + 0.5, -dir.y / a.x * 0.5 + 0.5), vec3<f32>(0.0, -dir.z / a.x * 0.5 + 0.5, -dir.y / a.x * 0.5 + 0.5), dir.x > 0.0);
    }
    if (a.y >= a.x && a.y >= a.z) {
        return select(vec3<f32>(3.0, dir.x / a.y * 0.5 + 0.5, -dir.z / a.y * 0.5 + 0.5), vec3<f32>(2.0, dir.x / a.y * 0.5 + 0.5, dir.z / a.y * 0.5 + 0.5), dir.y > 0.0);
    }
    return select(vec3<f32>(5.0, -dir.x / a.z * 0.5 + 0.5, -dir.y / a.z * 0.5 + 0.5), vec3<f32>(4.0, dir.x / a.z * 0.5 + 0.5, -dir.y / a.z * 0.5 + 0.5), dir.z > 0.0);
}

fn sample_height(dir: vec3<f32>) -> f32 {
    let fuv = sphere_to_face_uv(dir);
    let res = params.resolution;
    let x = min(u32(fuv.y * f32(res - 1u)), res - 1u);
    let y = min(u32(fuv.z * f32(res - 1u)), res - 1u);
    return height_data[u32(fuv.x) * res * res + y * res + x];
}

fn sample_weather_input(field: texture_cube<f32>, dir: vec3<f32>) -> vec4<f32> {
    let fuv = sphere_to_face_uv(dir);
    let res = f32(textureDimensions(field).x);
    // Input fields include both face endpoints; hardware filtering uses centers.
    // Correct the lattice before diagnosis bakes the duplicate-edge band into mass.
    let uv = (fuv.yz * (res - 1.0) + vec2<f32>(0.5)) / res;
    return textureSampleLevel(field, weather_sampler, cube_to_sphere(u32(fuv.x), uv), 0.0);
}

fn tangent_basis(pos: vec3<f32>) -> mat2x3<f32> {
    let reference = select(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(1.0, 0.0, 0.0), abs(pos.y) > 0.9);
    let east = normalize(cross(reference, pos));
    return mat2x3<f32>(east, normalize(cross(pos, east)));
}

struct TerrainTransect {
    ascent: f32,
    lee_drying: f32,
}

fn terrain_transect(pos: vec3<f32>, wind_dir: vec3<f32>, wind_speed: f32) -> TerrainTransect {
    let step = clamp(220.0 / max(params.radius_km, 1.0), 0.018, 0.065);
    // Match spin-up: seabed slopes cannot lift air or form rain shadows.
    let h0 = max(sample_height(pos), params.ocean_level);
    let h1 = max(sample_height(normalize(pos - wind_dir * step)), params.ocean_level);
    let h2 = max(sample_height(normalize(pos - wind_dir * step * 2.0)), params.ocean_level);
    let h3 = max(sample_height(normalize(pos - wind_dir * step * 3.0)), params.ocean_level);
    let h4 = max(sample_height(normalize(pos - wind_dir * step * 4.0)), params.ocean_level);
    let wind_gate = smooth_step(0.03, 0.20, wind_speed);
    // Only the immediately upwind slope lifts this column. Looking farther
    // upstream crosses a ridge from its lee side and incorrectly creates lift.
    let ascent = max(h0 - h1, 0.0);
    let lee_height = max(max(h1, h2), max(h3, h4)) - h0;
    return TerrainTransect(
        smooth_step(0.0005, 0.015, ascent) * wind_gate,
        smooth_step(0.003, 0.040, lee_height) * wind_gate,
    );
}

fn catalyst_center(index: u32) -> vec3<f32> {
    let rank = f32(reverseBits(index) >> 29u);
    let z = 1.0 - 2.0 * (rank + 0.5) / 8.0;
    let phase = f32(params.seed & 0xffffu) / 65536.0 * 6.2831853;
    let angle = rank * 2.3999632 + phase;
    let base = vec3<f32>(sqrt(max(1.0 - z * z, 0.0)) * cos(angle), z, sqrt(max(1.0 - z * z, 0.0)) * sin(angle));
    let basis = tangent_basis(base);
    let jitter = (noise_seed_offset(params.seed, 201u + index).xy * 0.02 - 1.0) * 0.12;
    return normalize(base + basis[0] * jitter.x + basis[1] * jitter.y);
}

// One storm's position and axes. Built once per storm and then reused: when
// every support lookup rebuilt it, browsers needed minutes and gigabytes to
// compile the inlined copies in `diagnose`.
struct Catalyst {
    center: vec3<f32>,
    along: vec3<f32>,
    across: vec3<f32>,
}

fn catalyst(index: u32) -> Catalyst {
    let center = catalyst_center(index);
    let basis = tangent_basis(center);
    let wind = sample_weather_input(wind_tex, center).xyz;
    let tangent_wind = wind - center * dot(wind, center);
    let along = normalize(tangent_wind + basis[0] * 0.0001);
    return Catalyst(center, along, normalize(cross(center, along)));
}

fn catalyst_support(pos: vec3<f32>, storm: Catalyst) -> f32 {
    let size_t = clamp((params.storm_size - 0.3) / 2.7, 0.0, 1.0);
    let radius = 0.085 + (0.20 - 0.085) * pow(size_t, 2.0135171);
    let delta = pos - storm.center * dot(pos, storm.center);
    let warp_a = snoise(pos * 19.0 + noise_seed_offset(params.seed, 301u));
    let warp_b = snoise(pos * 37.0 + noise_seed_offset(params.seed, 302u));
    let major = radius * 1.45 * (1.0 + warp_a * 0.13);
    let along_distance = dot(delta, storm.along);
    let width_t = smooth_step(-radius * 0.35, radius * 0.55, along_distance);
    let minor = radius * mix(0.56, 0.88, width_t) * (1.0 + warp_b * 0.13);
    let ellipse = pow(along_distance / max(major, 0.001), 2.0)
        + pow(dot(delta, storm.across) / max(minor, 0.001), 2.0);
    return smooth_step(1.0, 0.72, ellipse);
}

fn physical_latitude(pos: vec3<f32>) -> f32 {
    let tilted_y = pos.y * cos(params.axial_tilt_rad) + pos.z * sin(params.axial_tilt_rad);
    return abs(asin(clamp(tilted_y, -1.0, 1.0))) / 1.5707963;
}

fn temperature_at(pos: vec3<f32>) -> f32 {
    return climate_air_temperature(pos, sample_height(pos), params.ocean_level,
        params.base_temp_c, params.axial_tilt_rad, params.season, params.surface_pressure_bar);
}

fn convective_catalyst(pos: vec3<f32>) -> f32 {
    let active_count = min(params.storm_count, 8u);
    var response = 0.0;
    for (var index = 0u; index < active_count; index++) {
        response = max(response, catalyst_support(pos, catalyst(index)));
    }
    return response;
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let res = params.resolution;
    if (id.x >= res || id.y >= res) { return; }
    let uv = vec2<f32>(f32(id.x) / f32(res - 1u), f32(id.y) / f32(res - 1u));
    let pos = cube_to_sphere(weather_face(), uv);
    let wind = sample_weather_input(wind_tex, pos);
    let pressure = sample_weather_input(pressure_tex, pos).r;
    let height = sample_height(pos);
    let wind_tangent = (wind.xyz - pos * dot(wind.xyz, pos)) * params.wind_scale;
    let wind_speed = length(wind_tangent);
    let wind_dir = wind_tangent / max(wind_speed, 0.0001);
    let basis = tangent_basis(pos);
    let east = basis[0];
    let north = basis[1];
    let diagnostic_step = max(1.5 * 1.5707963 / f32(params.resolution), 0.004);
    let east_pos = normalize(pos + east * diagnostic_step);
    let west_pos = normalize(pos - east * diagnostic_step);
    let north_pos = normalize(pos + north * diagnostic_step);
    let south_pos = normalize(pos - north * diagnostic_step);
    let east_wind = sample_weather_input(wind_tex, east_pos).xyz * params.wind_scale;
    let west_wind = sample_weather_input(wind_tex, west_pos).xyz * params.wind_scale;
    let north_wind = sample_weather_input(wind_tex, north_pos).xyz * params.wind_scale;
    let south_wind = sample_weather_input(wind_tex, south_pos).xyz * params.wind_scale;
    let divergence = (dot(east_wind - west_wind, east) + dot(north_wind - south_wind, north))
        / (2.0 * diagnostic_step);
    let convergence = clamp(-divergence * 0.2, -1.0, 1.0);

    let terrain = terrain_transect(pos, wind_dir, wind_speed);
    let terrain_lift = terrain.ascent;
    let rain_shadow = terrain.lee_drying;
    let latitude = physical_latitude(pos);
    let temperature = temperature_at(pos);
    let thermal = smooth_step(-25.0, 30.0, temperature);
    let continentality = wind.a;
    let pressure_factor = smooth_step(0.05, 0.3, params.surface_pressure_bar);
    let marine_fraction = 1.0 - smooth_step(0.15, 0.85, continentality);
    let moisture = clamp(params.moisture, 0.0, 1.0) * pressure_factor * marine_fraction;

    let frontal_step = clamp(300.0 / max(params.radius_km, 1.0), 0.02, 0.08);
    let frontal_east = normalize(pos + east * frontal_step);
    let frontal_west = normalize(pos - east * frontal_step);
    let frontal_north = normalize(pos + north * frontal_step);
    let frontal_south = normalize(pos - north * frontal_step);
    let pressure_east = sample_weather_input(pressure_tex, frontal_east).r;
    let pressure_west = sample_weather_input(pressure_tex, frontal_west).r;
    let pressure_north = sample_weather_input(pressure_tex, frontal_north).r;
    let pressure_south = sample_weather_input(pressure_tex, frontal_south).r;
    let pressure_delta = vec2<f32>(pressure_east - pressure_west, pressure_north - pressure_south);
    let temperature_delta = vec2<f32>(
        temperature_at(frontal_east) - temperature_at(frontal_west),
        temperature_at(frontal_north) - temperature_at(frontal_south),
    );
    let pressure_gradient = length(pressure_delta);
    let zonal_structure = smooth_step(0.5, 3.0, abs(pressure_delta.x));
    let temperature_gradient = length(temperature_delta);
    let frontal_alignment = dot(pressure_delta, temperature_delta)
        / max(pressure_gradient * temperature_gradient, 0.0001);
    let frontal_side = smooth_step(-0.45, 0.45, frontal_alignment);
    let rotation_ratio = clamp(abs(params.rotation_rate_rad_s) / 0.00007292116, 0.1, 4.0);
    let coriolis = smooth_step(0.02, 0.35, latitude * rotation_ratio);
    let frontal = smooth_step(2.0, 12.0, pressure_gradient)
        * smooth_step(1.0, 12.0, temperature_gradient)
        * mix(0.15, 1.0, frontal_side)
        * mix(0.35, 1.0, coriolis);
    let convergent_lift = smooth_step(0.02, 0.35, convergence);
    let divergent_drying = smooth_step(0.02, 0.35, -convergence);
    let inversion = clamp(
        (1.0 - thermal) * 0.45
            + smooth_step(1010.0, 1030.0, pressure) * 0.25
            + continentality * 0.2
            - terrain_lift * 0.25,
        0.0,
        1.0,
    );
    let instability = clamp(thermal * (1.0 - inversion) + terrain_lift * 0.2, 0.0, 1.0);
    let frontal_eligibility = frontal * mix(0.35, 1.0, convergent_lift);
    let orographic_eligibility = terrain_lift * (1.0 - rain_shadow);
    let organized_lift = max(convergent_lift, max(frontal_eligibility, orographic_eligibility));
    let condensation = moisture * clamp(
        0.55 + inversion * 0.45 - divergent_drying * 0.4 - rain_shadow * 0.35,
        0.0,
        1.0,
    );
    let deck_organization = max(zonal_structure, organized_lift);
    let deck_eligibility = condensation * inversion
        * smooth_step(0.04, 0.5, deck_organization);
    let shallow_eligibility = condensation * (1.0 - inversion)
        * smooth_step(0.1, 0.7, instability)
        * smooth_step(0.02, 0.45, organized_lift);
    let low_eligibility = clamp(
        deck_eligibility * 0.65 + shallow_eligibility * 0.45
            + moisture * (frontal_eligibility * 0.3 + orographic_eligibility * 0.45),
        0.0,
        1.0,
    );
    let deep_trigger = clamp(convergent_lift * 0.75 + orographic_eligibility * 0.45
        + frontal_eligibility * 0.35, 0.0, 1.0);
    let storm_potential = moisture * instability * deep_trigger;
    // U15 applies deterministic catalysts during spin-up, not in this baseline pass.
    let deep_eligibility = storm_potential;
    let high_eligibility = moisture
        * clamp(frontal_eligibility * 0.65 + deep_eligibility * 0.7, 0.0, 1.0);
    let physical_eligibility = max(max(low_eligibility, deep_eligibility), high_eligibility);
    let coverage = clamp(params.coverage, 0.0, 1.0);
    // U12 owns final condensate. This pre-spin-up field only modulates
    // eligibility, so coverage stays continuous rather than thresholded.
    let occupancy = coverage * smooth_step(0.01, 0.2, physical_eligibility);
    let low_deep_total = max(low_eligibility + deep_eligibility, 0.000001);
    let low_mass = occupancy * low_eligibility / low_deep_total;
    let deep_mass = occupancy * deep_eligibility / low_deep_total;
    let high_mass = occupancy * clamp(high_eligibility, 0.0, 1.0);

    let base_altitude_km = clamp(
        mix(0.45, 1.8, 1.0 - moisture) + latitude * 0.45 + (1.0 - pressure_factor) * 0.8
            - terrain_lift * 0.25,
        0.2,
        3.0,
    );
    let low_family_total = max(
        deck_eligibility + shallow_eligibility + frontal_eligibility + orographic_eligibility,
        0.0001,
    );
    let low_depth_km = (
        deck_eligibility * 0.45 + shallow_eligibility * 1.8
            + frontal_eligibility * 1.2 + orographic_eligibility * 0.8
    ) / low_family_total;
    let low_top_km = base_altitude_km + clamp(low_depth_km, 0.3, 2.5);
    let deep_top_km = max(low_top_km, base_altitude_km + mix(1.0, 12.0, deep_eligibility * thermal));
    let tropopause_km = mix(8.0, 16.0, thermal) * mix(0.9, 1.05, 1.0 / sqrt(rotation_ratio));
    let high_top_km = max(deep_top_km, clamp(tropopause_km, 7.0, 18.0));
    textureStore(mass_tex, vec2<i32>(id.xy), i32(weather_face()), vec4<f32>(low_mass, deep_mass, high_mass, occupancy));
    textureStore(geometry_tex, vec2<i32>(id.xy), i32(weather_face()), vec4<f32>(base_altitude_km, low_top_km, deep_top_km, high_top_km));
}

@compute @workgroup_size(16, 16)
fn diagnose(@builtin(global_invocation_id) id: vec3<u32>) {
    let res = params.resolution;
    if (id.x >= res || id.y >= res) { return; }
    let uv = vec2<f32>(f32(id.x) / f32(res - 1u), f32(id.y) / f32(res - 1u));
    let pos = cube_to_sphere(weather_face(), uv);
    if (params.coverage <= 0.0 || params.moisture <= 0.0) {
        textureStore(mass_tex, vec2<i32>(id.xy), i32(weather_face()), vec4<f32>(0.0));
        textureStore(geometry_tex, vec2<i32>(id.xy), i32(weather_face()), vec4<f32>(0.0));
        return;
    }

    let wind = sample_weather_input(wind_tex, pos);
    let continentality = clamp(wind.a, 0.0, 1.0);
    let marine_fraction = 1.0 - smooth_step(0.15, 0.85, continentality);
    let thermal = smooth_step(-25.0, 30.0, temperature_at(pos));
    let marine_stability = marine_fraction * smooth_step(0.05, 0.8, 1.0 - thermal);
    let trade_cumulus = marine_fraction * thermal * (1.0 - marine_stability);
    let state = sample_weather_input(spinup_state, pos);

    let wind_tangent = (wind.xyz - pos * dot(wind.xyz, pos)) * params.wind_scale;
    let wind_speed = length(wind_tangent);
    let wind_dir = wind_tangent / max(wind_speed, 0.0001);
    let terrain = terrain_transect(pos, wind_dir, wind_speed);
    let terrain_lift = terrain.ascent;
    let rain_shadow = terrain.lee_drying;

    // Diagnosis preserves U12's transported condensate history. Vapor never
    // becomes cloud mass here, and marine/terrain forcing never adds local mass.
    let transported_low = state.y * 1.25;
    let low = soft_bound(transported_low, 1.0);
    let deep = soft_bound(
        state.z * (1.0 - marine_stability * 0.20),
        1.0 - low,
    );
    // This is a diagnostic down-direction from the available pressure wind,
    // not a vertical-wind or upper-divergence model.
    let anvil_step = params.wind_scale * clamp(600.0 / max(params.radius_km, 1.0), 0.02, 0.10);
    let anvil_spread = anvil_step * 0.08;
    // Near, far, left and right samples; one loop body keeps the shader small.
    var anvil = array<vec4<f32>, 4>();
    // Owner-local steering only contributes when its source is inside that
    // owner's catalyst support. This avoids Voronoi seams in unsupported air.
    for (var owner = 0u; owner < min(params.storm_count, 8u); owner++) {
        let storm = catalyst(owner);
        let lateral = normalize(cross(pos, storm.along) + tangent_basis(pos)[0] * 0.0001);
        let near_pos = normalize(pos - storm.along * anvil_step);
        let sources = array<vec3<f32>, 4>(
            near_pos,
            normalize(pos - storm.along * anvil_step * 2.2),
            normalize(near_pos + lateral * anvil_spread),
            normalize(near_pos - lateral * anvil_spread),
        );
        for (var side = 0u; side < 4u; side++) {
            let source = sources[side];
            anvil[side] = max(anvil[side],
                sample_weather_input(spinup_state, source) * catalyst_support(source, storm));
        }
    }
    let anvil_near = anvil[0];
    let anvil_far = anvil[1];
    let anvil_left = anvil[2];
    let anvil_right = anvil[3];
    // Transported ice can survive after its lower cloud bank evaporates.
    let frontal_high = clamp(state.w * (1.0 - marine_stability * 0.4), 0.0, 1.0);
    let deep_support = max(
        anvil_near.z,
        max(anvil_far.z, max(anvil_left.z, anvil_right.z)),
    );
    let spread_high = anvil_near.w * 0.62 + anvil_far.w * 0.22
        + (anvil_left.w + anvil_right.w) * 0.01
        + anvil_near.z * 0.42 + anvil_far.z * 0.16
        + (anvil_left.z + anvil_right.z) * 0.01;
    let anvil_high = spread_high * smooth_step(0.02, 0.08, deep_support)
        * (1.0 - marine_stability * 0.4);
    let high = clamp(max(frontal_high, anvil_high), 0.0, 1.0);
    let occupancy = max(low, max(deep, high));

    // DS-045 A1: vertical structure follows transported-vapor history, not the
    // static coastline. Saturation of advected vapor is smooth by transport;
    // the residual climate keying spans the whole continentality domain so
    // edges vary over hundreds of texels instead of coastline bands.
    let pressure_factor_diag = smooth_step(0.05, 0.3, params.surface_pressure_bar);
    let local_pressure_diag = clamp(
        sample_weather_input(pressure_tex, pos).r / 1013.0,
        0.8,
        1.2,
    );
    let q_sat_diag = mix(0.16, 0.68, thermal) * pressure_factor_diag * local_pressure_diag;
    let transported_saturation = clamp(state.x / max(q_sat_diag, 0.0001), 0.0, 1.0);
    let marine_air = max(
        transported_saturation,
        1.0 - smooth_step(-0.30, 1.30, continentality),
    );
    let stability_air = marine_air * smooth_step(0.05, 0.8, 1.0 - thermal);

    let deck_base_km = 0.35 + (1.0 - stability_air) * 0.2;
    let deck_thickness_km = 0.3 + 0.9 * (1.0 - thermal) * marine_air;
    let trade_top_km = mix(1.0, 3.0, thermal) * marine_air;
    let base_altitude_km = mix(0.75, deck_base_km, stability_air);
    let low_top_km = mix(
        base_altitude_km + 0.8 + terrain_lift * 0.3,
        mix(base_altitude_km + deck_thickness_km, trade_top_km, trade_cumulus),
        marine_air,
    );
    let storm_size_response = clamp((params.storm_size - 0.3) / 2.7, 0.0, 1.0);
    let deep_top_km = max(
        low_top_km,
        low_top_km + 2.0 + state.z * 8.0
            + convective_catalyst(pos) * (
                smooth_step(0.15, 0.30, deep) * 2.5
                    + smooth_step(0.02, 0.08, deep) * storm_size_response * 5.828
            ),
    );
    let high_top_km = max(deep_top_km, 8.0 + thermal * 8.0);
    textureStore(mass_tex, vec2<i32>(id.xy), i32(weather_face()), vec4<f32>(low, deep, high, occupancy));
    textureStore(geometry_tex, vec2<i32>(id.xy), i32(weather_face()), vec4<f32>(base_altitude_km, low_top_km, deep_top_km, high_top_km));
}
