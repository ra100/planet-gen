// Cloud synthesis: Earth-like cloud structure on top of the weather solver.
// Concatenate after noise.wgsl, climate.wgsl and cloud_density.wgsl. Each stage
// declares `var<uniform> cloud_synthesis: CloudSynthesisData` at its own
// binding, next to the shared weather textures.
//
// The solver resolves condensate on a coarse grid and has no weather systems,
// so on its own every region shows the same wind-streaked texture. Synthesis
// rebuilds each column's cloud from three scales:
//
//  1. Synoptic systems (`cloud_synthesis.systems`, built by
//     `cloud_synthesis.rs`): extratropical cyclones as an open frontal wave
//     (cold-front band, warm-front shield, warm and cold sectors) wound up by
//     their own circulation into a comma and, when occluded, a spiral with a
//     dry slot; tropical cyclones with eye, dense overcast and rainbands.
//  2. Climatological regimes from the circulation belts, surface and
//     temperature: ITCZ convective clusters, trade cumulus, west-coast
//     stratocumulus decks, storm-track open cells and stratiform, polar
//     stratus, dry subtropical land, jet-stream cirrus. The solver's own
//     condensate modulates coverage regionally and adds its convective storms
//     and ice.
//  3. Mesoscale morphology: fBm in three bands (synoptic, mesoscale, fine;
//     fractal edges with the area-perimeter dimension of real clouds),
//     sheared zonally, domain-warped and advected through a steady flow of
//     the systems' circulation and the storm-track jets (cs_advect), blended
//     with open-cell rings, cumulus "flowers" and convective systems; closed
//     cells shade decks with soft lanes. Rotation sets the zonal banding and
//     jet width, wind strength the jets' shear and the cumulus streets.
//
// Coverage is a two-level probability remap: the macro field is thresholded
// at the quantile of cover / fill (where decks, cells and clusters are), the
// fine band at the quantile of the fill (how solid each is), and structure
// finer than the pixel turns into edge softness or brightness instead of
// aliasing. The expected cloud fraction therefore does not depend on
// resolution: a 2K and an 8K map agree once averaged, the 8K one resolving
// cells, clusters and filaments the 2K one shows as gray.
//
// Output is the column's low, deep and high mass in solver units: physical
// optical depth is mapped back through the preview/bridge curve
// (tau = 36 (d - 0.05) t^0.6), so every existing consumer of the masses and
// of `cloud_density.exr` renders the synthesized cloud unchanged. Its layer
// heights come out in the solver's geometry layout, so `cloud_height.exr`
// and the preview's cloud volume follow the synthesized clouds too.

const CS_MAX_SYSTEMS: u32 = 60u;
const CS_OCTAVES: i32 = 11;
// Largest fBm feature, km; each octave halves it, down to ~2.3 km.
const CS_LARGEST_KM: f32 = 2400.0;
// First octaves of the mesoscale (150-37 km) and fine (19-2.3 km) bands.
const CS_MID_OCTAVE: i32 = 4;
const CS_FINE_OCTAVE: i32 = 7;
// fBm gain for the cloud boundary's area-perimeter dimension D ~ 1.35
// (Lovejoy 1982), i.e. Hurst exponent 0.65: gain 2^-0.65. The largest octave
// is damped (regimes and systems own that scale); 1200-300 km stay full.
const CS_GAIN: f32 = 0.64;
// Standard deviation of one `snoise` octave (measured over 400k samples).
const CS_SIMPLEX_SIGMA: f32 = 0.373;
// Mean and standard deviation of the cs_blobs fields below on a sphere slice
// of unit cells (measured offline, ragged = 0).
const CS_MCS_STATS: vec2<f32> = vec2<f32>(0.117, 0.226);
const CS_FLOWER_STATS: vec2<f32> = vec2<f32>(0.149, 0.260);
// The same for the open-cell rings (cs_synthesize), with the fine-band fray
// and ring clumps as unit Gaussians.
const CS_OPEN_STATS: vec2<f32> = vec2<f32>(0.345, 0.319);
// Meridional compression of the noise domain by the zonal jets.
const CS_ZONAL_STRETCH: f32 = 2.2;
const CS_CIRRUS_STRETCH: f32 = 6.0;
// Log optical depth per unit of the fine band within resolved clouds.
const CS_DOME_GAIN: f32 = 0.8;
// Footprint, km, of the cloud whose layer mix sets the exported base and
// thickness: the systems' mix, not the fine band's holes. 40 or 60 km
// changed the 16K jumps by under 10 %.
const CS_HEIGHT_FOOTPRINT_KM: f32 = 25.0;
// Share of the pixel's own low and deep mass in that mix.
const CS_HEIGHT_PIXEL_SHARE: f32 = 0.1;
// Pixels a fine-band octave must resolve at before it cuts individual clouds,
// holes and ragged edges in a magnified texture (cs_magnified).
const CS_MAGNIFIED_HOLE_FOOTPRINT: f32 = 2.0;

// Set by the export entry points: the exported maps are textures that Blender
// magnifies, so a cloud or hole thresholded at one or two pixels turns into a
// smooth blob, and fields of them into noise. Magnified, clouds are cut only
// from octaves resolved at two pixels (finer ones still vary brightness), and
// nearly full decks stay whole from a lower fill. The preview draws its
// pixels as they are and keeps the finest cut.
var<private> cs_magnified: bool = false;

struct CloudSystem {
    center: vec4<f32>,
    frame: vec4<f32>,
    shape: vec4<f32>,
    extra: vec4<f32>,
}

struct CloudSynthesisData {
    control: vec4<f32>,
    climate: vec4<f32>,
    // Dense-air share, and the share of it that superrotates.
    air: vec4<f32>,
    systems: array<CloudSystem, 60>,
}

fn cs_strength() -> f32 {
    return clamp(cloud_synthesis.control.x, 0.0, 1.0);
}

// Wind strength (Clouds > Wind strength; 0 with wind transport off): scales
// the jets' shear and the cumulus streets.
fn cs_wind() -> f32 {
    return clamp(cloud_synthesis.control.w, 0.0, 4.0);
}

// Zonal banding relative to Earth. The jets' meridional scale (the Rhines
// scale, sqrt(U / beta) with beta ~ Omega / R) shrinks as rotation speeds up:
// fast rotators draw cloud into narrow zonal bands, slow ones into broad,
// rounder patterns.
fn cs_banding() -> f32 {
    // Heavy air narrows the jets the way a faster rotation does.
    let rotation = max(cloud_synthesis.climate.w, 0.0);
    return clamp(sqrt(rotation) / climate_cell_scale(rotation, uniforms.atm_pressure), 0.5, 2.0);
}

// Share of the dense-air regime (dense_air in cloud_synthesis.rs): 0 on Earth.
fn cs_dense() -> f32 {
    return clamp(cloud_synthesis.air.x, 0.0, 1.0);
}

// A domain stretch scaled by the rotation's banding (1 stays isotropic).
fn cs_band_stretch(earth: f32) -> f32 {
    // Superrotating dense air combs its decks into long streaks.
    return 1.0 + (earth - 1.0) * cs_banding() * (1.0 + 0.9 * cs_dense());
}

// Logistic approximation of the standard normal CDF and its exact inverse.
fn cs_logistic(x: f32) -> f32 {
    return 1.0 / (1.0 + exp(-1.702 * clamp(x, -30.0, 30.0)));
}

fn cs_probit(p: f32) -> f32 {
    let q = clamp(p, 1.0e-4, 1.0 - 1.0e-4);
    return log(q / (1.0 - q)) / 1.702;
}

// Circulation pole, matching `climate_latitude` and the wind field.
fn cs_pole() -> vec3<f32> {
    return vec3<f32>(0.0, cos(uniforms.axial_tilt_rad), sin(uniforms.axial_tilt_rad));
}

fn cs_rotate(v: vec3<f32>, axis: vec3<f32>, angle: f32) -> vec3<f32> {
    let c = cos(angle);
    let s = sin(angle);
    return v * c + cross(axis, v) * s + axis * dot(axis, v) * (1.0 - c);
}

fn cs_pcg3d(input: vec3<u32>) -> vec3<u32> {
    var v = input * 1664525u + 1013904223u;
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    v ^= v >> vec3<u32>(16u);
    v.x += v.y * v.z;
    v.y += v.z * v.x;
    v.z += v.x * v.y;
    return v;
}

// Worley F1, F2 and a random value (0-1) owned by the nearest feature point.
fn cs_worley(p: vec3<f32>, seed: u32) -> vec3<f32> {
    let cell = floor(p);
    let local = p - cell;
    let base = vec3<i32>(cell);
    var f1 = 9.0;
    var f2 = 9.0;
    var id = 0.0;
    for (var z = -1; z <= 1; z++) {
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                let offset = vec3<i32>(x, y, z);
                let h = cs_pcg3d(bitcast<vec3<u32>>(base + offset)
                    ^ vec3<u32>(seed, seed * 3u + 1u, seed * 7u + 2u));
                let jitter = vec3<f32>(h & vec3<u32>(0xffffu)) / 65535.0;
                let d = vec3<f32>(offset) + jitter - local;
                let distance_sq = dot(d, d);
                if (distance_sq < f1) {
                    f2 = f1;
                    f1 = distance_sq;
                    id = f32(h.x >> 16u) / 65535.0;
                } else if (distance_sq < f2) {
                    f2 = distance_sq;
                }
            }
        }
    }
    return vec3<f32>(sqrt(f1), sqrt(f2), id);
}

