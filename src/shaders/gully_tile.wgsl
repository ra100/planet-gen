// Adds gullies (gullies.wgsl) to a square of an export's terrain. The last
// square of a row can reach past the face; nobody reads those points.

struct GullyParams {
    face: u32,
    offset_x: u32,
    offset_y: u32,
    last_point: u32, // index of the last grid point along the face
    seed: u32,
    gullies: f32,    // depth of the gullies, 1 = Earth-like
    sea_level: f32,
}

const TILE_POINTS: u32 = 512u;

@group(0) @binding(0) var<storage, read_write> heights: array<f32>;
// Green: the finished terrain at the preview's resolution.
@group(0) @binding(1) var coarse: texture_2d_array<f32>;
@group(0) @binding(2) var<uniform> tile: GullyParams;

@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    let point = vec2<f32>(id.xy + vec2<u32>(tile.offset_x, tile.offset_y));
    let dir = cube_to_sphere(tile.face, point / f32(tile.last_point));
    let index = id.y * TILE_POINTS + id.x;
    heights[index] += gullies(
        coarse, dir, heights[index], 1.5707963 / f32(tile.last_point), tile.gullies, tile.sea_level, tile.seed);
}
