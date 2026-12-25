// Wind field compute shader: analytical circulation from terrain + continentality.
// Pressure and circulation share a longitude-varying thermal trough.
// Includes cube_sphere.wgsl, noise.wgsl and climate.wgsl (concatenated at load time).
//
// Mode 0: Init continentality (ocean=0, land=1)
// Mode 1: Smooth continentality (diffuse, ocean stays 0)
// Mode 2: Pressure field (7-term: ITCZ, subtropical, continental thermal, etc.)
// Mode 3: Analytical circulation with bounded streamfunction steering

struct WindFieldParams {
    face: u32,
    resolution: u32,
    mode: u32,
    seed: u32,
    ocean_level: f32,
    axial_tilt_rad: f32,
    season: f32,           // 0=winter, 0.5=equinox, 1=summer
    smooth_weight: f32,    // smoothing strength per iteration (0.15 typical)
    rotation_rate: f32,    // relative to Earth (1.0 = 24h, 0.5 = 48h, 2.0 = 12h)
    base_temp_c: f32,      // planet mean temperature °C (15 = Earth)
    atm_pressure: f32,     // atmospheric pressure in bar (1.0 = Earth)
    wind_scale: f32,
}

@group(0) @binding(0) var<uniform> params: WindFieldParams;
@group(0) @binding(1) var<storage, read> src: array<f32>;     // source data (all 6 faces)
@group(0) @binding(2) var<storage, read_write> dst: array<f32>; // destination (all 6 faces)
@group(0) @binding(3) var<storage, read> height_data: array<f32>; // terrain height (all 6 faces)
@group(0) @binding(4) var output_tex: texture_storage_2d_array<rgba16float, write>;

const PI: f32 = 3.14159265;
const DEG: f32 = 0.01745329; // PI / 180

