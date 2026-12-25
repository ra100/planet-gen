// Ridges and gullies finer than the preview's terrain, running down the slopes
// that rivers and erosion left. Preview tiles and exports add the same ones.
// Includes noise.wgsl and cube_sphere.wgsl (concatenated at load time).

// Spacing of the widest gullies in radians, about 40 km on Earth. The coarse
// terrain holds all that is wider.
const WIDEST_GULLY: f32 = 0.006;
const GULLY_SIZES: u32 = 6u;
// Depth of a gully over its spacing and the slope it runs down, for slopes of
// this height per radian. Gentle hills have deeper ones than their slope alone
// would give.
const GULLY_DEPTH: f32 = 0.2;
const GULLY_SLOPE: f32 = 60.0;
// Share of that depth from one size to the next finer one.
const GULLY_GAIN: f32 = 0.9;

// Cube face in a direction (z) and the place on it, from -1 to 1 (xy).
fn face_place(dir: vec3<f32>) -> vec3<f32> {
    let a = abs(dir);
    if (a.x >= a.y && a.x >= a.z) {
        if (dir.x > 0.0) { return vec3<f32>(vec2<f32>(-dir.z, -dir.y) / a.x, 0.0); }
        return vec3<f32>(vec2<f32>(dir.z, -dir.y) / a.x, 1.0);
    }
    if (a.y >= a.z) {
        if (dir.y > 0.0) { return vec3<f32>(vec2<f32>(dir.x, dir.z) / a.y, 2.0); }
        return vec3<f32>(vec2<f32>(dir.x, -dir.z) / a.y, 3.0);
    }
    if (dir.z > 0.0) { return vec3<f32>(vec2<f32>(dir.x, -dir.y) / a.z, 4.0); }
    return vec3<f32>(vec2<f32>(-dir.x, -dir.y) / a.z, 5.0);
}

// Height of the coarse terrain in a direction of any length. Faces share their
// edge points, so there is no seam between them.
fn coarse_height(shaped: texture_2d_array<f32>, dir: vec3<f32>) -> f32 {
    let place = face_place(dir);
    let last = vec2<i32>(textureDimensions(shaped)) - 1;
    let point = clamp((place.xy + 1.0) * 0.5, vec2<f32>(0.0), vec2<f32>(1.0)) * vec2<f32>(last);
    let base = min(vec2<i32>(point), last - 1);
    let f = point - vec2<f32>(base);
    let face = i32(place.z);
    let above = mix(
        textureLoad(shaped, base, face, 0).g,
        textureLoad(shaped, base + vec2<i32>(1, 0), face, 0).g, f.x);
    let below = mix(
        textureLoad(shaped, base + vec2<i32>(0, 1), face, 0).g,
        textureLoad(shaped, base + vec2<i32>(1, 1), face, 0).g, f.x);
    return mix(above, below, f.y);
}

// Slope of the coarse terrain, as height per radian along the surface.
fn coarse_slope(shaped: texture_2d_array<f32>, dir: vec3<f32>, reach: f32) -> vec3<f32> {
    let up = select(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), abs(dir.y) < 0.8);
    let east = normalize(cross(up, dir));
    let north = cross(dir, east);
    var slope = vec3<f32>(0.0);
    for (var i = 0; i < 6; i++) {
        let angle = f32(i) * 1.0471976;
        let along = cos(angle) * east + sin(angle) * north;
        slope += along * coarse_height(shaped, dir + along * reach);
    }
    return slope / (3.0 * reach);
}

// Parallel waves across `side`, one per unit of length, that start afresh
// around every corner of the simplex lattice. Returns cosine and sine.
fn gully_waves(v: vec3<f32>, side: vec3<f32>) -> vec2<f32> {
    let C = vec2<f32>(1.0 / 6.0, 1.0 / 3.0);
    let cell = floor(v + dot(v, C.yyy));
    let x0 = v - cell + dot(cell, C.xxx);
    let g = step(x0.yzx, x0.xyz);
    let l = 1.0 - g;
    let i1 = min(g.xyz, l.zxy);
    let i2 = max(g.xyz, l.zxy);
    let x1 = x0 - i1 + C.xxx;
    let x2 = x0 - i2 + C.yyy;
    let x3 = x0 - 0.5;
    let i = mod289_3(cell);
    let hash = permute(permute(permute(
        i.z + vec4<f32>(0.0, i1.z, i2.z, 1.0))
      + i.y + vec4<f32>(0.0, i1.y, i2.y, 1.0))
      + i.x + vec4<f32>(0.0, i1.x, i2.x, 1.0));
    let near = max(vec4<f32>(0.6) - vec4<f32>(dot(x0, x0), dot(x1, x1), dot(x2, x2), dot(x3, x3)),
        vec4<f32>(0.0));
    let weight = near * near * near;
    let phase = 6.2831853 * (hash / 289.0
        + vec4<f32>(dot(x0, side), dot(x1, side), dot(x2, side), dot(x3, side)));
    let waves = vec2<f32>(dot(weight, cos(phase)), dot(weight, sin(phase)));
    // Even out the places where waves cancel each other.
    return waves / max(length(waves), 0.25 * dot(weight, vec4<f32>(1.0)));
}

// Height that gullies add to a point at `ground`, where `spacing` is the
// distance between points of the finished terrain in radians.
fn gullies(
    shaped: texture_2d_array<f32>,
    dir: vec3<f32>,
    ground: f32,
    spacing: f32,
    strength: f32,
    sea_level: f32,
    seed: u32,
) -> f32 {
    let above_sea = ground - sea_level;
    if (strength <= 0.0 || above_sea <= 0.0) { return 0.0; }
    var slope = coarse_slope(shaped, dir, 0.6 * WIDEST_GULLY);
    let hill = length(slope);
    var relief = GULLY_DEPTH * strength * hill * pow(GULLY_SLOPE / max(hill, 1.0e-6), 0.25);
    var size = WIDEST_GULLY;
    var height = 0.0;
    for (var i = 0u; i < GULLY_SIZES; i++) {
        let drawn = smoothstep(3.0, 6.0, size / spacing);
        if (drawn <= 0.0) { break; }
        let side = cross(dir, slope) / max(length(slope), 1.0e-6);
        let waves = gully_waves(dir / size + noise_seed_offset(seed, 40u + i), side);
        let depth = relief * drawn * size;
        // Narrow at the bottom, round on top.
        let shape = sqrt(0.5 + 0.5 * waves.x + 0.03);
        height += depth * (2.0 * shape - 1.27);
        // Finer gullies run down the sides of these.
        slope -= side * (depth * 6.2831853 / size * waves.y * 0.5 / shape);
        size *= 0.5;
        relief *= GULLY_GAIN;
    }
    // Shores stay where they are.
    let most = 0.5 * above_sea;
    return clamp(height, -most, most);
}