// Union of random elliptical blobs, one per firing cell (probability
// `firing`), radius `radius.x`-`radius.y` cells, soft inner core `inner`.
// Every neighbour cell contributes, so a blob reaching past its own Voronoi
// cell is never cut along the boundary. Blobs two cells away are never
// evaluated, so each one fades out before one cell from its centre;
// otherwise elongated or swollen blobs would be cut along the lattice planes.
// `ragged` > 0 swells a blob and < 0 shrinks it. It must follow the noise the
// blob is added to: with the opposite sign, blobs eroded exactly where the
// noise rose around them and read as rings (the "soap bubbles"). Callers use
// mostly the fine band, which frays the edges without doubling the bands
// the macro shape already has.
fn cs_blobs(p: vec3<f32>, seed: u32, firing: f32, radius: vec2<f32>, inner: f32, ragged: f32) -> f32 {
    let cell = floor(p);
    let local = p - cell;
    let base = vec3<i32>(cell);
    var clear = 1.0;
    for (var z = -1; z <= 1; z++) {
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                let offset = vec3<i32>(x, y, z);
                let h = cs_pcg3d(bitcast<vec3<u32>>(base + offset)
                    ^ vec3<u32>(seed, seed * 3u + 1u, seed * 7u + 2u));
                let id = f32(h.x >> 16u) / 65535.0;
                if (id >= firing) { continue; }
                let jitter = vec3<f32>(h & vec3<u32>(0xffffu)) / 65535.0;
                let shape = f32(h.y >> 16u) / 65535.0;
                let d = vec3<f32>(offset) + jitter - local;
                // Elongate along a random axis, up to 1.8:1.
                let axis = normalize(vec3<f32>(h.zxy >> vec3<u32>(16u)) / 32767.5 - 1.0 + vec3<f32>(1.0e-3));
                let along = dot(d, axis);
                let stretched = d + axis * along * (1.0 / (1.0 + 0.8 * shape) - 1.0);
                let r = mix(radius.x, radius.y, fract(id * 7.31 + shape));
                let distance = length(stretched) * max(1.0 - ragged, 0.6);
                let reach = 1.0 - smooth_step(0.8, 1.0, length(d));
                // Probabilistic union: overlapping blobs merge without creases.
                clear *= 1.0 - reach * (1.0 - smooth_step(r * inner, r, distance));
            }
        }
    }
    return 1.0 - clear;
}

// Share of a noise octave with lattice spacing `size` (domain units) the
// pixel resolves; simplex features are about half the spacing. Unresolved
// octaves fall back to their mean and become edge softness instead.
fn cs_resolved(footprint: f32, size: f32) -> f32 {
    return 1.0 - smooth_step(0.15, 0.5, footprint / size);
}

// The same for Worley cells of spacing `size`, whose walls are far thinner.
fn cs_cells_resolved(footprint: f32, size: f32) -> f32 {
    return 1.0 - smooth_step(0.06, 0.2, footprint / size);
}

// Bends a cell lattice (domain in cell units) so walls curve and wander
// instead of running straight between feature points; `footprint` is the
// pixel in cell units, and the finer octave fades once it is unresolved.
fn cs_cell_warp(q: vec3<f32>, seed: u32, footprint: f32) -> vec3<f32> {
    let a = q * 0.6;
    var warp = vec3<f32>(
        snoise(a + noise_seed_offset(seed, 90u)),
        snoise(a + noise_seed_offset(seed, 91u)),
        snoise(a + noise_seed_offset(seed, 92u)),
    ) * (0.3 / CS_SIMPLEX_SIGMA * 0.5);
    let fine = cs_resolved(footprint, 0.45);
    if (fine > 0.0) {
        let b = q * 2.2;
        warp += vec3<f32>(
            snoise(b + noise_seed_offset(seed, 93u)),
            snoise(b + noise_seed_offset(seed, 94u)),
            snoise(b + noise_seed_offset(seed, 95u)),
        ) * (fine * 0.12 / CS_SIMPLEX_SIGMA * 0.5);
    }
    return q + warp;
}

// Compresses the domain along the circulation pole so features elongate
// east-west, most at mid latitudes and not at all at the poles. The added
// offset w(y) has slope (1 - y^2)(0.3 + 2 y^2), y = sin(latitude), which
// vanishes at the poles and keeps the map seamless there.
fn cs_zonal_stretch(q: vec3<f32>, pole: vec3<f32>, stretch: f32) -> vec3<f32> {
    // Largest meridional compression: see cs_stretch_footprint.
    let y = clamp(dot(q, pole), -1.0, 1.0);
    let y2 = y * y;
    let w = y * (0.3 + y2 * (0.56666667 - 0.4 * y2));
    return q + pole * ((stretch - 1.0) * w);
}

// Compresses the domain along a tangent `axis`, drawing features out along
// it by `stretch`. Near the column, dot(q, axis) is the local distance along
// the axis, so a slowly turning axis bends the pattern without tearing it.
fn cs_street(q: vec3<f32>, axis: vec3<f32>, stretch: f32) -> vec3<f32> {
    return q + axis * dot(q, axis) * (1.0 / stretch - 1.0);
}

// Pixel footprint in a stretched domain: the compression peaks at
// 1 + 0.661 (stretch - 1), where (1 - y^2)(0.3 + 2 y^2) is largest.
fn cs_stretch_footprint(footprint: f32, stretch: f32) -> f32 {
    return footprint * (1.0 + 0.661 * (stretch - 1.0));
}

// ---------------------------------------------------------------------------
// Synoptic systems

struct CsTemplate {
    // Influence of the system at this point (0-1).
    env: f32,
    // Cloud fraction the system sets here.
    cover: f32,
    // In-cloud optical depth relative to a 14 tau stratiform deck.
    thick: f32,
    // Share of the liquid column in the deep family.
    deep: f32,
    // Upper cloud fraction (warm conveyor outflow, eyewall outflow).
    cirrus: f32,
    // Morphology weights: stratiform, closed cells, open cells, cumulus.
    strat: f32,
    closed: f32,
    open: f32,
    cu: f32,
    // How strongly the system's own structure (shield, fronts, sectors, dry
    // slot) sets the cloud here; elsewhere the background regime holds.
    feature: f32,
    // Extra edge softness over the systems' default (standard deviations).
    soft: f32,
    // Tropical cyclone weight: there the storm draws its own synoptic
    // structure and the noise turns with the vortex, not the zonal jets.
    vortex: f32,
    // Eye: the column's cloud is replaced by broken low cloud from the fine
    // band, so an eye is clear wherever it is, not only where the noise
    // happens to be low.
    clear: f32,
}

