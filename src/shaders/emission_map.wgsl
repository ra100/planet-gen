// Emission map for export: city lights, magma and lava at plate boundaries.
// City lights are grey: urban density, 0 = wilderness, 1 = dense city. Lava
// adds its own colour with the preview's brightness, which can exceed 1.
// Includes cube_sphere.wgsl, noise.wgsl, climate.wgsl and rocky.wgsl at load time.

struct EmissionMapParams {
    face: u32,
    resolution: u32,
    seed: u32,
    base_temp_c: f32,
    ocean_level: f32,
    night_lights: f32,   // development level (0-1)
    axial_tilt_rad: f32,
    tile_offset_x: u32,
    tile_offset_y: u32,
    full_resolution: u32,
    local_height: u32,
    lava_glow: f32,      // glow along plate boundaries (0-1)
    // Direction of the star from the planet: the magma ocean lies below it.
    star_direction: vec3<f32>,
    rocky_insolation: f32,
    rocky_regolith: f32,
    solid: f32,          // 0 under a giant's cloud deck
    _pad0: f32,
    _pad1: f32,
}

@group(0) @binding(0) var<storage, read> heightmap: array<f32>;
@group(0) @binding(1) var<storage, read_write> emission_out: array<vec4<f32>>;
@group(0) @binding(2) var<uniform> params: EmissionMapParams;

fn smooth_step(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = clamp((x - edge0) / (edge1 - edge0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

fn sample_height(gx: i32, gy: i32) -> f32 {
    let cx = clamp(gx - i32(params.tile_offset_x), 0, i32(params.resolution) - 1);
    let cy = clamp(gy - i32(params.tile_offset_y), 0, i32(params.local_height) - 1);
    return heightmap[u32(cy) * params.resolution + u32(cx)];
}

// Simplified temperature from latitude + altitude
fn compute_temp(sphere_pos: vec3<f32>, height: f32) -> f32 {
    return climate_temperature(sphere_pos, height, params.ocean_level, params.base_temp_c, params.axial_tilt_rad, 0.5);
}

// Height step across 0.012 radii, along the x and y axes of the planet as in
// the preview, from the slope along the face's own oblique axes.
fn boundary_slope(gx: i32, gy: i32, uv: vec2<f32>) -> f32 {
    let last = f32(params.full_resolution - 1u);
    let radius = max(1, i32(round(0.006 / 1.5707963 * last)));
    let du = f32(radius) / last;
    let across = cube_to_sphere(params.face, uv + vec2<f32>(du, 0.0))
        - cube_to_sphere(params.face, uv - vec2<f32>(du, 0.0));
    let down = cube_to_sphere(params.face, uv + vec2<f32>(0.0, du))
        - cube_to_sphere(params.face, uv - vec2<f32>(0.0, du));
    let rise = vec2<f32>(
        sample_height(gx + radius, gy) - sample_height(gx - radius, gy),
        sample_height(gx, gy + radius) - sample_height(gx, gy - radius));
    let aa = dot(across, across);
    let ab = dot(across, down);
    let bb = dot(down, down);
    let weights = vec2<f32>(bb * rise.x - ab * rise.y, aa * rise.y - ab * rise.x)
        / max(aa * bb - ab * ab, 1.0e-20);
    let gradient = across * weights.x + down * weights.y;
    return 0.012 * length(gradient.xy);
}

fn urban_density(id: vec2<u32>, sphere_pos: vec3<f32>, height: f32) -> f32 {
    let dev = params.night_lights;
    if (dev <= 0.0 || height <= params.ocean_level) { return 0.0; }

    let temp = compute_temp(sphere_pos, height);
    let land_h = (height - params.ocean_level) / max(1.0 - params.ocean_level, 0.01);

    // Habitability score
    var score = 0.0;
    score += smooth_step(8.0, 18.0, temp) * smooth_step(35.0, 22.0, temp) * 0.4;
    score += (1.0 - smooth_step(0.0, 0.25, land_h)) * 0.2;

    // Coastal proximity check
    let gx = i32(params.tile_offset_x + id.x);
    let gy = i32(params.tile_offset_y + id.y);
    let stp = i32(max(params.full_resolution / 100u, 3u));
    var ocean_near = 0.0;
    if (sample_height(gx + stp, gy) < params.ocean_level) { ocean_near += 1.0; }
    if (sample_height(gx - stp, gy) < params.ocean_level) { ocean_near += 1.0; }
    if (sample_height(gx, gy + stp) < params.ocean_level) { ocean_near += 1.0; }
    if (sample_height(gx, gy - stp) < params.ocean_level) { ocean_near += 1.0; }
    score += min(ocean_near / 2.0, 1.0) * 0.25;
    score *= smooth_step(3.0, 10.0, temp);

    // City pattern: dot + web network
    let dots = snoise(sphere_pos * 120.0) * 0.5 + 0.5;
    let dots2 = snoise(sphere_pos * 250.0 + vec3<f32>(7.3, 2.1, 5.9)) * 0.5 + 0.5;
    let web1 = 1.0 - abs(snoise(sphere_pos * 60.0 + vec3<f32>(3.1, 8.7, 1.3))) * 2.0;
    let web2 = 1.0 - abs(snoise(sphere_pos * 130.0 + vec3<f32>(11.3, 4.7, 7.1))) * 2.0;
    let webs = max(max(web1, 0.0), max(web2, 0.0));
    let city_pattern = max(dots * dots2 * 1.5, webs * 0.6);

    let dev_scaled = dev * dev * dev;
    let urban_raw = score * city_pattern;
    let threshold = (1.0 - dev_scaled) * 0.45;
    let urban = smooth_step(threshold, threshold + 0.04, urban_raw);
    return urban;
}

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let res = params.resolution;
    if (id.x >= res || id.y >= params.local_height) { return; }

    let full_res = params.full_resolution;
    let global_x = params.tile_offset_x + id.x;
    let global_y = params.tile_offset_y + id.y;
    let height = heightmap[id.y * res + id.x];

    let uv = vec2<f32>(
        f32(global_x) / f32(full_res - 1u),
        f32(global_y) / f32(full_res - 1u)
    );
    let sphere_pos = cube_to_sphere(params.face, uv);

    var emission = vec3<f32>(urban_density(id.xy, sphere_pos, height));
    if (params.rocky_regolith > 0.0) {
        let magma = rk_magma(sphere_pos, params.seed, params.rocky_insolation,
            dot(sphere_pos, params.star_direction), 1.0);
        emission += magma.glow * params.rocky_regolith * params.solid;
    }
    if (params.lava_glow > 0.0 && height >= params.ocean_level) {
        let slope = boundary_slope(i32(global_x), i32(global_y), uv);
        emission += rk_boundary_glow(sphere_pos, slope, params.lava_glow) * params.solid;
    }
    emission_out[id.y * res + id.x] = vec4<f32>(emission, 1.0);
}
