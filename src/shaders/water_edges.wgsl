// Where rivers and lakes meet the land. The river map (rivers.rs) is coarse,
// about 10 km per texel on Earth, so it holds no edges but quantities that
// change smoothly from texel to texel: the size of the nearest river, how near
// it is, and how much of the ground around lies under a lake. The edges are
// drawn here, as sharp as the picture. `lift` is how far the fine ground stands
// above the coarse terrain: humps narrow the water and hollows widen it.
// `pixel` is an angle in radians. `RiverMap::lake_at` does the same for lakes.

// Spacing of the points that rivers run between, in radians.
const RIVER_CELL: f32 = 0.003074;
// Largest squared distance to a river that the map holds, in cells.
const RIVER_REACH: f32 = 1.5;

// Catmull-Rom weights of the four texels around a place. They pass through the
// texels and keep a squared distance exact, so that narrow rivers have no gaps.
fn water_weights(f: vec2<f32>) -> array<vec2<f32>, 4> {
    return array<vec2<f32>, 4>(
        f * (-0.5 + f * (1.0 - 0.5 * f)),
        1.0 + f * f * (-2.5 + 1.5 * f),
        f * (0.5 + f * (2.0 - 1.5 * f)),
        f * f * (-0.5 + 0.5 * f),
    );
}

// Green banks and open water that a river puts on a place.
fn river_cover(river: vec2<f32>, lift: f32, pixel: f32) -> vec2<f32> {
    if (river.x <= 0.02) { return vec2<f32>(0.0); }
    let size = clamp((river.x - 0.2) / 0.8, 0.0, 1.0);
    let distance = sqrt(max((1.0 - river.y) * RIVER_REACH, 0.0));
    let bank = distance / (0.28 + 0.47 * size);
    // From afar a pixel is wider than most rivers and takes on a tint of them.
    let blur = clamp(pixel / RIVER_CELL, 0.04, 0.5);
    // The map holds no narrower rivers than this.
    let width = max(0.08 + 0.42 * size * size, 0.16 * smoothstep(0.4, 0.1, blur))
        * (1.0 - clamp(8.0 * lift, -0.4, 0.4));
    let water = clamp(((width + blur) * 0.5 - distance) / min(width, blur), 0.0, 1.0)
        * min(width / blur, 1.0);
    // Up close the water shows itself, and dark banks would blur its edge.
    let green = (0.45 + 0.55 * size) * mix(0.55, 1.0, smoothstep(0.1, 0.5, blur));
    return vec2<f32>(green * exp(-bank * bank), water);
}

// How much of a place a lake covers.
fn lake_cover(share: f32, lift: f32, pixel: f32) -> f32 {
    let shore = 0.4 + clamp(8.0 * lift, -0.25, 0.25);
    // The share changes by about 200 per radian across a shore.
    let half_width = clamp(100.0 * pixel, 0.02, 0.1);
    return smoothstep(shore - half_width, shore + half_width, share);
}
