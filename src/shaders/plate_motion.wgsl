// Shared by preview_cubemap.wgsl and emission_map.wgsl, which bind the plates as
// `plate_motion`. Needs noise.wgsl and rocky.wgsl.
//
// Plate motion for the Plates debug view and lava. Mirrors plates.wgsl, the
// terrain shader, so the overlay lines up with the generated terrain: same
// warp, same per-plate boundary bias, same Euler velocities, and the same
// plate history records (seeds and features) trailing the real plates.
struct PreviewPlate {
    center: vec3<f32>,
    plate_type: f32,
    omega: vec3<f32>, // Euler angular velocity; local velocity is cross(omega, pos)
    _pad: f32,        // seed_start | seed_count << 16 for multi-seed plates
}

struct PlateMotion {
    count: u32, // real plates; history records follow them
    seed: u32,
    warp_strength: f32,
    max_speed: f32, // largest |omega| across plates, for arrow normalization
    plates: array<PreviewPlate>,
}

fn plate_pcg_hash(input: u32) -> u32 {
    var h = input * 747796405u + 2891336453u;
    h = ((h >> ((h >> 28u) + 4u)) ^ h) * 277803737u;
    h = (h >> 22u) ^ h;
    return h;
}

fn plate_seed_offset(s: u32) -> vec3<f32> {
    return vec3<f32>(
        f32(plate_pcg_hash(s) & 0xFFFFu) / 655.35,
        f32(plate_pcg_hash(s + 1u) & 0xFFFFu) / 655.35,
        f32(plate_pcg_hash(s + 2u) & 0xFFFFu) / 655.35
    );
}

// Same domain warp as plates.wgsl warp_position.
fn plate_warp_position(pos: vec3<f32>) -> vec3<f32> {
    let seed = plate_motion.seed;
    let warp1 = vec3<f32>(
        snoise(pos * 1.2 + plate_seed_offset(seed + 5000u)),
        snoise(pos * 1.2 + plate_seed_offset(seed + 5001u)),
        snoise(pos * 1.2 + plate_seed_offset(seed + 5002u))
    ) * 0.20;
    let warp2 = vec3<f32>(
        snoise(pos * 3.0 + plate_seed_offset(seed + 5010u)),
        snoise(pos * 3.0 + plate_seed_offset(seed + 5011u)),
        snoise(pos * 3.0 + plate_seed_offset(seed + 5012u))
    ) * 0.10;
    let warp3 = vec3<f32>(
        snoise(pos * 7.0 + plate_seed_offset(seed + 5020u)),
        snoise(pos * 7.0 + plate_seed_offset(seed + 5021u)),
        snoise(pos * 7.0 + plate_seed_offset(seed + 5022u))
    ) * 0.04;
    return normalize(pos + (warp1 + warp2 + warp3) * plate_motion.warp_strength);
}

fn plate_has_history() -> bool {
    return arrayLength(&plate_motion.plates) > plate_motion.count;
}

fn plate_history_seed(index: u32) -> vec3<f32> {
    return plate_motion.plates[plate_motion.count + 1u + index].center;
}

// Nearest seed of a plate (its center when it has one seed), as plates.wgsl.
fn plate_anchor_of(pos: vec3<f32>, index: u32) -> vec3<f32> {
    let packed = bitcast<u32>(plate_motion.plates[index]._pad);
    if (packed == 0u) {
        return plate_motion.plates[index].center;
    }
    let start = packed & 0xffffu;
    let count = packed >> 16u;
    var anchor = plate_history_seed(start);
    var nearest = dot(pos, anchor);
    for (var k = 1u; k < count; k++) {
        let seed = plate_history_seed(start + k);
        let d = dot(pos, seed);
        if (d > nearest) {
            nearest = d;
            anchor = seed;
        }
    }
    return anchor;
}

struct PlatePair {
    a: u32,
    b: u32,
    gap: f32, // biased distance to the second-nearest plate minus the nearest
}

