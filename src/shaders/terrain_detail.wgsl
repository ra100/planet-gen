// Finishes a fine terrain tile: adds the valleys and erosion that shaped the
// whole planet's coarse terrain, then gullies (gullies.wgsl), and packs the heights as 16-bit floats.
// Tile points are grid points of the face, so neighbouring tiles and faces
// share their edges exactly.

struct TileParams {
    face: u32,
    offset_x: u32,
    offset_y: u32,
    last_point: u32, // index of the last grid point along the face
    seed: u32,
    gullies: f32,    // depth of the gullies, 1 = Earth-like
    sea_level: f32,
}

const TILE_POINTS: u32 = 256u;

@group(0) @binding(0) var<storage, read> heights: array<f32>;
// Red: shaped minus unshaped coarse terrain. Green: the shaped terrain. One
// layer per face, edge to edge.
@group(0) @binding(1) var carving: texture_2d_array<f32>;
@group(0) @binding(2) var<uniform> tile: TileParams;
@group(0) @binding(3) var<storage, read_write> packed_heights: array<u32>;

// Catmull-Rom passes through the coarse points, so an edge gets the same
// values from both of its faces.
fn catmull_rom(f: f32) -> vec4<f32> {
    let f2 = f * f;
    let f3 = f2 * f;
    return 0.5 * vec4<f32>(
        -f3 + 2.0 * f2 - f,
        3.0 * f3 - 5.0 * f2 + 2.0,
        -3.0 * f3 + 4.0 * f2 + f,
        f3 - f2,
    );
}

// What shaped the terrain at a point, and the lowest shaped terrain around it.
fn carved(point: vec2<u32>) -> vec2<f32> {
    let last = vec2<i32>(textureDimensions(carving)) - 1;
    let place = vec2<f32>(point) / f32(tile.last_point) * vec2<f32>(last);
    let base = min(vec2<i32>(place), last - 1);
    let wx = catmull_rom(place.x - f32(base.x));
    let wy = catmull_rom(place.y - f32(base.y));
    var sum = 0.0;
    var lowest = 1.0e9;
    for (var j = 0; j < 4; j++) {
        for (var i = 0; i < 4; i++) {
            let texel = clamp(base + vec2<i32>(i, j) - 1, vec2<i32>(0), last);
            let coarse = textureLoad(carving, texel, tile.face, 0).rg;
            sum += wx[i] * wy[j] * coarse.r;
            lowest = min(lowest, coarse.g);
        }
    }
    return vec2<f32>(sum, lowest);
}

fn height_at(x: u32, y: u32) -> f32 {
    let point = vec2<u32>(tile.offset_x + x, tile.offset_y + y);
    let dir = cube_to_sphere(tile.face, vec2<f32>(point) / f32(tile.last_point));
    let spacing = 1.5707963 / f32(tile.last_point);
    let shaping = carved(point);
    var ground = heights[y * TILE_POINTS + x] + shaping.x;
    // Fine relief opens no pools of sea in the middle of the land.
    if (shaping.y > tile.sea_level) {
        // `LEAST_LAND` in terrain_detail.rs keeps this apart from the sea in 16 bits.
        ground = max(ground, mix(tile.sea_level, shaping.y, 0.5));
    }
    return ground + gullies(carving, dir, ground, spacing, tile.gullies, tile.sea_level, tile.seed);
}

@compute @workgroup_size(8, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let x = id.x * 2u;
    packed_heights[id.y * TILE_POINTS / 2u + id.x] =
        pack2x16float(vec2<f32>(height_at(x, id.y), height_at(x + 1u, id.y)));
}