fn smooth_step(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = clamp((x - edge0) / (edge1 - edge0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

// === Cross-face sampling with bilinear interpolation ===

fn sphere_to_face_uv(dir: vec3<f32>) -> vec3<f32> {
    let abs_dir = abs(dir);
    var face_idx: f32;
    var u: f32;
    var v: f32;

    if (abs_dir.x >= abs_dir.y && abs_dir.x >= abs_dir.z) {
        if (dir.x > 0.0) {
            face_idx = 0.0; u = -dir.z / abs_dir.x; v = -dir.y / abs_dir.x;
        } else {
            face_idx = 1.0; u = dir.z / abs_dir.x; v = -dir.y / abs_dir.x;
        }
    } else if (abs_dir.y >= abs_dir.x && abs_dir.y >= abs_dir.z) {
        if (dir.y > 0.0) {
            face_idx = 2.0; u = dir.x / abs_dir.y; v = dir.z / abs_dir.y;
        } else {
            face_idx = 3.0; u = dir.x / abs_dir.y; v = -dir.z / abs_dir.y;
        }
    } else {
        if (dir.z > 0.0) {
            face_idx = 4.0; u = dir.x / abs_dir.z; v = -dir.y / abs_dir.z;
        } else {
            face_idx = 5.0; u = -dir.x / abs_dir.z; v = -dir.y / abs_dir.z;
        }
    }
    return vec3<f32>(face_idx, u * 0.5 + 0.5, v * 0.5 + 0.5);
}

fn sample_src(dir: vec3<f32>) -> f32 {
    let fuv = sphere_to_face_uv(dir);
    let face = u32(fuv.x);
    let res = params.resolution;
    // Bilinear interpolation prevents discontinuities at cubemap face boundaries.
    let fx = fuv.y * f32(res - 1u);
    let fy = fuv.z * f32(res - 1u);
    let x0 = clamp(u32(fx), 0u, res - 2u);
    let y0 = clamp(u32(fy), 0u, res - 2u);
    let tx = fx - f32(x0);
    let ty = fy - f32(y0);
    let base = face * res * res;
    let v00 = src[base + y0 * res + x0];
    let v10 = src[base + y0 * res + x0 + 1u];
    let v01 = src[base + (y0 + 1u) * res + x0];
    let v11 = src[base + (y0 + 1u) * res + x0 + 1u];
    return mix(mix(v00, v10, tx), mix(v01, v11, tx), ty);
}

fn sample_height(dir: vec3<f32>) -> f32 {
    let fuv = sphere_to_face_uv(dir);
    let face = u32(fuv.x);
    let res = params.resolution;
    let fx = fuv.y * f32(res - 1u);
    let fy = fuv.z * f32(res - 1u);
    let x0 = clamp(u32(fx), 0u, res - 2u);
    let y0 = clamp(u32(fy), 0u, res - 2u);
    let tx = fx - f32(x0);
    let ty = fy - f32(y0);
    let base = face * res * res;
    let v00 = height_data[base + y0 * res + x0];
    let v10 = height_data[base + y0 * res + x0 + 1u];
    let v01 = height_data[base + (y0 + 1u) * res + x0];
    let v11 = height_data[base + (y0 + 1u) * res + x0 + 1u];
    return mix(mix(v00, v10, tx), mix(v01, v11, tx), ty);
}

// A seeded streamfunction yields a bounded, seam-free curl in the local tangent plane.
fn streamfunction(pos: vec3<f32>) -> f32 {
    // Strong advection stretches the smallest resolved eddies into sub-texel
    // folds. Retain broad curls while reducing that unresolved steering.
    let fine = mix(1.0, 0.70, smooth_step(1.25, 3.75, params.wind_scale));
    // The large eddies shrink with the jets that carry them.
    let large = pos / cell_scale();
    return snoise(large * 3.2 + noise_seed_offset(params.seed, 18u)) * 0.65
        + snoise(large * 6.7 + noise_seed_offset(params.seed, 19u)) * 0.35
        + snoise(pos * 18.0 + noise_seed_offset(params.seed, 20u)) * 0.06
        + snoise(pos * 46.0 + noise_seed_offset(params.seed, 21u)) * (0.028 * fine)
        + snoise(pos * 85.0 + noise_seed_offset(params.seed, 24u))
            * (0.008 * fine * smooth_step(192.0, 384.0, f32(params.resolution)));
}

fn stream_curl(pos: vec3<f32>, east: vec3<f32>, north: vec3<f32>) -> vec3<f32> {
    // Resolve the shorter eddies instead of averaging their opposing sides.
    let step = max(0.5 * 1.5707963 / f32(params.resolution), 0.001);
    let d_east = (streamfunction(normalize(pos + east * step))
        - streamfunction(normalize(pos - east * step))) / (2.0 * step);
    let d_north = (streamfunction(normalize(pos + north * step))
        - streamfunction(normalize(pos - north * step))) / (2.0 * step);
    return east * d_north - north * d_east;
}

// Keep actual eddy strength. Normalizing curl alone made arbitrarily weak
// gradients steer as strongly as storm-scale gradients around every extremum.
fn bounded_stream_steering(curl: vec3<f32>) -> vec3<f32> {
    return curl / sqrt(9.0 + dot(curl, curl));
}

fn thermal_trough_latitude(pos: vec3<f32>, continentality: f32) -> f32 {
    let season_sign = clamp((params.season - 0.5) * 2.0, -1.0, 1.0);
    let meander = snoise(pos * 1.5 + noise_seed_offset(params.seed, 10u)) * 5.0;
    // Thin air follows the sun far into the summer hemisphere; heavy air lags.
    let swing = climate_contrast(params.atm_pressure);
    return 5.0 * season_sign * swing * (params.axial_tilt_rad / (23.4 * DEG))
        + meander * cell_scale() + continentality * 15.0 * season_sign * swing;
}

// === Mode 0: Initialize continentality ===

fn init_continentality(pos: vec3<f32>, idx: u32) {
    let h = height_data[idx];
    // Ocean = 0, Land = 1
    dst[idx] = select(0.0, 1.0, h > params.ocean_level);
}

// === Mode 1: Smooth continentality ===
// Iterative diffusion: each land cell averages with neighbors.
// Ocean cells are clamped to 0 (act as sinks).
// After ~40 iterations, coastal land ≈ 0.1, deep interior ≈ 0.8-1.0.

fn smooth_continentality(pos: vec3<f32>, idx: u32) {
    let h = height_data[idx];
    if (h <= params.ocean_level) {
        dst[idx] = 0.0; // Ocean always 0
        return;
    }

    let current = src[idx];
    let res = params.resolution;

    // Build tangent-plane offsets for 4 cardinal neighbors
    var up_ref = vec3<f32>(0.0, 1.0, 0.0);
    if (abs(pos.y) > 0.95) { up_ref = vec3<f32>(1.0, 0.0, 0.0); }
    let east = normalize(cross(up_ref, pos));
    let north = normalize(cross(pos, east));
    let step = 1.2 / f32(res); // ~1 texel in sphere coords

    let n0 = sample_src(normalize(pos + east * step));
    let n1 = sample_src(normalize(pos - east * step));
    let n2 = sample_src(normalize(pos + north * step));
    let n3 = sample_src(normalize(pos - north * step));

    let avg = (n0 + n1 + n2 + n3) * 0.25;
    let w = params.smooth_weight;
    dst[idx] = current * (1.0 - w) + avg * w;
}

// === Mode 2: Pressure field ===
// Rotation-rate-dependent cell boundaries (Kaspi & Showman 2015).
// Temperature-dependent Hadley width (+1° per 4°C, reverses at 21°C).
// Pressure-dependent wind scaling from ExoPlaSim data.

// Cell boundaries from rotation, temperature and the weight of the air
// (climate.wgsl), shared with the preview and the spin-up.
fn hadley_top_lat() -> f32 {
    return climate_hadley_edge(params.rotation_rate, params.base_temp_c, params.atm_pressure);
}

fn subpolar_lat() -> f32 {
    return climate_subpolar_low(params.rotation_rate, params.atm_pressure);
}

fn cell_scale() -> f32 {
    return climate_cell_scale(params.rotation_rate, params.atm_pressure);
}

// Heavy air breaks the polar cap into more, narrower jets. 0 up to 1.5 bar.
fn extra_jets() -> f32 {
    return smooth_step(1.5, 5.0, params.atm_pressure)
        * climate_jet_regime(params.rotation_rate, params.atm_pressure);
}

fn compute_pressure(pos: vec3<f32>, idx: u32) {
    let continentality = src[idx]; // from smoothed continentality
    let height = height_data[idx];

    let tilt = params.axial_tilt_rad;
    let tilted_y = pos.y * cos(tilt) + pos.z * sin(tilt);
    let lat = asin(clamp(tilted_y, -1.0, 1.0));
    let lat_deg = lat / DEG;
    let abs_lat_deg = abs(lat_deg);

    let season_sign = clamp((params.season - 0.5) * 2.0, -1.0, 1.0);

    // Rotation-dependent cell boundaries
    let hadley_lat = hadley_top_lat();
    let polar_lat = subpolar_lat();
    let scale = cell_scale();
    let belt = 14.0 * scale;

    var pressure = 1013.0;

    // (a) ITCZ low — longitude-varying, follows thermal equator
    // Monsoon: ITCZ shifts 15-20° poleward over large continents in summer
    let itcz_lat = thermal_trough_latitude(pos, continentality);
    let d_itcz = lat_deg - itcz_lat;
    pressure -= 15.0 * exp(-0.5 * pow(d_itcz / (8.0 * scale), 2.0));

    // (b) Subtropical highs at ±hadley_lat — weakened over hot land
    // Wide Gaussians (sigma 14°) for smooth pressure transitions → no sharp wind lines
    let season_shift = season_sign * 5.0;
    let nh_sub = hadley_lat + season_shift;
    let sh_sub = -(hadley_lat - season_shift);
    let high_intensity = 12.0 * (1.0 - 0.35 * continentality);
    pressure += high_intensity * exp(-0.5 * pow((lat_deg - nh_sub) / belt, 2.0));
    pressure += high_intensity * exp(-0.5 * pow((lat_deg - sh_sub) / belt, 2.0));

    // (c) Subpolar lows at ±polar_lat — wide Gaussians
    pressure -= 10.0 * exp(-0.5 * pow((lat_deg - polar_lat) / belt, 2.0));
    pressure -= 10.0 * exp(-0.5 * pow((lat_deg + polar_lat) / belt, 2.0));

    // (d) Polar highs at ±85°
    pressure += 8.0 * exp(-0.5 * pow((lat_deg - 85.0) / 8.0, 2.0));
    pressure += 8.0 * exp(-0.5 * pow((lat_deg + 85.0) / 8.0, 2.0));

    let outer_jets = extra_jets();
    if (outer_jets > 0.0) {
        let beyond = max((abs_lat_deg - polar_lat) / max(polar_lat - hadley_lat, 5.0), 0.0);
        pressure += outer_jets * 8.0 * (0.5 - 0.5 * cos(PI * beyond));
    }

    // (e) Continental thermal modifier (monsoon driver)
    let continental_scale = smooth_step(0.2, 0.5, continentality);
    if (continental_scale > 0.001) {
        let lat_factor = smooth_step(15.0, 30.0, abs_lat_deg)
                       * smooth_step(90.0, 60.0, abs_lat_deg);
        let local_summer = season_sign * sign(lat) * 0.5 + 0.5;
        pressure += climate_contrast(params.atm_pressure)
            * mix(14.0, -10.0, local_summer) * lat_factor * continental_scale;
    }

    // (f) Semi-permanent ocean pressure cells — breaks latitude bands over water.
    // On Earth, subtropical highs cluster into 3-5 distinct cells per hemisphere
    // (Azores, Pacific, etc.) rather than forming a continuous belt.
    // Low-freq noise seeded by position creates persistent cell structure.
    if (continentality < 0.15) {
        // Subtropical cell splitting: noise modulates high intensity by longitude
        let cell_noise = snoise(pos * 2.5 + noise_seed_offset(params.seed, 11u)) * 0.5
                       + snoise(pos * 1.2 + noise_seed_offset(params.seed, 12u)) * 0.3;
        let sub_belt = smooth_step(hadley_lat - 12.0 * scale, hadley_lat, abs_lat_deg)
                     * smooth_step(hadley_lat + 15.0 * scale, hadley_lat + 5.0 * scale, abs_lat_deg);
        // Cells: ±5 hPa variation within subtropical belt
        pressure += cell_noise * 5.0 * sub_belt;

        // Mid-latitude storm track undulation: subpolar lows meander
        let storm_track = smooth_step(polar_lat - 15.0 * scale, polar_lat - 5.0 * scale, abs_lat_deg)
                        * smooth_step(polar_lat + 10.0 * scale, polar_lat, abs_lat_deg);
        let meander = snoise(pos * 3.0 + noise_seed_offset(params.seed, 13u));
        pressure += meander * 4.0 * storm_track;
    }

    // (g) Elevation (barometric) — mild
    let elev_km = max(height - params.ocean_level, 0.0) * 5.0; // rough height mapping
    pressure -= 3.0 * elev_km;

    // (h) Noise perturbation (±3 hPa, slightly stronger than before)
    pressure += snoise(pos * 2.0 + noise_seed_offset(params.seed, 14u)) * 3.0;

    // (i) DS-046 mesoscale cells: two seed-stable octaves (pos×8…×24, ±2.5 hPa)
    // add 100–1,000 km convergence/divergence structure so frontal lift and
    // column pressure vary at storm scale instead of tracing only continental
    // outlines.
    pressure += snoise(pos * 8.0 + noise_seed_offset(params.seed, 22u)) * 1.6;
    pressure += snoise(pos * 24.0 + noise_seed_offset(params.seed, 23u)) * 0.9;

    dst[idx] = pressure;
    textureStore(output_tex, vec2<i32>(i32(idx % params.resolution), i32((idx / params.resolution) % params.resolution)), i32(params.face), vec4<f32>(pressure, 0.0, 0.0, 0.0));
}

// === Mode 3: Direct analytical wind (no pressure gradients) ===
// Computes wind directly from latitude + noise + terrain deflection.
// Smooth by construction: uses smooth_step for cell boundaries, not finite differences.
// src buffer contains continentality (for monsoon/land effects).

fn compute_wind(pos: vec3<f32>, idx: u32) {
    let res = params.resolution;

    // Tilt setup — needed by everything below
    let tilt = params.axial_tilt_rad;
    let ct = cos(tilt);
    let st = sin(tilt);

    // Keep the circulation axis fixed. Blending to a second axis moved the
    // frame singularity into the polar weather belt and kinked its flow.
    let tilted_pole = vec3<f32>(0.0, ct, st);
    let zonal = cross(tilted_pole, pos);
    let zonal_length = length(zonal);
    let east = zonal / max(zonal_length, 0.00001);
    let north = cross(pos, east);

    // Latitude in tilted frame
    let tilted_y = pos.y * ct + pos.z * st;
    let lat = asin(clamp(tilted_y, -1.0, 1.0));
    // Position rotated into tilted frame for noise alignment
    let tilted_pos = vec3<f32>(pos.x, pos.y * ct + pos.z * st, -pos.y * st + pos.z * ct);

    // Rotation-dependent cell boundaries (same as preview shader)
    let hadley = hadley_top_lat();
    let polar = subpolar_lat();
    let scale = cell_scale();

    // Seasonal shift
    let season_shift = params.axial_tilt_rad * ((params.season - 0.5) * 2.0) * 0.4;
    let shifted_lat = lat - season_shift;

    // Cell boundary wobble: shifts effective latitude to break concentric rings.
    // Three components: noise + continental (monsoon) + elevation (orographic).
    let noise_wobble = snoise(
        tilted_pos * 2.0 + noise_seed_offset(params.seed, 15u),
    ) * 8.0;

    // Continental wobble (monsoon): Hadley cell extends poleward over large continents.
    // Reads smoothed continentality (80-iteration diffusion = no coastline edges).
    // Has a base effect even at equinox (thermal forcing) + seasonal amplification.
    let continentality = sample_src(pos);
    let season_amp = (params.season - 0.5) * 2.0; // -1 to +1
    let thermal_base = continentality * 2.0; // always-on: continents are warmer → shift
    let seasonal_boost = continentality * 5.0 * season_amp * sign(lat + 0.0001);
    let continental_wobble = thermal_base + seasonal_boost;

    // Elevation wobble: major mountain ranges (>2km) shift cell boundaries.
    // High threshold ensures flat coasts contribute zero → no coastline ghosting.
    let height = height_data[idx];
    let elevation = max(height - params.ocean_level, 0.0);
    let mountain_wobble = smooth_step(0.06, 0.20, elevation) * 5.0;

    let lat_deg = abs(shifted_lat) / DEG + (noise_wobble + continental_wobble + mountain_wobble) * scale;

    // === Three-cell zonal wind (WIDE smooth_step for gentle transitions) ===
    // Wide transitions (15-20°) prevent sharp rings visible from pole view.
    let trade_top = hadley * 0.6;
    let trade_full = hadley * 1.2;
    let west_start = hadley * 0.7;
    let west_end = polar * 0.85;
    let polar_start = polar * 0.8;

    let trade = (1.0 - smooth_step(trade_top, trade_full, lat_deg)) * -0.8;
    let westerly = smooth_step(west_start, west_start + 15.0 * scale, lat_deg)
                 * (1.0 - smooth_step(west_end - 8.0 * scale, west_end + 12.0 * scale, lat_deg)) * 0.85;
    let polar_east = smooth_step(polar_start, polar_start + 15.0 * scale, lat_deg) * -0.45;
    var wind_e = trade + westerly + polar_east;
    let outer_jets = extra_jets();
    if (outer_jets > 0.0) {
        // Westerly jets return one cell width apart, fading at the pole.
        let beyond = max((lat_deg - polar) / max(polar - hadley, 5.0) - 0.5, 0.0);
        wind_e += outer_jets * 0.80 * (0.5 - 0.5 * cos(PI * beyond))
            * (1.0 - smooth_step(78.0, 88.0, lat_deg));
    }

    // Surface convergence follows the same meandering/seasonal trough as
    // pressure, rather than collecting moisture on a separate latitude ring.
    let thermal_lat_deg = lat / DEG - thermal_trough_latitude(pos, continentality);
    // Overturning weakens as pressure^-0.41, of which the speed scale below
    // already carries 0.15.
    let overturning = climate_contrast(params.atm_pressure);
    let hadley_m = -thermal_lat_deg / max(hadley, 1.0)
        * exp(-pow(abs(thermal_lat_deg) / max(hadley * 0.72, 1.0), 2.0)) * 0.62
        * overturning;
    let ferrel_center = (hadley + polar) * 0.5;
    let ferrel_m = smooth_step(ferrel_center - 15.0 * scale, ferrel_center, lat_deg)
                   * (1.0 - smooth_step(ferrel_center, ferrel_center + 15.0 * scale, lat_deg)) * 0.25;
    var wind_n = hadley_m + ferrel_m * sign(thermal_lat_deg + 0.0001);

    // === Longitude variation (gentle speed noise, boundary wobble handles ring-breaking) ===
    let lon_var = snoise(tilted_pos * 2.0 + noise_seed_offset(params.seed, 16u));
    let lon_var2 = snoise(tilted_pos + noise_seed_offset(params.seed, 17u));
    wind_e += lon_var * 0.10;
    wind_n += lon_var2 * 0.08;

    // Mountain speed boost: wind accelerates near high terrain (venturi/gap wind)
    let mountain_speed = 1.0 + smooth_step(0.08, 0.20, elevation) * 0.3;

    // Pressure-dependent speed scaling
    let p = max(params.atm_pressure, 0.05);
    let speed_scale = pow(1.0 / p, 0.15) * mountain_speed;

    // Fine eddies deform transported cloud water, rather than modulating its
    // opacity afterwards. Preserve their speed variation within the CFL bound.
    let polar_fade = smooth_step(0.0025, 0.15, zonal_length);
    let base_wind = (east * wind_e + north * wind_n) * speed_scale * polar_fade;
    let base_speed = length(base_wind);
    let curl = stream_curl(pos, east, north);
    let steering = bounded_stream_steering(curl);
    // Synoptic eddies continue across weak zonal flow, where tying their speed
    // to base_speed alone left long, stationary cloud bands.
    let eddy_speed = max(base_speed, 0.25) * polar_fade;
    let combined_wind = base_wind + steering * eddy_speed * 0.50 * overturning;
    let wind_3d = combined_wind / max(length(combined_wind), 1.0);

    let base = idx * 3u;
    dst[base] = wind_3d.x;
    dst[base + 1u] = wind_3d.y;
    dst[base + 2u] = wind_3d.z;
    textureStore(output_tex, vec2<i32>(i32(idx % params.resolution), i32((idx / params.resolution) % params.resolution)), i32(params.face), vec4<f32>(wind_3d, continentality));
}

// === Main dispatch ===

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let res = params.resolution;
    if (id.x >= res || id.y >= res) { return; }

    let uv = vec2<f32>(
        f32(id.x) / f32(res - 1u),
        f32(id.y) / f32(res - 1u)
    );
    let pos = cube_to_sphere(params.face, uv);
    let face_offset = params.face * res * res;
    let idx = face_offset + id.y * res + id.x;

    switch (params.mode) {
        case 0u: { init_continentality(pos, idx); }
        case 1u: { smooth_continentality(pos, idx); }
        case 2u: { compute_pressure(pos, idx); }
        case 3u: { compute_wind(pos, idx); }
        default: {}
    }
}