// Nearest and second-nearest plate, with plates.wgsl's plate_distance.
fn plate_nearest_pair(warped: vec3<f32>) -> PlatePair {
    var best = PlatePair(0u, 0u, 0.0);
    var d_a = 100.0;
    var d_b = 100.0;
    for (var i = 0u; i < plate_motion.count; i++) {
        let plate_offset = vec3<f32>(f32(i) * 17.3, f32(i) * 31.7, f32(i) * 43.1);
        let d = 1.0 - dot(warped, plate_anchor_of(warped, i))
            + snoise(warped * 2.0 + plate_offset) * 0.08
            + snoise(warped * 4.5 + plate_offset * 2.0) * 0.04;
        if (d < d_a) {
            d_b = d_a;
            best.b = best.a;
            d_a = d;
            best.a = i;
        } else if (d < d_b) {
            d_b = d;
            best.b = i;
        }
    }
    best.gap = d_b - d_a;
    return best;
}

// Boundary type at the warped position, identical to plates.wgsl
// classify_boundary: convergent (-1), transform (0), divergent (+1).
fn plate_boundary_type(pos: vec3<f32>, a: u32, b: u32) -> f32 {
    let rel_velocity = cross(plate_motion.plates[a].omega, pos) - cross(plate_motion.plates[b].omega, pos);
    let boundary_normal = normalize(plate_anchor_of(pos, b) - plate_anchor_of(pos, a));
    return -clamp(dot(rel_velocity, boundary_normal) * 5.0, -1.0, 1.0);
}

// Volcanoes over the plumes of the mantle; 0 without mantle flow.
fn plume_volcano_count() -> u32 {
    if (!plate_has_history()) { return 0u; }
    return bitcast<u32>(plate_motion.plates[plate_motion.count].center.z);
}

const LAVA_BRIGHTNESS: f32 = 8.0;

// ---- Lava ----

// How active volcanoes are at a point, 0 to 1. Rifts open along the edge
// itself; a sinking plate feeds a chain of volcanoes some 200 km inside the
// plate above it; plumes have volcanoes of their own. Without moving plates,
// lava floods a few broad provinces.
fn volcanic_activity(warped: vec3<f32>) -> f32 {
    if (plate_motion.count == 0u || plate_motion.max_speed <= 1.0e-6) {
        let offset = plate_seed_offset(plate_motion.seed + 7000u);
        return 0.8 * rk_ramp(0.25, 0.75, snoise(warped * 1.9 + offset));
    }
    let pair = plate_nearest_pair(warped);
    let stress = plate_boundary_type(warped, pair.a, pair.b);
    let rift = max(stress, 0.0) * exp(-pow(pair.gap / 0.014, 2.0));
    // Continents ride over the ocean floor, which has no volcanoes of its own.
    let overriding = select(0.0, 1.0, plate_motion.plates[pair.a].plate_type
        >= plate_motion.plates[pair.b].plate_type);
    let arc = max(-stress, 0.0) * overriding * exp(-pow((pair.gap - 0.045) / 0.020, 2.0));
    var activity = max(rift, 0.85 * arc);
    let head = plate_motion.plates[plate_motion.count].center;
    let base = plate_motion.count + 1u + bitcast<u32>(head.x) + 2u * bitcast<u32>(head.y);
    for (var v = 0u; v < plume_volcano_count(); v++) {
        let volcano = plate_motion.plates[base + v];
        let distance = 1.0 - dot(warped, volcano.center);
        // Only the youngest volcanoes of a chain still erupt.
        activity = max(activity, rk_ramp(0.6, 0.95, volcano.plate_type) * exp(-distance / 0.0008));
    }
    return activity;
}

// Glow of lava on land: fissures and flows within volcanic zones.
fn plate_lava(p: vec3<f32>, amount: f32) -> vec3<f32> {
    let warped = plate_warp_position(p);
    let activity = volcanic_activity(warped);
    if (activity <= 0.02) { return vec3<f32>(0.0); }
    let offset = plate_seed_offset(plate_motion.seed + 7010u);
    let broad = snoise(p * 9.0 + offset);
    let bend = vec3<f32>(broad, snoise(p * 14.0 + offset * 1.7), snoise(p * 14.0 + offset * 0.6));
    let fissures = rk_ramp(0.16, 0.0, abs(snoise(p * 26.0 + bend * 0.7 + offset)));
    let flows = rk_ramp(0.12, 0.0, abs(snoise(p * 64.0 + bend * 1.2 + offset * 1.3)));
    let field = activity * rk_ramp(-0.45, 0.35, broad + 0.6 * (amount - 0.5));
    let heat = clamp(field * max(fissures, 0.75 * flows * fissures + 0.45 * flows * activity), 0.0, 1.0);
    return rk_glow(mix(950.0, 1650.0, heat)) * heat * amount * LAVA_BRIGHTNESS;
}