fn cs_empty_template() -> CsTemplate {
    return CsTemplate(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
}

// Angular reach of a system, radians: everything it does fades to zero
// before this distance (see cs_synoptic), so nothing jumps where its
// evaluation stops.
fn cs_reach(radius: f32) -> f32 {
    return min(radius * 4.6, 1.5);
}

// Local coordinates of `q` in a system's frame (x east, y poleward, system
// radius 1) and, in z, the taper that fades everything the system does to
// zero at its reach (0 outside it).
fn cs_local(q: vec3<f32>, system: CloudSystem) -> vec3<f32> {
    let center = system.center.xyz;
    let radius = max(system.center.w, 1.0e-4);
    let cos_distance = dot(q, center);
    let reach = cs_reach(radius);
    if (cos_distance < cos(reach)) { return vec3<f32>(0.0); }
    let taper = 1.0 - smooth_step(0.75, 1.0, acos(clamp(cos_distance, -1.0, 1.0)) / reach);
    let east = system.frame.xyz;
    let north = cross(center, east);
    let tangent = q - center * cos_distance;
    return vec3<f32>(dot(tangent, east) / radius, dot(tangent, north) * system.shape.z / radius, taper);
}

// System kinds (cloud_synthesis.rs): 0 extratropical low, 1 tropical
// cyclone, 2 ridge, 3 polar low, which is drawn as a small occluded low.
fn cs_is_tropical(system: CloudSystem) -> bool {
    return abs(system.frame.w - 1.0) < 0.5;
}

fn cs_is_anticyclone(system: CloudSystem) -> bool {
    return abs(system.frame.w - 2.0) < 0.5;
}

// Extratropical cyclone frame: tilted with its fronts, east-west aspect.
fn cs_extratropical_frame(local: vec2<f32>, system: CloudSystem) -> vec2<f32> {
    let ct = cos(system.extra.w);
    let st = sin(system.extra.w);
    return vec2<f32>((ct * local.x + st * local.y) / system.extra.z, -st * local.x + ct * local.y);
}

// A system's circulation at a local point, before the taper: x the wind-up
// of its own cloud (radians, cyclonic in the local frame; the noise takes
// 0.45 of it in cs_advect, the template all of it), y the broad circulation
// that bends the surrounding field.
fn cs_circulation(local: vec2<f32>, system: CloudSystem) -> vec2<f32> {
    let intensity = system.shape.y;
    if (cs_is_anticyclone(system)) {
        let r2 = dot(local, local * vec2<f32>(1.0 / (system.extra.z * system.extra.z), 1.0));
        return vec2<f32>(0.0, -0.9 * intensity * exp(-r2 / (1.1 * 1.1)));
    }
    if (cs_is_tropical(system)) {
        let r2 = dot(local, local);
        return vec2<f32>(3.2 * intensity * exp(-r2 / (0.5 * 0.5)), 0.8 * intensity * exp(-r2 / (1.2 * 1.2)));
    }
    let q = cs_extratropical_frame(local, system);
    let r2 = dot(q, q);
    let stage = system.shape.x;
    return vec2<f32>(
        (0.3 + 1.6 * stage) * (0.6 + 0.4 * intensity) * exp(-r2 / (1.0 * 1.0)),
        0.6 * intensity * exp(-r2 / (1.5 * 1.5)),
    );
}

// Extratropical cyclone in local coordinates (x east, y poleward, radius 1).
// An open frontal wave is wound up by the cyclone's own circulation: the
// twirl grows with life-cycle stage, so young waves keep a straight cold
// front and broad warm-front shield, mature lows curl the shield into a
// broad comma head with a dry slot, and occluded lows wrap it about once
// around the centre, trailing a long cold front. Real lows are not wound
// tighter than that: more wind-up reads as a whirlpool of thin arms.
fn cs_extratropical(local: vec2<f32>, system: CloudSystem) -> CsTemplate {
    let stage = system.shape.x;
    let intensity = system.shape.y;
    let front_length = system.extra.x;
    let curvature = system.extra.y;
    let q = cs_extratropical_frame(local, system);
    let r = length(q);
    var tpl = cs_empty_template();
    // Un-wind: the open-wave pattern that the circulation carried here.
    let twirl = cs_circulation(local, system).x;
    let c = cos(twirl);
    let s = sin(twirl);
    let w = vec2<f32>(c * q.x + s * q.y, -s * q.x + c * q.y);

    // Cold front: from just east of the low, equatorward, bowing east and
    // bending west along its tail, with a gentle frontal wave.
    let y = -w.y;
    let phase = system.shape.w * 6.2831853;
    let front_x = 0.06 - 0.32 * y - curvature * y * y
        + 0.09 * sin(2.3 * y + phase) * smooth_step(0.3, 1.2, y);
    let ahead = w.x - front_x;
    let along = smooth_step(-0.35, 0.0, y) * (1.0 - smooth_step(front_length * 0.65, front_length, y));
    // The band widens toward the low, where the warm conveyor belt rises; its
    // rear (cold) edge is steeper than its leading edge. The rear cover ramps
    // over a third of the radius, so the noise decides where the cloud ends: a
    // narrow step cut every streak off along one ruled line.
    let band_width = (0.45 + 0.2 * (1.0 - stage)) * (1.0 + 0.6 * (1.0 - smooth_step(0.0, 1.2, y)))
        * (0.85 + 0.3 * sin(1.7 * y + 2.0 * phase));
    let band = smooth_step(-0.24, 0.10, ahead) * (1.0 - smooth_step(band_width * 0.55, band_width, ahead)) * along;
    // Warm front east of the low; its cloud shield lies poleward of it.
    let poleward = w.y - (0.12 * w.x - 0.03);
    let shield = smooth_step(-0.10, 0.06, poleward) * (1.0 - smooth_step(0.9, 1.6, poleward))
        * smooth_step(-1.05, -0.45, w.x) * (1.0 - smooth_step(1.25, 2.2, w.x));
    // Warm sector: ahead of the cold front, equatorward of the warm front.
    // Both sectors abut the band, so the system's weight has no seam there.
    let warm = smooth_step(0.0, 0.2, ahead) * (1.0 - smooth_step(-0.12, 0.04, poleward))
        * (1.0 - smooth_step(1.1, 1.9, w.x)) * along;
    // Cold sector: behind the cold front, outside the shield. Near the low
    // it is the descending dry intrusion that the wind-up curls into a slot.
    let cold = (1.0 - smooth_step(-0.24, 0.10, ahead)) * (1.0 - shield)
        * smooth_step(-0.6, -0.1, y);
    let dry = cold * (1.0 - smooth_step(0.3, 1.0, r)) * (0.35 + 0.65 * stage);

    // The trailing front is shallow and broken: rope clouds and separate
    // convective cells, not a deck. `trail` is 0 at the low, 1 at its end.
    let trail = smooth_step(0.5, 1.0 + 0.45 * front_length, y) * (1.0 - shield);
    let frontal = max(shield, band * (1.0 - 0.25 * trail));
    // The system's weight already fades with its features, so the frontal
    // cover itself is not scaled down again (that thinned bands to their core).
    tpl.cover = 0.5;
    tpl.cover = mix(tpl.cover, 0.62, warm);
    tpl.cover = mix(tpl.cover, 0.5, cold);
    tpl.cover = mix(tpl.cover, 0.02, dry);
    tpl.cover = mix(tpl.cover, mix(0.95, 0.72, trail), frontal);
    tpl.feature = clamp(max(max(frontal, dry), max(0.8 * warm, 0.75 * cold)), 0.0, 1.0);
    tpl.thick = 0.4 + 1.3 * shield + (1.3 - 0.4 * trail) * band + 0.1 * warm;
    // The air rises along a wide slope: only the tail's rear edge is sharp.
    tpl.soft = 0.12 * frontal + 0.15 * trail * band;
    tpl.deep = 0.7 * frontal;
    tpl.cirrus = 0.85 * shield * smooth_step(0.2, 0.8, poleward) + 0.35 * band;
    tpl.strat = frontal + 0.4 * warm * (1.0 - frontal);
    tpl.closed = 0.6 * warm * (1.0 - frontal);
    tpl.open = cold * (1.0 - dry) * (1.0 - frontal);
    tpl.cu = max(1.0 - tpl.strat - tpl.closed - tpl.open, 0.0);

    let core = 1.0 - smooth_step(1.35, 2.1, r);
    let tail = along * (1.0 - smooth_step(0.25, 0.7, abs(ahead + 0.05)));
    tpl.env = max(core, tail) * intensity;
    return tpl;
}

// Ridge between lows: subsiding air clears or flattens cloud into a thin
// stratocumulus sheet (its anticyclonic flow is in cs_circulation).
fn cs_anticyclone(local: vec2<f32>, system: CloudSystem) -> CsTemplate {
    let intensity = system.shape.y;
    var q = local;
    q.x /= system.extra.z;
    let r = length(q);
    var tpl = cs_empty_template();
    let core = 1.0 - smooth_step(0.2, 1.1, r);
    tpl.env = core * intensity;
    tpl.feature = 0.55;
    tpl.cover = 0.35;
    tpl.thick = 0.6;
    tpl.closed = 0.5;
    tpl.cu = 0.5;
    return tpl;
}

// Distance from a logarithmic spiral arm, in radians of the spiral
// coordinate s = theta + k ln r (constant along an arm that winds inward
// cyclonically), as a band profile of half-width `width`.
fn cs_spiral_arm(s: f32, offset: f32, width: f32) -> f32 {
    let d = s - offset;
    let wrapped = d - 6.2831853 * round(d / 6.2831853);
    return exp(-(wrapped * wrapped) / (width * width));
}

// Tropical cyclone in local coordinates (x east, y poleward, radius 1;
// cyclonic is counter-clockwise in both hemispheres). Intensity walks the
// Dvorak sequence of satellite patterns: weak storms are a curved band
// wrapped part-way round a centre that shear leaves exposed; stronger ones
// grow a central dense overcast (CDO) that the band spirals into; hurricanes
// open an eye in it, ragged and cloud-filled at first, then clear and round
// with a thick eyewall and a moat inside the rainbands. Rainbands are
// logarithmic spirals crossing circles at 10-25 degrees (k = cot of the
// angle), one principal band and shorter secondary and inner bands rather
// than a symmetric pinwheel. The eye floor keeps broken low stratocumulus,
// and the eyewall's cloud top climbs from it to the tropopause (the stadium),
// so the renderer shades and shadows its inner wall.
fn cs_tropical(local: vec2<f32>, system: CloudSystem) -> CsTemplate {
    let intensity = system.shape.y;
    let variant = system.shape.x;
    let phase = system.shape.w * 6.2831853;
    let eye_radius = max(system.extra.x, 0.005);
    let k = system.extra.y;
    // Strong storms only form and hold where shear is weak.
    let shear = system.extra.w * (1.0 - 0.85 * smooth_step(0.45, 0.85, intensity));
    let shear_dir = vec2<f32>(cos(system.extra.z), sin(system.extra.z));
    let organized = smooth_step(0.2, 0.65, intensity);
    let has_eye = smooth_step(0.5, 0.68, intensity);
    let eye_open = smooth_step(0.62, 0.85, intensity);
    let r = length(local);
    let theta = atan2(local.y, local.x);
    let s = theta + k * log(max(r, 1.0e-3));

    // CDO: the convective core, carried downshear of the low-level centre.
    // Its cover falls off over a wide margin, so the advected noise frays
    // the edge into the wound-up filaments of the outflow rather than a rim.
    let core = local - shear_dir * (0.25 * shear);
    let cdo_radius = mix(0.0, 0.36, organized) * (1.0 + 0.2 * shear) * (0.9 + 0.2 * variant);
    let overcast = (1.0 - smooth_step(0.55 * cdo_radius, 1.35 * cdo_radius + 1.0e-4, length(core)))
        * smooth_step(0.15, 0.4, intensity);

    // Rainbands: widths grow outward with the spiral (constant in s), each
    // arm fading in where it leaves the CDO and out at its own length. Weak
    // storms are mostly their principal band, wrapped round the centre.
    let curved = 1.0 - organized;
    let principal = cs_spiral_arm(s, phase, mix(0.6, 0.8, curved))
        * smooth_step(0.4 * cdo_radius, cdo_radius + 0.05, r)
        * (1.0 - smooth_step(mix(0.7, 0.95, variant), mix(1.05, 1.3, variant), r));
    let secondary = 0.8 * cs_spiral_arm(s, phase + 3.1416 + 0.8 * (variant - 0.5), 0.5)
        * smooth_step(cdo_radius * 0.8, cdo_radius + 0.1, r) * (1.0 - smooth_step(0.45, 0.85, r))
        * smooth_step(0.15, 0.5, intensity);
    let inner = 0.7 * cs_spiral_arm(s, phase + 1.9, 0.4)
        * smooth_step(cdo_radius * 0.8, cdo_radius + 0.05, r) * (1.0 - smooth_step(0.3, 0.55, r)) * organized;
    // Bands break up into convective cells toward their outer ends.
    let bands = max(principal, max(secondary, inner)) * (1.0 - 0.12 * smooth_step(0.5, 1.2, r));

    // Eye: a slightly polygonal opening (eyewall mesovortices) whose wall
    // slopes outward with height, so its cloud thins over a wide margin;
    // the eyewall ring around it is the thickest cloud.
    let wobble = 1.0 + 0.05 * cos(2.0 * theta + phase) + 0.02 * cos(4.0 * theta + 3.0 * phase) * eye_open;
    let er = eye_radius * wobble;
    let eye = (1.0 - smooth_step(0.55 * er, 1.6 * er, r)) * has_eye;
    let eye_floor = (1.0 - smooth_step(0.4 * er, 1.5 * er, r)) * has_eye;
    let eyewall = exp(-((r - 2.0 * er) * (r - 2.0 * er)) / (er * er)) * has_eye;
    // Moat: the clearer ring between the CDO and the outer rainbands.
    let moat = smooth_step(cdo_radius, cdo_radius + 0.06, r) * (1.0 - smooth_step(cdo_radius + 0.1, cdo_radius + 0.3, r))
        * eye_open;

    var tpl = cs_empty_template();
    // Between the bands: broken low cloud spiralling in under the canopy.
    let between = mix(0.12, 0.05, moat) * (1.0 - smooth_step(0.7, 1.3, r)) + 0.12 * smooth_step(0.7, 1.3, r);
    tpl.cover = max(max(0.999 * overcast, 0.97 * bands), between);
    // The eye fills with thinning cloud as it opens, leaving broken low
    // stratocumulus over the sea in major hurricanes.
    tpl.cover = mix(tpl.cover, mix(0.97, 0.35, eye_open), eye);
    tpl.clear = eye_floor * eye_open;
    tpl.feature = 1.0;
    tpl.thick = 0.4 + 2.6 * overcast + 1.5 * bands + 1.2 * eyewall * overcast;
    // Geometric falloff down the sloped wall, so the inner eyewall shows as
    // a gradient from the bright overcast to the dim floor, not a cut rim.
    tpl.thick = tpl.thick * pow(mix(1.6, 0.25, eye_open) / max(tpl.thick, 0.25), eye);
    tpl.deep = mix(0.9, 0.05, eye * eye_open);
    // Cirrus canopy over the CDO and inner bands; the eye stays clear of it.
    tpl.cirrus = (0.35 + 0.5 * organized) * (1.0 - smooth_step(cdo_radius + 0.15, 1.0, r)) * (1.0 - eye);
    // Drawn as stratiform: its gaps come from the wound-up shape field, so
    // the low cloud between bands spirals in as lines instead of the
    // pinholed cumulus fill of the trades.
    tpl.strat = 1.0;
    // Bands and the CDO margin keep soft, frayed edges, not a hard rim.
    tpl.soft = 0.1 * (1.0 - overcast);
    tpl.vortex = 1.0;
    // Full weight over the storm: a partial weight lets the background
    // regime's cover leak in, and the threshold then punches holes into the
    // overcast and fills the eye.
    tpl.env = 1.0 - smooth_step(0.95, 1.45, r);
    return tpl;
}

// Wind-up of a tropical cyclone's noise at radius r (system radii), radians.
fn cs_tropical_twist(r: f32, system: CloudSystem) -> f32 {
    let intensity = system.shape.y;
    let k = 0.3 * system.extra.y * (0.6 + 0.4 * smooth_step(0.2, 0.65, intensity));
    // The dense overcast turns nearly as one body: shear inside it only
    // drew the core into rings.
    // ln(1 + 1 / r^2) / 2: ln(1 / r) inside the storm, fading smoothly
    // as 1 / r^2 beyond it (a clamped logarithm drew a ring where it
    // stopped).
    let rc = max(r, 0.22);
    let spiral = 0.5 * k * log(1.0 + 1.0 / (rc * rc));
    return spiral + intensity * exp(-r * r / (1.2 * 1.2));
}

struct CsSynoptic {
    tpl: CsTemplate,
    // Noise domain points carried back along the flow (see cs_advect).
    point: vec3<f32>,
    point_meso: vec3<f32>,
    point_fine: vec3<f32>,
}

// Backward steps of the flow that advects the noise domain.
const CS_FLOW_STEPS: i32 = 6;
// Westerly jet along each storm track, radians of rotation about the
// circulation pole over the whole advection, and its latitude scale.
const CS_JET_ANGLE: f32 = 0.6;
const CS_JET_WIDTH_DEG: f32 = 12.0;
// Polar easterlies poleward of the subpolar low, radians.
const CS_EASTERLY_ANGLE: f32 = 0.2;

// Carries a point backward through a steady flow made of every system's
// circulation and the storm-track jets (advected texture, Neyret 2003), so
// the noise is stretched along the streamlines: filaments and tilted bands
// in the saddles between lows and ridges, streaks in the jets' shear. Each
// step rotates about every system centre by its rate at the current point,
// which is exact for an isolated vortex. The flow is seen from the lows,
// which travel with the jet core: the jet's flanks and the easterlies lag
// behind them, and the cores keep their own clean wind-up. Fine detail lives
// too briefly to be wound into coherent spirals: it takes half the first
// step, mesoscale the first step, synoptic structure all of them. `sway`
// displaces the synoptic point before it is carried: strong shear draws its
// noise so long that the edges of a streak would be ruled lines.
fn cs_advect(p: vec3<f32>, sway: vec3<f32>) -> CsSynoptic {
    let count = min(u32(cloud_synthesis.control.y), CS_MAX_SYSTEMS);
    let pole = cs_pole();
    let track = cloud_synthesis.climate.z;
    let subpolar = max(cloud_synthesis.climate.y, cloud_synthesis.climate.x + 10.0);
    let dt = 1.0 / f32(CS_FLOW_STEPS);
    // Narrower jets on fast rotators; their shear grows with the wind.
    let jet_width = CS_JET_WIDTH_DEG / cs_banding();
    // Heavy air is stirred by weaker jets.
    let wind = cs_wind() * climate_contrast(uniforms.atm_pressure);
    // Tropical cyclones wind the noise into their vortex: a rotation about
    // the centre that grows toward it shears features into curved arcs, the
    // way the vortex's differential rotation draws real cloud into bands.
    // It acts on the start point, near the storm: applied after the jets
    // had carried the point far away, the same angle swept it thousands of
    // kilometres and smeared the noise into rings.
    var start = p;
    for (var i = 0u; i < count; i++) {
        let system = cloud_synthesis.systems[i];
        if (!cs_is_tropical(system)) { continue; }
        let local = cs_local(p, system);
        if (local.z <= 0.0) { continue; }
        let angle = cs_tropical_twist(length(local.xy), system) * local.z * system.shape.z;
        start = cs_rotate(start, system.center.xyz, -angle);
    }
    var q = normalize(start + sway);
    var meso = start;
    var fine = start;
    for (var step = 0; step < CS_FLOW_STEPS; step++) {
        let alat = abs(asin(clamp(dot(q, pole), -1.0, 1.0)) * 57.29578);
        let jet_offset = (alat - track) / jet_width;
        let lag = wind * (CS_JET_ANGLE * (1.0 - exp(-jet_offset * jet_offset))
            + CS_EASTERLY_ANGLE * smooth_step(subpolar - 4.0, subpolar + 8.0, alat))
            // Dense air on a slow rotator superrotates as a whole, its angular
            // speed growing poleward: streaks trail away from the equator as on
            // Venus.
            - cloud_synthesis.air.y * 2.4 * pow(sin(alat / 57.29578), 2.0);
        var next = cs_rotate(q, pole, lag * dt);
        for (var i = 0u; i < count; i++) {
            let system = cloud_synthesis.systems[i];
            if (cs_is_tropical(system)) { continue; }
            let local = cs_local(q, system);
            if (local.z <= 0.0) { continue; }
            // Cyclonic in the local frame is counter-clockwise seen from above
            // in the north and clockwise in the south.
            let rate = cs_circulation(local.xy, system) * local.z;
            next = cs_rotate(next, system.center.xyz, -(0.45 * rate.x + rate.y) * system.shape.z * dt);
        }
        q = normalize(next);
        if (step == 0) {
            meso = normalize(q - sway);
            fine = normalize(start + meso);
        }
    }
    return CsSynoptic(cs_empty_template(), q, meso, fine);
}

// Blends a template over `base` with weight `w` (0-1).
fn cs_overlay(base: CsTemplate, top: CsTemplate, w: f32) -> CsTemplate {
    var out = base;
    out.cover = mix(base.cover, top.cover, w);
    out.thick = mix(base.thick, top.thick, w);
    out.deep = mix(base.deep, top.deep, w);
    out.strat = mix(base.strat, top.strat, w);
    out.closed = mix(base.closed, top.closed, w);
    out.open = mix(base.open, top.open, w);
    out.cu = mix(base.cu, top.cu, w);
    out.cirrus = max(base.cirrus * (1.0 - w), top.cirrus);
    out.soft = mix(base.soft, top.soft, w);
    out.vortex = top.vortex * w;
    out.clear = top.clear * w;
    out.env = 1.0 - (1.0 - base.env) * (1.0 - w);
    return out;
}

// Fronts meander and break up: mesoscale waves (frontal wave lengths of
// 300-1000 km), line-echo bulges and gaps bend a real front by 100-200 km, so
// the drawn templates are looked up at a displaced point. Without it the
// fronts were smooth curves from the page of a textbook, and their tails
// ruled white slabs across the ocean. Only the frontal templates see it.
fn cs_front_meander(p: vec3<f32>, seed: u32) -> vec3<f32> {
    let radius_km = max(uniforms.planet_radius_km, 100.0);
    let a = p * (radius_km / 1100.0);
    let b = p * (radius_km / 380.0);
    let c = p * (radius_km / 130.0);
    let wave = vec3<f32>(
        snoise(a + noise_seed_offset(seed, 101u)),
        snoise(a + noise_seed_offset(seed, 102u)),
        snoise(a + noise_seed_offset(seed, 103u)),
    ) * 230.0 + vec3<f32>(
        snoise(b + noise_seed_offset(seed, 104u)),
        snoise(b + noise_seed_offset(seed, 105u)),
        snoise(b + noise_seed_offset(seed, 106u)),
    ) * 110.0 + vec3<f32>(
        snoise(c + noise_seed_offset(seed, 107u)),
        snoise(c + noise_seed_offset(seed, 108u)),
        snoise(c + noise_seed_offset(seed, 109u)),
    ) * 40.0;
    return normalize(p + wave / radius_km);
}

fn cs_synoptic(p: vec3<f32>) -> CsSynoptic {
    let bent = cs_front_meander(p, uniforms.cloud_seed);
    var acc = cs_empty_template();
    var weight = 0.0;
    var clear = 1.0;
    // Tropical cyclones are kept apart from each other (cloud_synthesis.rs)
    // and override every other system where they are: averaged in, a cold
    // front's trailing tail crossing a storm cut its overcast in half.
    var tropical = cs_empty_template();
    let count = min(u32(cloud_synthesis.control.y), CS_MAX_SYSTEMS);
    for (var i = 0u; i < count; i++) {
        let system = cloud_synthesis.systems[i];
        let local = cs_local(select(bent, p, cs_is_tropical(system)), system);
        if (local.z <= 0.0) { continue; }
        var tpl: CsTemplate;
        if (cs_is_anticyclone(system)) {
            tpl = cs_anticyclone(local.xy, system);
        } else if (cs_is_tropical(system)) {
            tpl = cs_tropical(local.xy, system);
            tpl.env *= local.z;
            if (tpl.env > tropical.env) { tropical = tpl; }
            continue;
        } else {
            tpl = cs_extratropical(local.xy, system);
        }
        tpl.env *= local.z;
        if (tpl.env > 0.0) {
            let w = tpl.env * tpl.feature;
            weight += w;
            acc.cover += w * tpl.cover;
            acc.thick += w * tpl.thick;
            acc.deep += w * tpl.deep;
            acc.strat += w * tpl.strat;
            acc.closed += w * tpl.closed;
            acc.open += w * tpl.open;
            acc.cu += w * tpl.cu;
            clear *= 1.0 - clamp(w, 0.0, 1.0);
            acc.cirrus = max(acc.cirrus, tpl.env * tpl.cirrus);
        }
    }
    if (weight > 0.0) {
        let inv = 1.0 / weight;
        acc.cover *= inv;
        acc.thick *= inv;
        acc.deep *= inv;
        acc.strat *= inv;
        acc.closed *= inv;
        acc.open *= inv;
        acc.cu *= inv;
    }
    acc.env = 1.0 - clear;
    if (tropical.env > 0.0) {
        tropical.cirrus *= tropical.env;
        acc = cs_overlay(acc, tropical, clamp(tropical.env * tropical.feature, 0.0, 1.0));
    }
    // Hurricanes wind their own bands and dense air its long streaks; both stay clean.
    var result = cs_advect(p, (bent - p) * 0.2 * (1.0 - tropical.env) * (1.0 - cs_dense()));
    result.tpl = acc;
    return result;
}

// ---------------------------------------------------------------------------
// Regimes

struct CsRegime {
    weight: f32,
    cover: f32,
    // In-cloud physical optical depth.
    tau: f32,
    deep: f32,
    // Edge softness, in standard deviations of the shape field.
    soft: f32,
    strat: f32,
    closed: f32,
    open: f32,
    cu: f32,
    conv: f32,
}

fn cs_add(
    m: ptr<function, CsRegime>, w: f32, cover: f32, tau: f32, deep: f32, soft: f32,
    morph: vec4<f32>, conv: f32,
) {
    if (w <= 0.0) { return; }
    (*m).weight += w;
    (*m).cover += w * cover;
    (*m).tau += w * tau;
    (*m).deep += w * deep;
    (*m).soft += w * soft;
    (*m).strat += w * morph.x;
    (*m).closed += w * morph.y;
    (*m).open += w * morph.z;
    (*m).cu += w * morph.w;
    (*m).conv += w * conv;
}

// Land fraction with a shoreline ramp of a few hundred metres of relief.
fn cs_land(direction: vec3<f32>) -> f32 {
    let height = textureSampleLevel(height_tex, height_sampler, direction, 0.0).r;
    return smooth_step(uniforms.ocean_level - 0.01, uniforms.ocean_level + 0.03, height);
}

// Solver depth d whose preview/bridge optical depth 36 (d - 0.05) t^0.6,
// t = clamp((d - 0.05) / 0.3), equals `tau`. Below tau 0.05 it ramps to 0 so
// empty sky stays exactly empty for every consumer.
fn cs_solver_depth(tau: f32) -> f32 {
    let t = max(tau, 0.0);
    if (t < 0.05) { return t * (0.06048 / 0.05); }
    if (t < 10.8) { return 0.05 + pow(0.013489 * t, 0.625); }
    return 0.05 + t / 36.0;
}

// Three fBm bands, each zero-mean with unit variance when fully resolved:
// synoptic (2400-300 km), mesoscale (150-37 km) and fine (19-2.3 km), each
// evaluated at its own domain point.
struct CsOctaves {
    lo: f32,
    mid: f32,
    hi: f32,
    // Unresolved share of each band's variance.
    lo_unresolved: f32,
    mid_unresolved: f32,
    hi_unresolved: f32,
    // The fine band as it cuts clouds, holes and ragged edges: the same
    // octaves, each counted as resolved only at `hole_scale` times the
    // footprint. Equal to hi with a scale of 1.
    holes: f32,
    holes_unresolved: f32,
}

fn cs_fbm(
    q_lo: vec3<f32>, q_mid: vec3<f32>, q_hi: vec3<f32>, footprint: vec3<f32>, radius_km: f32, seed: u32,
    stream: u32, hole_scale: f32,
) -> CsOctaves {
    var sum = vec3<f32>(0.0);
    var variance = vec3<f32>(0.0);
    var unresolved = vec3<f32>(0.0);
    var holes = 0.0;
    var holes_unresolved = 0.0;
    for (var k = 0; k < CS_OCTAVES; k++) {
        let size = CS_LARGEST_KM * exp2(-f32(k)) / radius_km;
        // The synoptic band falls off from 1200 km, so thresholding it
        // leaves large clear and cloudy areas for the flow to draw into
        // bands rather than a camouflage of blotches; then the fractal gain.
        var lo_amp = array<f32, 4>(0.7, 0.8, 0.55, 0.38);
        let amp = select(pow(CS_GAIN, f32(k - 3)), lo_amp[min(k, 3)], k < 4);
        var band = 0;
        var q = q_lo;
        if (k >= CS_FINE_OCTAVE) {
            band = 2;
            q = q_hi;
        } else if (k >= CS_MID_OCTAVE) {
            band = 1;
            q = q_mid;
        }
        let resolved = cs_resolved(footprint[band], size);
        var n = 0.0;
        if (resolved > 0.0) {
            n = snoise(q / size + noise_seed_offset(seed, stream + u32(k))) / CS_SIMPLEX_SIGMA;
        }
        let a2 = amp * amp;
        sum[band] += amp * resolved * n;
        variance[band] += a2;
        unresolved[band] += a2 * (1.0 - resolved * resolved);
        if (band == 2) {
            let cut = cs_resolved(footprint[band] * hole_scale, size);
            holes += amp * cut * n;
            holes_unresolved += a2 * (1.0 - cut * cut);
        }
    }
    let scale = inverseSqrt(variance);
    let share = unresolved / variance;
    return CsOctaves(sum.x * scale.x, sum.y * scale.y, sum.z * scale.z, share.x, share.y, share.z,
        holes * scale.z, holes_unresolved / variance.z);
}

// A synthesized column: mass (low, deep, high, occupancy) in solver units and
// geometry in the solver's layout (cloud base, low top, deep top, cirrus top,
// km), so every consumer of the weather cubemaps reads it unchanged.
struct CsCloud {
    mass: vec4<f32>,
    geometry: vec4<f32>,
}

fn cs_synthesize(p: vec3<f32>, footprint: f32, solver: vec4<f32>, solver_geometry: vec4<f32>) -> CsCloud {
    let radius_km = max(uniforms.planet_radius_km, 100.0);
    let pole = cs_pole();
    let seed = uniforms.cloud_seed;
    let moisture = clamp(cloud_synthesis.control.z, 0.0, 1.0);
    if (moisture <= 0.0) { return CsCloud(vec4<f32>(0.0), solver_geometry); }

    // ---- Climate at this column ----
    let lat = asin(clamp(dot(p, pole), -1.0, 1.0)) * 57.29578;
    let alat = abs(lat);
    let hadley = cloud_synthesis.climate.x;
    let subpolar = max(cloud_synthesis.climate.y, hadley + 10.0);
    let height = textureSampleLevel(height_tex, height_sampler, p, 0.0).r;
    // Regimes change over ~150 km at coasts, not at the shoreline texel:
    // two rings of taps, so no single sample steps the fraction much. The
    // ring turns with the circulation pole, continuously everywhere but there.
    let east = normalize(cross(pole, p) + vec3<f32>(1.0e-6, 0.0, 0.0));
    let basis = mat2x3<f32>(east, cross(p, east));
    var land = cs_land(p);
    for (var i = 0; i < 8; i++) {
        let angle = f32(i) * 0.7853982;
        let reach = select(140.0, 70.0, (i & 1) == 0) / radius_km;
        land += cs_land(normalize(p + (basis[0] * cos(angle) + basis[1] * sin(angle)) * reach));
    }
    land /= 9.0;
    let ocean = 1.0 - land;
    let wind = textureSampleLevel(cloud_tex, height_sampler, p, 0.0);
    let continentality = clamp(wind.a, 0.0, 1.0) * land;
    // Cumulus streets and cells are drawn out along the low-level wind, more
    // as it blows harder (roll convection).
    let flow = wind.xyz - p * dot(wind.xyz, p);
    let flow_speed = length(flow);
    var street_axis = vec3<f32>(0.0);
    var street = 1.0;
    if (flow_speed > 1.0e-4) {
        street_axis = flow / flow_speed;
        street = 1.0 + 1.2 * smooth_step(0.1, 0.8, flow_speed) * min(cs_wind(), 2.5);
    }
    let temperature = climate_temperature(p, height, uniforms.ocean_level, uniforms.base_temp_c,
        uniforms.axial_tilt_rad, uniforms.season, uniforms.atm_pressure);
    let season_sign = clamp((uniforms.season - 0.5) * 2.0, -1.0, 1.0);
    let local_summer = season_sign * sign(lat + 1.0e-4) * clamp(uniforms.axial_tilt_rad / 0.4091, 0.0, 1.5);
    // ITCZ: the wind field's thermal trough (seasonal, monsoonal over land).
    let swing = climate_contrast(uniforms.atm_pressure);
    let itcz = 5.0 * season_sign * swing * (uniforms.axial_tilt_rad / 0.4084)
        + snoise(p * 1.5 + noise_seed_offset(seed, 10u)) * 5.0
            * climate_cell_scale(cloud_synthesis.climate.w, uniforms.atm_pressure)
        + continentality * 15.0 * season_sign * swing;
    let d_itcz = lat - itcz;
    let w_itcz = exp(-0.5 * (d_itcz / 2.8) * (d_itcz / 2.8));
    let w_tropics = exp(-0.5 * (d_itcz / 10.0) * (d_itcz / 10.0));
    // Circulation belts as a partition of unity.
    let sub_in = smooth_step(0.25 * hadley, 0.7 * hadley, alat);
    let storm_in = smooth_step(0.95 * hadley, 1.3 * hadley, alat);
    let polar_in = smooth_step(subpolar - 4.0, subpolar + 12.0, alat);
    let b_trop = 1.0 - sub_in;
    let b_sub = sub_in * (1.0 - storm_in);
    let b_storm = storm_in * (1.0 - polar_in);
    let b_polar = polar_in;
    // West-coast stratocumulus: subtropical ocean with land to the east
    // (cold upwelling under the subtropical high's equatorward flank). The
    // deck thins out over ~2000 km as the trades carry it off the cold water,
    // so land to the east is a weighted mean over a fan of taps 250-2000 km
    // out, widening with distance, with a soft shoreline per tap. The max of a
    // few point probes drew the coastline offshore, once per probe.
    let north = basis[1];
    var east_land = 0.0;
    var east_total = 0.0;
    for (var i = 0; i < 6; i++) {
        let along = min((250.0 + 350.0 * f32(i)) / radius_km, 0.5);
        let weight = 1.0 - 0.12 * f32(i);
        for (var j = -1; j <= 1; j++) {
            let probe = normalize(p * cos(along) + east * sin(along) + north * (0.45 * along * f32(j)));
            let probe_height = textureSampleLevel(height_tex, height_sampler, probe, 0.0).r;
            east_land += weight * smooth_step(uniforms.ocean_level - 0.1, uniforms.ocean_level + 0.1, probe_height);
            east_total += weight;
        }
    }
    east_land = smooth_step(0.1, 0.55, east_land / east_total);
    let deck_zone = smooth_step(0.3 * hadley, 0.55 * hadley, alat)
        * (1.0 - smooth_step(1.1 * hadley, 1.45 * hadley, alat));
    let w_deck = ocean * deck_zone * east_land;
    let frozen = 1.0 - smooth_step(-25.0, -5.0, temperature);
    let hot = smooth_step(20.0, 28.0, temperature);

    // ---- Regime mix ----
    var regime = CsRegime(0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0, 0.0);
    let strat = vec4<f32>(1.0, 0.0, 0.0, 0.0);
    let closed = vec4<f32>(0.0, 1.0, 0.0, 0.0);
    let cumulus = vec4<f32>(0.0, 0.0, 0.0, 1.0);
    // Ocean.
    cs_add(&regime, ocean * w_itcz * (0.6 + 0.4 * hot), 0.42, 45.0, 0.85, 0.3, vec4<f32>(0.0, 0.0, 0.0, 0.2), 1.0);
    cs_add(&regime, ocean * (b_trop + b_sub) * (1.0 - w_itcz) * (1.0 - w_deck), 0.14, 3.0, 0.0, 0.15, cumulus, 0.0);
    cs_add(&regime, ocean * w_deck * 1.6, 0.84, 11.0, 0.0, 0.06, closed, 0.0);
    cs_add(&regime, ocean * b_storm, 0.4, 6.5, 0.2, 0.18, vec4<f32>(0.65, 0.0, 0.35, 0.0), 0.0);
    cs_add(&regime, ocean * b_polar, 0.58, 6.0, 0.1, 0.2, vec4<f32>(0.8, 0.0, 0.2, 0.0), 0.0);
    // Land.
    let wet_tropics = land * w_tropics * (1.0 - 0.7 * continentality * b_sub);
    cs_add(&regime, wet_tropics, 0.48, 30.0, 0.75, 0.3, vec4<f32>(0.0, 0.0, 0.0, 0.5), 0.5);
    cs_add(&regime, land * (b_trop + b_sub) * (1.0 - w_tropics), mix(0.16, 0.02, continentality), 4.0, 0.0, 0.2,
        cumulus, 0.0);
    cs_add(&regime, land * b_storm, mix(0.38, 0.22, continentality) + 0.08 * local_summer, 7.0, 0.2, 0.18,
        vec4<f32>(0.5 - 0.2 * local_summer, 0.0, 0.0, 0.5 + 0.2 * local_summer), 0.0);
    cs_add(&regime, land * b_polar, mix(0.45, 0.3, frozen), 5.0, 0.05, 0.2, strat, 0.0);
    let inv = 1.0 / max(regime.weight, 1.0e-6);
    var cover = regime.cover * inv;
    var tau = regime.tau * inv;
    var deep_share = regime.deep * inv;
    var soft = regime.soft * inv;
    var morph = vec4<f32>(regime.strat, regime.closed, regime.open, regime.cu) * inv;
    var conv = regime.conv * inv;

    // ---- Solver hints ----
    // Regional condensate (~250 km) keeps the solver's orographic cloud, rain
    // shadows and moist and dry air masses; its convective storms and ice
    // become clusters and cirrus.
    let reach = 450.0 / radius_km;
    var regional = solver.r + solver.g + solver.b;
    for (var i = 0; i < 4; i++) {
        let angle = f32(i) * 1.5707963 + 0.4;
        let probe = normalize(p + (basis[0] * cos(angle) + basis[1] * sin(angle)) * reach);
        let m = sample_weather_mass(probe);
        regional += m.r + m.g + m.b;
    }
    regional *= 0.2;
    cover *= mix(0.72, 1.15, smooth_step(0.004, 0.09, regional));
    // Dense air: evaporation feeds a deck that no dry descent can clear, so
    // the regimes close into one deep layer, thinnest where air sinks.
    let dense = cs_dense();
    if (dense > 0.0) {
        let deck = 0.95 - 0.16 * b_sub * (1.0 - dense) - 0.12 * continentality;
        cover = mix(cover, deck, smooth_step(0.0, 0.7, dense));
        tau = mix(tau, 24.0 + 10.0 * w_tropics, dense);
        deep_share = mix(deep_share, 0.45, dense);
        soft = mix(soft, 0.45, dense);
        morph = mix(morph, vec4<f32>(1.0, 0.0, 0.0, 0.0), smooth_step(0.0, 0.8, dense));
        conv *= 1.0 - 0.8 * dense;
    }
    let storm_hint = smooth_step(0.03, 0.16, solver.g) * (1.0 - dense);
    conv = max(conv, storm_hint);
    tau = mix(tau, 45.0, storm_hint * 0.6);
    deep_share = max(deep_share, 0.8 * storm_hint);
    cover = max(cover, 0.5 * storm_hint);

    // ---- Synoptic systems ----
    let synoptic = cs_synoptic(p);
    let env = synoptic.tpl.env;
    let system_open = synoptic.tpl.open * ocean;
    let system_morph = vec4<f32>(synoptic.tpl.strat, synoptic.tpl.closed, system_open,
        synoptic.tpl.cu + synoptic.tpl.open * land);
    let system_cover = synoptic.tpl.cover * (1.0 - 0.3 * continentality);
    cover = mix(cover, system_cover, env);
    tau = mix(tau, 14.0 * synoptic.tpl.thick, env);
    deep_share = mix(deep_share, synoptic.tpl.deep, env);
    soft = mix(soft, 0.1 + synoptic.tpl.soft, env);
    morph = mix(morph, system_morph, env);
    conv *= 1.0 - env;

    // Coverage control: 0.5 is the physical baseline; lower values clear
    // broken cloud first and keep the large systems, higher ones fill gaps.
    // A tropical cyclone draws its own moisture from the sea, so dry air and
    // low coverage leave it whole: thinned like the rest, its overcast and
    // bands fell apart into flecks.
    let storm = clamp(synoptic.tpl.vortex, 0.0, 1.0);
    let wet = mix(min(moisture * 1.6, 1.0), 1.0, storm);
    var gamma = exp2((clamp(uniforms.cloud_coverage, 0.0, 1.0) - 0.5) * 3.0);
    gamma = mix(gamma, max(gamma, 1.0), storm);
    cover = 1.0 - pow(1.0 - clamp(cover * wet, 0.0, 0.995), gamma);

    // ---- Noise domains ----
    // Footprints in each stretched domain.
    let fp = cs_stretch_footprint(footprint, cs_band_stretch(CS_ZONAL_STRETCH));
    let fp_cells = cs_stretch_footprint(footprint, cs_band_stretch(1.3));
    let base = cs_zonal_stretch(synoptic.point, pole, cs_band_stretch(CS_ZONAL_STRETCH));
    let warp_size = 1600.0 / radius_km;
    let warp_a = cs_resolved(fp, warp_size) * (160.0 / radius_km);
    let warp_1 = vec3<f32>(
        snoise(base / warp_size + noise_seed_offset(seed, 31u)),
        snoise(base / warp_size + noise_seed_offset(seed, 32u)),
        snoise(base / warp_size + noise_seed_offset(seed, 33u)),
    ) * warp_a;
    let warp_small = 420.0 / radius_km;
    let warp_b = cs_resolved(fp, warp_small) * (25.0 / radius_km);
    var warp_2 = vec3<f32>(0.0);
    if (warp_b > 0.0) {
        let qa = base + warp_1;
        warp_2 = vec3<f32>(
            snoise(qa / warp_small + noise_seed_offset(seed, 34u)),
            snoise(qa / warp_small + noise_seed_offset(seed, 35u)),
            snoise(qa / warp_small + noise_seed_offset(seed, 36u)),
        ) * warp_b;
    }
    let q_lo = base + warp_1 + warp_2;
    let q_mid = cs_zonal_stretch(synoptic.point_meso, pole, cs_band_stretch(1.8)) + warp_1 * 0.7 + warp_2;
    let q_hi = cs_zonal_stretch(synoptic.point_fine, pole, cs_band_stretch(1.25)) + warp_1 * 0.4 + warp_2 * 0.6;
    // Open cells only lean into the wind (drawn out like the streets, they
    // smear into strokes); closed cells are drawn as they are.
    let q_cells_still = cs_zonal_stretch(synoptic.point_fine, pole, cs_band_stretch(1.3)) + warp_1 * 0.5
        + warp_2 * 0.8;
    let q_cells = cs_street(q_cells_still, street_axis, sqrt(street));
    let octaves = cs_fbm(q_lo, q_mid, q_hi, vec3<f32>(fp, cs_stretch_footprint(footprint, cs_band_stretch(1.8)),
        cs_stretch_footprint(footprint, cs_band_stretch(1.25))), radius_km, seed, 40u,
        select(1.0, CS_MAGNIFIED_HOLE_FOOTPRINT, cs_magnified));

    // Cellular morphologies, each zero-mean and unit variance when resolved.
    // Real cells are not Voronoi polygons: their walls bend and wander, their
    // tops are lumpy domes, and the lanes between closed cells are thinner
    // cloud more often than clear sea. The lattice is warped by noise on the
    // cell scale, and the walls frayed by the fine band.
    // Closed cells shade the deck rather than cut it (thresholded, their walls
    // turned a deck into hard polygon floes): bright, slightly domed cells
    // with narrow lanes of thinner cloud between.
    var closed_lanes = 1.0;
    if (morph.y > 0.02) {
        let size = 30.0 / radius_km;
        let resolved = cs_cells_resolved(fp_cells, size);
        if (resolved > 0.0) {
            let qc = cs_cell_warp(q_cells_still / size, seed ^ 0x51u, fp_cells / size);
            let cells = cs_worley(qc, seed ^ 0x51u);
            let fray = 0.05 * octaves.holes * (1.0 - octaves.holes_unresolved);
            let lane = smooth_step(0.0, 0.32, cells.y - cells.x + fray);
            let dome = 0.8 + 0.2 * (1.0 - min(cells.x, 1.0));
            closed_lanes = mix(1.0, (0.4 + 0.6 * lane) * dome, resolved);
        }
    }
    var open_cells = 0.0;
    var open_unres = 1.0;
    if (morph.z > 0.02) {
        let size = 40.0 / radius_km;
        let resolved = cs_cells_resolved(fp_cells, size);
        if (resolved > 0.0) {
            let qo = q_cells / size + vec3<f32>(17.0);
            let cells = cs_worley(qo, seed ^ 0x6fu);
            // Cloud rings around rounded clear centres of varying size (by
            // distance to the cell's own point, not to the Voronoi wall: wall
            // lines warped by noise turned into squiggles). The rings are
            // strings of cumulus clumps rather than continuous walls.
            let fray = 0.06 * octaves.holes * (1.0 - octaves.holes_unresolved);
            let clump_resolved = cs_resolved(fp_cells, size * 0.3);
            let clump = mix(0.5, smooth_step(-0.6, 0.6,
                snoise(qo * 3.3 + noise_seed_offset(seed, 97u)) / CS_SIMPLEX_SIGMA), clump_resolved);
            let hollow = 0.25 + 0.2 * cells.z;
            let walls = smooth_step(hollow, hollow + 0.4, cells.x + fray) * (0.55 + 0.45 * clump);
            open_cells = resolved * (walls - CS_OPEN_STATS.x) / CS_OPEN_STATS.y;
            open_unres = 1.0 - resolved * resolved;
        }
    }
    var clusters = 0.0;
    var clusters_unres = 1.0;
    if (conv > 0.02) {
        let size = 320.0 / radius_km;
        let resolved = cs_cells_resolved(fp, size * 3.0);
        if (resolved > 0.0) {
            let q_cluster = cs_zonal_stretch(synoptic.point_meso, pole, cs_band_stretch(1.4)) + warp_1 * 0.6 + warp_2;
            // Mesoscale convective systems: about half the cells host one,
            // 130-510 km across, elongated, with ragged anvil edges; they
            // swell where the synoptic band is moist, so they gather in
            // groups instead of a string of pearls.
            let ragged = 0.1 * octaves.lo + 0.25 * octaves.holes * (1.0 - octaves.holes_unresolved);
            let blob = cs_blobs(q_cluster / size + vec3<f32>(-23.0), seed ^ 0x77u, 0.42,
                vec2<f32>(0.2, 0.8), 0.15, ragged);
            var small = 0.0;
            let small_size = 85.0 / radius_km;
            let small_resolved = cs_cells_resolved(fp_cells, small_size);
            if (small_resolved > 0.0) {
                // Isolated cumulonimbus between the systems.
                small = small_resolved * cs_blobs(q_cells / small_size + vec3<f32>(5.0), seed ^ 0x99u, 0.2,
                    vec2<f32>(0.2, 0.55), 0.3, ragged);
            }
            // Mean and deviation measured on a sphere slice of unit cells.
            clusters = resolved * (max(blob, 0.7 * small) - CS_MCS_STATS.x) / CS_MCS_STATS.y;
            clusters_unres = 1.0 - resolved * resolved;
        }
    }

    // Cumulus "flowers": roundish clusters separated by clear sky, the
    // commonest mesoscale organization of trade cumulus (Stevens et al. 2020).
    var flowers = 0.0;
    var flowers_unres = 1.0;
    if (morph.w > 0.02) {
        let size = 110.0 / radius_km;
        let resolved = cs_cells_resolved(cs_stretch_footprint(footprint, cs_band_stretch(1.8)), size * 2.0);
        if (resolved > 0.0) {
            // Drawn out along the trades into short streets.
            let q_flowers = cs_street(cs_zonal_stretch(synoptic.point_meso, pole, cs_band_stretch(1.8)) + warp_1 * 0.5
                + warp_2 * 0.8, street_axis, street);
            let ragged = 0.3 * octaves.holes * (1.0 - octaves.holes_unresolved);
            let blob = cs_blobs(q_flowers / size + vec3<f32>(41.0), seed ^ 0x3bu, 0.6,
                vec2<f32>(0.25, 0.75), 0.2, ragged);
            flowers = resolved * (blob - CS_FLOWER_STATS.x) / CS_FLOWER_STATS.y;
            flowers_unres = 1.0 - resolved * resolved;
        }
    }

    // ---- Two-level remap ----
    // Cloud fraction = macro fraction x fill. The macro field (synoptic and
    // mesoscale bands plus cells or clusters) decides where decks, cells and
    // cumulus clusters are; the fine band decides how solidly each is filled.
    // Both are thresholded at their quantiles, so the expected cover is exact
    // at any resolution: unresolved cumulus inside a cluster renders as its
    // fill fraction (gray), and resolves into individual clouds at 8K.
    let w_sum = max(morph.x + morph.y + morph.z + morph.w + conv, 1.0e-4);
    let wm = morph / w_sum;
    let wc = conv / w_sum;
    // Macro recipes, each unit variance: stratiform is synoptic-dominated,
    // cumulus clusters follow the synoptic and mesoscale bands (the flowers
    // only texture them: alone, their peaked field reads as a star field),
    // open cells add their rings (closed cells only shade, see closed_lanes).
    // Tropical cyclones draw their own bands: the synoptic band, as large as
    // the storm, would erase whole arms, so their shape is mostly mesoscale.
    let meso = 0.3 * clamp(synoptic.tpl.vortex, 0.0, 1.0);
    let c_lo_base = wm.x * 0.97 + wm.y * 0.5 + wm.z * 0.45 + wm.w * 0.6 + wc * 0.5;
    let c_lo = c_lo_base * (1.0 - 0.8 * meso);
    // Layered cloud inside a system frays at its edges, 40-150 km deep.
    let c_mid = wm.x * (0.25 + 0.45 * env) + wm.y * 0.2 + wm.z * 0.2 + wm.w * 0.55 + wc * 0.45 + 0.8 * meso * c_lo_base;
    let c_op = wm.z * 0.87;
    let c_fl = wm.w * 0.45;
    let c_cv = wc * 0.8;
    let variance = c_lo * c_lo + c_mid * c_mid + c_op * c_op + c_fl * c_fl + c_cv * c_cv;
    let norm = inverseSqrt(max(variance, 1.0e-6));
    let shape = (c_lo * octaves.lo + c_mid * octaves.mid + c_op * open_cells
        + c_fl * flowers + c_cv * clusters) * norm;
    let unresolved = (c_lo * c_lo * octaves.lo_unresolved + c_mid * c_mid * octaves.mid_unresolved
        + c_op * c_op * open_unres + c_fl * c_fl * flowers_unres
        + c_cv * c_cv * clusters_unres) * norm * norm;
    // Fill of a deck, cell or cluster: decks are solid at this scale (their
    // texture is brightness, not holes); cumulus sits in compact clusters
    // with clear sky between, as satellite composites show it, rather than a
    // half-filled gray veil spread over the whole regime.
    // Cells get their gaps from the cell pattern, not from pinholes.
    let fill = max(wm.x + wm.y + wm.z + wm.w * 0.8 + wc * 0.9, cover);
    let macro_cover = clamp(cover / max(fill, 1.0e-3), 0.0, 1.0);
    // Cumulus cluster margins are fuzzy even where a system sets the cover.
    let edge = soft + 0.1 * wm.w;
    let threshold = cs_probit(1.0 - macro_cover) * sqrt(1.0 + edge * edge);
    let spread = sqrt(unresolved + edge * edge);
    let clustered = max(cs_logistic((shape - threshold) / spread) - 0.003, 0.0) / 0.997;
    // Individual clouds only become holes once most of the fine band is
    // resolved (16K, or a close preview); a single resolved octave
    // thresholded reads as a regular stipple. Coarser pixels see the fill as
    // brightness, varying with how many clouds each pixel catches.
    let fill_soft = 0.3;
    var filled = fill;
    // Thickness ramp at the edges of individual clouds once they resolve.
    var fill_margin = 1.0;
    var fill_dome = 1.0;
    let fine_resolved = smooth_step(0.4, 0.8, 1.0 - octaves.hi_unresolved);
    if (fill < 0.95 && fine_resolved > 0.0) {
        let fill_threshold = cs_probit(1.0 - fill) * sqrt(1.0 + fill_soft * fill_soft);
        let holes = cs_logistic((octaves.holes - fill_threshold)
            / sqrt(octaves.holes_unresolved + fill_soft * fill_soft));
        // A nearly full deck stays whole: a few percent of holes thresholded
        // from the fine band read as pinhole stipple, not as broken cloud.
        let whole = select(vec2<f32>(0.8, 0.95), vec2<f32>(0.7, 0.9), cs_magnified);
        let breakup = fine_resolved * (1.0 - smooth_step(whole.x, whole.y, fill));
        filled = mix(fill, holes, breakup);
        fill_margin = mix(1.0, smooth_step(-0.2, 0.9, octaves.holes - fill_threshold), breakup);
        // Resolved clouds are domes: optical depth grows with the fine band's
        // height above the fill threshold, thin at the margins and thickest on
        // the tops, instead of one flat level with holes punched in it. The
        // lognormal is normalized to the mean over the cloudy part.
        let v = max(1.0 - octaves.holes_unresolved, 1.0e-3);
        let sd = sqrt(v);
        let mean_cloudy = exp(0.5 * CS_DOME_GAIN * CS_DOME_GAIN * v)
            * cs_logistic((CS_DOME_GAIN * v - fill_threshold) / sd) / max(cs_logistic(-fill_threshold / sd), 1.0e-3);
        fill_dome = mix(1.0, exp(CS_DOME_GAIN * octaves.holes) / mean_cloudy, breakup);
    }
    // Broken cumulus margins thin out to nothing rather than a gray veil.
    var mask = clustered * filled * mix(1.0, smooth_step(0.04, 0.25, clustered), wm.w);
    // Optical depth grows with distance above the threshold, so margins are
    // thin and cores thick (roughly lognormal, as observed) instead of flat
    // gray patches; resolved mesoscale and fine structure varies brightness,
    // most in broken cumulus and open cells.
    // Sub-pixel structure keeps its mean: E[exp(1.1 x)] over the unresolved
    // variance adds 1.1^2 / 2 of it.
    let interior = exp(clamp(1.1 * (shape - threshold) - 0.5 + 0.605 * unresolved, -2.5, 1.2));
    // Up close (once the fine band resolves), cloud edges thin out over a few
    // kilometres instead of ending at a hard rim. Coarser pixels already see
    // the logistic's softness, and keep their optical depth.
    let margin = mix(1.0, smooth_step(-0.15, 0.6, shape - threshold), fine_resolved) * fill_margin;
    // Frontal shields are embedded rain bands and convective cells under a
    // layered sheet: their optical depth varies several-fold within 100 km.
    let texture = 0.12 + 0.35 * (wm.w + 0.5 * wm.z) + 0.8 * wm.x;
    let grain = 0.55 * octaves.mid * (1.0 - octaves.mid_unresolved) + 0.6 * octaves.hi * (1.0 - octaves.hi_unresolved);
    let grain_variance = 0.3 * (1.0 - octaves.mid_unresolved) + 0.36 * (1.0 - octaves.hi_unresolved);
    let tau_in = tau * interior * exp(texture * grain - 0.5 * wm.x * texture * texture * grain_variance);
    let lanes = mix(1.0, closed_lanes, wm.y);
    // A closed dense-air deck shows as thicker and thinner streaks, not gaps.
    let streaks = exp(0.9 * cs_dense() * (octaves.lo * (1.0 - octaves.lo_unresolved) - 0.45));
    var tau_liquid = mask * tau_in * margin * fill_dome * lanes * streaks * (1.0 - 0.45 * frozen);
    // A clear eye: the eyewall's optical depth falls geometrically down its
    // sloped inner wall (a linear blend stays opaque until the last step and
    // cuts a hard rim), onto broken low stratocumulus over a third of the
    // floor from the fine band alone, gray where that band is unresolved.
    let eye = synoptic.tpl.clear * env;
    if (eye > 0.0) {
        let floor_threshold = cs_probit(0.65) * sqrt(1.0 + 0.3 * 0.3);
        let floor = cs_logistic((octaves.hi - floor_threshold) / sqrt(octaves.hi_unresolved + 0.3 * 0.3));
        tau_liquid = tau_liquid * pow(0.01, eye) + eye * floor * 4.0;
        mask = mix(mask, floor, eye);
    }

    // ---- Cirrus ----
    var cirrus_cover = 0.03 + 0.12 * b_storm + 0.12 * w_itcz * ocean + 0.05 * wet_tropics
        + 0.2 * smooth_step(0.006, 0.04, solver.b) + 0.15 * conv;
    cirrus_cover = max(cirrus_cover, synoptic.tpl.cirrus);
    cirrus_cover = clamp(cirrus_cover * wet, 0.0, 0.9);
    var high = 0.0;
    if (cirrus_cover > 0.01) {
        let qc = cs_zonal_stretch(synoptic.point, pole, cs_band_stretch(CS_CIRRUS_STRETCH)) + warp_1 * 1.4;
        let qc_fine = cs_zonal_stretch(synoptic.point_meso, pole, cs_band_stretch(CS_CIRRUS_STRETCH)) + warp_1;
        let fp_cirrus = cs_stretch_footprint(footprint, cs_band_stretch(CS_CIRRUS_STRETCH));
        let fibres = cs_fbm(qc, qc_fine, qc_fine, vec3<f32>(fp_cirrus), radius_km, seed, 60u, 1.0);
        let ci_shape = 0.7 * fibres.lo + 0.6 * fibres.mid + 0.4 * fibres.hi;
        let ci_unres = 0.49 * fibres.lo_unresolved + 0.36 * fibres.mid_unresolved + 0.16 * fibres.hi_unresolved;
        // Veils fade out at their margins instead of ending in streaky smears.
        let ci_soft = 0.6;
        let ci_threshold = cs_probit(1.0 - cirrus_cover) * sqrt(1.0 + ci_soft * ci_soft);
        let ci_mask = max(cs_logistic((ci_shape - ci_threshold) / sqrt(ci_unres + ci_soft * ci_soft)) - 0.003, 0.0)
            / 0.997;
        // Fibres: thin ridges of noise drawn out along the flow, so a resolved
        // veil reads as filaments (cirrus fibratus) with clear lanes between,
        // not as smeared fBm.
        var fibres_bright = 1.0;
        let fibre_size = 55.0 / radius_km;
        let fibre_resolved = cs_resolved(fp_cirrus, fibre_size);
        if (fibre_resolved > 0.0) {
            let qf = qc_fine / fibre_size;
            let r1 = 1.0 - abs(snoise(qf + noise_seed_offset(seed, 70u)) / CS_SIMPLEX_SIGMA) * 0.5;
            var r2 = 0.75;
            let fine_fibre = cs_resolved(fp_cirrus, fibre_size * 0.4);
            if (fine_fibre > 0.0) {
                let r = 1.0 - abs(snoise(qf * 2.5 + noise_seed_offset(seed, 71u)) / CS_SIMPLEX_SIGMA) * 0.5;
                r2 = mix(0.75, r, fine_fibre);
            }
            let ridges = pow(clamp(0.6 * r1 + 0.4 * r2, 0.0, 1.0), 4.0);
            // The ridge field averages 0.22: the veil keeps its mean mass.
            fibres_bright = mix(1.0, 0.25 + 3.4 * ridges, fibre_resolved);
        }
        // Ice mass 0.1-0.3: optical depth ~0.5-2, thin veils over the low cloud.
        high = ci_mask * (0.08 + 0.22 * smooth_step(0.0, 1.5, ci_shape - ci_threshold)) * max(fibres_bright, 0.0);
    }

    let depth = cs_solver_depth(tau_liquid);
    let deep = clamp(deep_share, 0.0, 1.0);
    let low_mass = (1.0 - deep) * depth / (LOW_OPTICAL_WEIGHT * 0.9 * CLOUD_LIGHT_EXTINCTION);
    let deep_mass = deep * depth / (1.65 * CLOUD_LIGHT_EXTINCTION);
    let mass = vec4<f32>(low_mass, deep_mass, high, max(mask, min(high * 2.0, 1.0)));

    // ---- Heights ----
    // The solver's column sets the planet's scale: the condensation level from
    // the boundary layer and the tropopause from temperature and rotation.
    // The regime and the cloud's own structure place each family within it:
    // decks under a low inversion, cumulus tops rising with their cores,
    // frontal shields climbing toward the tropopause with their thickness,
    // convective clusters reaching it. Km below are Earth's (12 km tropopause).
    let tropopause = clamp(solver_geometry.a, 6.0, 20.0);
    let scale = tropopause / 12.0;
    // 0 at a cloud's margin, 1 in its core; resolved fine structure adds the
    // lumpy tops of individual cells and towers.
    let core = 1.0 - exp(-max(shape - threshold, 0.0) / 0.9);
    let relief = octaves.hi * (1.0 - octaves.hi_unresolved) * fine_resolved;
    let cloud_base = max(mix(solver_geometry.r, min(solver_geometry.r, 0.5), wm.y), 0.2);
    let low_depth = (wm.x * 1.6 + wm.y * (0.45 + 0.35 * (closed_lanes - 0.4)) + wm.z * (1.0 + 0.8 * core)
        + wm.w * (0.6 + 1.9 * core) + wc * 2.0) * sqrt(scale);
    let low_top = cloud_base + max(low_depth * (1.0 + 0.12 * relief), 0.3);
    // Deep cloud: congestus above the boundary layer by default; frontal and
    // tropical shields at 45-80 % of the tropopause with their thickness;
    // convective clusters 65-100 % with their cores, overshooting in towers.
    let shield = mix(0.45, 0.8, smooth_step(0.4, 2.8, synoptic.tpl.thick)) * tropopause;
    let towers = (0.65 + 0.35 * core + 0.012 * relief) * tropopause;
    var deep_top = low_top + 2.0 * scale;
    deep_top = mix(deep_top, towers, max(wc, storm_hint) * (1.0 - env));
    deep_top = mix(deep_top, shield, env);
    deep_top = clamp(deep_top, low_top + 0.5, tropopause * 1.05);
    // Cirrus tops at the tropopause; outflow from towers spreads just below.
    let cirrus_top = max(tropopause, deep_top);
    return CsCloud(mass, vec4<f32>(cloud_base, low_top, deep_top, cirrus_top));
}

// Column mass and geometry for rendering and export: the solver's, blended
// toward the synthesized cloud by the synthesis strength. Strength 0 is exact.
fn cloud_synthesis_cloud(direction: vec3<f32>, footprint: f32) -> CsCloud {
    let solver = sample_weather_mass(direction);
    let solver_geometry = sample_weather_cube(weather_geometry_tex, direction);
    let strength = cs_strength();
    if (strength <= 0.0) { return CsCloud(solver, solver_geometry); }
    let synthesized = cs_synthesize(normalize(direction), max(footprint, 1.0e-6), solver, solver_geometry);
    return CsCloud(mix(solver, synthesized.mass, strength), mix(solver_geometry, synthesized.geometry, strength));
}

// The exported column: optical depth and families at the pixel; base and
// thickness from the pixel's layer geometry, mixed by the optical weights of
// the cloud at CS_HEIGHT_FOOTPRINT_KM (the solver field's filtered moments
// without synthesis). Mixed at the pixel, a hole in a resolved low deck showed
// the cirrus above it and the heights jumped by up to 12 km between
// neighbours. Clear columns get the heights of the cloud around them, so a
// height map interpolated at a cloud's edge does not drop to the ground.
fn cloud_column_sample_synthesized(direction: vec3<f32>, footprint: f32) -> CloudColumn {
    let cloud = cloud_synthesis_cloud(direction, footprint);
    var column = cloud_column_sample_cloud(direction, footprint, cloud.mass, cloud.geometry, false);
    var heights: vec2<f32>;
    if (cs_strength() > 0.0) {
        let wide = cloud_synthesis_cloud(direction,
            max(footprint, CS_HEIGHT_FOOTPRINT_KM / max(uniforms.planet_radius_km, 1.0)));
        // Small cumulus the wide cloud thresholds away keep their own height
        // instead of taking a trace of cirrus's. Pixel cirrus is left out: it
        // is what flips over the holes in a deck.
        let mass = wide.mass + CS_HEIGHT_PIXEL_SHARE * vec4<f32>(cloud.mass.rg, 0.0, 0.0);
        heights = cloud_layer_geometry(cloud.geometry, CloudLayers(
            mass.r * LOW_OPTICAL_WEIGHT, mass.g, mass.b * 0.28,
        )).yz;
    } else {
        heights = filtered_cloud_geometry(direction);
    }
    column.base_km = heights.x;
    column.thickness_km = heights.y;
    return column;
}
