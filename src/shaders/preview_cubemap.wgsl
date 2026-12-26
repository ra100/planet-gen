// Preview renderer: samples pre-computed height cubemap + applies biome pipeline.
// Height comes from the tectonic compute pipeline (plates.wgsl).
// Temperature, moisture, biomes computed per-pixel in fragment shader.

struct Uniforms {
    rotation: mat4x4<f32>,
    light_dir: vec3<f32>,
    ocean_level: f32,
    base_temp_c: f32,
    ocean_fraction: f32,
    axial_tilt_rad: f32,
    view_mode: u32,
    season: f32, // 0=winter, 0.5=equinox, 1=summer
    atmosphere_density: f32, // 0.0 = none, 1.0 = Earth-like (reserved)
    atmosphere_height: f32,  // shell cutoff in planet radii, 12 molecular scale heights
    height_scale: f32,       // normal map height exaggeration
    zoom: f32,               // viewport zoom (1.0 = default)
    pan_x: f32,              // viewport pan in NDC units
    pan_y: f32,
    cloud_coverage: f32,     // 0.0 = clear, 1.0 = overcast
    cloud_seed: u32,
    night_lights: f32,       // 0.0 = pristine, 1.0 = urbanized
    star_radius: f32,        // half the apparent size of the star, radians
    city_light_hue: f32,    // 0.0 = warm amber, 0.5 = white, 1.0 = cool blue
    show_ao: f32,           // 1.0 = enabled, 0.0 = disabled
    // Layer toggles (1.0 = enabled, 0.0 = disabled)
    show_water: f32,
    show_ice: f32,
    show_biomes: f32,
    show_clouds: f32,
    show_atmosphere_layer: f32,
    show_cities: f32,
    cloud_opacity: f32,    // 0.0 = transparent, 1.0 = full opacity
    // Historical name: selects persistent GPU wind/continentality textures;
    // zero uses the analytical fallback for no-wind cases.
    cloud_advection: f32,
    rotation_rate: f32,    // relative to Earth (1.0 = 24h day)
    atm_pressure: f32,     // atmospheric pressure in bar (1.0 = Earth)
    cloud_detail: f32,     // sub-texel cloud structure, 0 = solver field only
    lava_glow: f32,        // tectonic emission intensity (0.0-1.0)
    ring_inner: f32,       // ring inner radius (planet radii, 0 = disabled)
    ring_outer: f32,       // ring outer radius
    storm_size: f32,       // size of a giant's vortices (1 = natural)
    ring_opacity: f32,     // ring optical depth relative to Saturn's
    planet_radius_km: f32,
    show_cloud_shadows: f32,
    surface_seed: u32,
    cloud_thin_lift: f32,  // raises thin cloud optical depth, 0 = solver field
    // Rocky-world surface (rocky.wgsl); all zero renders the climate surface.
    rocky_gravity: f32,
    rocky_crater_age: f32, // Gyr
    rocky_erosion: f32,
    rocky_mare: f32,
    rocky_volcanism: f32,
    rocky_dichotomy: f32,
    rocky_lid: f32,
    rocky_airless: f32,
    rocky_dust: f32,
    rocky_water_ice: f32,
    rocky_insolation: f32, // relative to Earth
    rocky_regolith: f32,   // bare regolith instead of climate biomes
    rocky_ice: f32,        // water-ice crust instead of silicate regolith
    // Giant-planet cloud deck (giant.wgsl); zero envelope renders the surface.
    giant_envelope: f32,
    giant_ice: f32,
    giant_temperature: f32, // T_eff, K
    giant_bands: f32,
    giant_haze: f32,
    giant_storms: f32,
    giant_storm_strength: f32,
    haze: f32,             // global haze opacity, 1 = hides the ground
    haze_tint: f32,        // 0 = sulphuric acid, 1 = organic smog
    ozone: f32,            // ozone column relative to Earth's
    rayleigh: f32,         // molecular scattering per bar relative to Earth's air
    methane: f32,          // volume share of methane
    // Auroras (aurora.rs); zero strength draws none.
    aurora_strength: f32,
    aurora_pole_x: f32,    // magnetic north pole in the planet's frame
    aurora_pole_y: f32,
    aurora_pole_z: f32,
    aurora_inner_night: f32, // magnetic colatitudes of the oval's edges
    aurora_inner_noon: f32,
    aurora_outer_night: f32,
    aurora_outer_noon: f32,
    aurora_base: f32,      // height of the lower edge, planet radii
    aurora_scale: f32,     // height over which the glow fades, planet radii
    aurora_top: f32,       // radius of the highest glow
    aurora_oxygen: f32,
    aurora_nitrogen: f32,
    aurora_hydrogen: f32,
    aurora_patchy: f32,    // 1 = no global field, patches instead of ovals
    cloud_column_margin: f32, // pixels that the cloud columns reach beyond each edge of the view
    camera_distance: f32,  // from the planet's centre in its radii, 0 = infinitely far
    star_red: f32,         // colour of the starlight, times the exposure
    star_green: f32,
    star_blue: f32,
    air_refraction: f32,   // angle by which the air bends a ray that grazes the ground
    star_glare: f32,       // light that the lens scatters around the star, 0 = none
    high_layers: array<AirLayer, 4>,
}

// A thin shell high in the air (air_layers.rs), lengths in planet radii.
struct AirLayer {
    radius: f32,
    spread: f32,        // standard deviation of the density around `radius`
    depth: f32,         // vertical optical depth
    asymmetry: f32,
    color: vec3<f32>,
    glow: f32,          // own light at night, seen from above
    from_latitude: f32, // sine of the latitude where it starts
    hemisphere: f32,    // 1 north, -1 south, 0 everywhere
    waves: f32,
    padding: f32,
}

const CLOUD_RAY_SAMPLES: u32 = 8u;
// The view this pipeline draws: 0 is the lit planet, the others are map and
// debug views. `PreviewRenderer` compiles one pipeline per view and sets this,
// so each contains only its own code. One shader for all views took the NVIDIA
// driver 27 s, and a browser kills its GPU process at about 30.
const VIEW: u32 = 0u;
// Parts of the lit planet that a pipeline can leave out to compile faster.
// `PreviewRenderer` sets them false for the picture it shows until the
// complete pipeline is ready.
const WITH_CLOUDS: bool = true;
// The clouds are synthesized ones, read from the columns of the view, instead
// of the solver's field.
const WITH_CLOUD_COLUMNS: bool = true;
const WITH_GIANT: bool = true;
const WITH_ROCK: bool = true;
const WITH_HAZE: bool = true;
const WITH_RINGS: bool = true;
const WITH_AURORA: bool = true;
const WITH_HIGH_LAYERS: bool = true;

@group(0) @binding(0) var<uniform> uniforms: Uniforms;
@group(0) @binding(1) var height_tex: texture_cube<f32>;
@group(0) @binding(2) var height_sampler: sampler;
@group(0) @binding(3) var cloud_tex: texture_cube<f32>;
@group(0) @binding(4) var weather_mass_tex: texture_cube<f32>;
@group(0) @binding(5) var weather_geometry_tex: texture_cube<f32>;
// Synoptic systems and strength for cloud_synthesis.wgsl (zeroed: solver field).
@group(0) @binding(7) var<uniform> cloud_synthesis: CloudSynthesisData;

// Light-scattering tables for the current air (atmosphere.rs), texel centres
// from 0 to 1: sunlight, multiply scattered light, skylight on the ground.
@group(0) @binding(8) var air_transmittance_tex: texture_2d<f32>;
@group(0) @binding(9) var air_multiple_scattering_tex: texture_2d<f32>;
@group(0) @binding(10) var air_skylight_tex: texture_2d<f32>;
// Rivers, glacier ice and lakes (rivers.rs, water_edges.wgsl).
@group(0) @binding(11) var river_tex: texture_cube<f32>;

// Plates of the terrain (plate_motion.wgsl).
@group(0) @binding(6) var<storage, read> plate_motion: PlateMotion;

// History features (sutures, arcs, rifts) as thin colored lines; alpha in w.
fn plate_history_lines(pos: vec3<f32>, zoom: f32) -> vec4<f32> {
    if (!plate_has_history()) {
        return vec4<f32>(0.0);
    }
    let counts = plate_motion.plates[plate_motion.count].center;
    let seeds = bitcast<u32>(counts.x);
    let features = bitcast<u32>(counts.y);
    let base = plate_motion.count + 1u + seeds;
    let half_width = 0.006 / zoom;
    var color = vec4<f32>(0.0);
    for (var f = 0u; f < features; f++) {
        let shape = plate_motion.plates[base + 2u * f];
        let a = shape.center;
        let b = shape.omega;
        let n_raw = cross(a, b);
        if (length(n_raw) < 0.000001) { continue; }
        let n = normalize(n_raw);
        let q = pos - n * dot(pos, n);
        if (dot(cross(a, q), n) < 0.0 || dot(cross(q, b), n) < 0.0) { continue; }
        let coverage = 1.0 - smooth_step(half_width, half_width * 1.8, abs(dot(pos, n)));
        if (coverage * 0.75 <= color.w) { continue; }
        let kind = u32(shape.plate_type + 0.5);
        var tint = vec3<f32>(0.75, 0.35, 1.0); // suture
        if (kind == 1u) { tint = vec3<f32>(1.0, 0.55, 0.1); } // arc
        if (kind == 2u) { tint = vec3<f32>(0.1, 0.9, 0.7); }  // rift
        color = vec4<f32>(tint, coverage * 0.75);
    }
    return color;
}

// Heat of the mantle below: blue where rock sinks, red where it rises.
fn mantle_heat_tint(pos: vec3<f32>) -> vec3<f32> {
    let seeds = bitcast<u32>(plate_motion.plates[plate_motion.count].center.x);
    var heat = 0.0;
    var weight = 0.0;
    for (var k = 0u; k < seeds; k++) {
        let seed = plate_motion.plates[plate_motion.count + 1u + k];
        let w = exp((dot(pos, seed.center) - 1.0) / 0.02);
        heat += w * seed.omega.x;
        weight += w;
    }
    heat /= max(weight, 1.0e-12);
    let hot = mix(vec3<f32>(0.42, 0.24, 0.30), vec3<f32>(0.95, 0.38, 0.12), smooth_step(0.0, 0.9, heat));
    return mix(hot, vec3<f32>(0.10, 0.22, 0.55), smooth_step(0.0, 0.6, -heat));
}

// Dots on the plume volcanoes, smaller with age.
fn plume_dots(pos: vec3<f32>, size: f32) -> f32 {
    let head = plate_motion.plates[plate_motion.count].center;
    let base = plate_motion.count + 1u + bitcast<u32>(head.x) + 2u * bitcast<u32>(head.y);
    var coverage = 0.0;
    for (var v = 0u; v < plume_volcano_count(); v++) {
        let volcano = plate_motion.plates[base + v];
        let radius = size * volcano.plate_type;
        coverage = max(coverage,
            1.0 - smooth_step(radius, radius * 1.4, length(pos - volcano.center)));
    }
    return coverage;
}

fn plate_tint(index: u32) -> vec3<f32> {
    let h = plate_pcg_hash(index * 2654435761u + 97u);
    return vec3<f32>(
        f32(h & 0xFFu),
        f32((h >> 8u) & 0xFFu),
        f32((h >> 16u) & 0xFFu)
    ) / 255.0;
}

// Coverage of a velocity arrow glyph at pos. Arrows sit on a cube-face grid so
// they stay evenly spread without a lat/long pole pinch; each arrow shows the
// owning plate's local velocity cross(omega, cell_center).
fn plate_arrow_coverage(pos: vec3<f32>, cells_per_face: f32) -> f32 {
    let a = abs(pos);
    let major = max(a.x, max(a.y, a.z));
    let on_cube = pos / major;
    let snapped = (floor((on_cube * 0.5 + 0.5) * cells_per_face) + 0.5) / cells_per_face * 2.0 - 1.0;
    // Keep the dominant axis on the face plane; snap only the in-face axes.
    let keep = vec3<f32>(
        select(0.0, 1.0, a.x >= major),
        select(0.0, 1.0, a.y >= major && a.x < major),
        select(0.0, 1.0, a.z >= major && a.x < major && a.y < major)
    );
    let center = normalize(mix(snapped, sign(on_cube), keep));

    let pair = plate_nearest_pair(plate_warp_position(center));
    let velocity = cross(plate_motion.plates[pair.a].omega, center);
    let speed = length(velocity);
    let cell = 1.6 / cells_per_face;
    let d = pos - center;
    let width = cell * 0.045;

    if (speed <= 1e-6 || plate_motion.max_speed <= 1e-6) {
        // Stationary plate: a dot instead of an arrow.
        return 1.0 - smooth_step(width * 1.2, width * 2.0, length(d));
    }

    let dir = velocity / speed;
    let half_len = cell * 0.42 * (0.3 + 0.7 * clamp(speed / plate_motion.max_speed, 0.0, 1.0));
    let along = dot(d, dir);
    let across = length(d - dir * along);
    let head_len = min(half_len * 0.7, cell * 0.16);

    var reach = -1.0;
    if (along >= -half_len && along <= half_len - head_len) {
        reach = width;
    } else if (along > half_len - head_len && along <= half_len) {
        reach = (half_len - along) / head_len * width * 3.2;
    }
    if (reach <= 0.0) {
        return 0.0;
    }
    return 1.0 - smooth_step(reach * 0.75, reach, across);
}

// Fine terrain where the camera looks (terrain_detail.rs): the level's tiles
// per face side (0 = none), then per tile its atlas slot plus one, or 0.
struct TerrainPages {
    tiles: u32,
    slots: array<u32>,
}
@group(0) @binding(12) var detail_tex: texture_2d<f32>;
@group(0) @binding(13) var<storage, read> terrain_pages: TerrainPages;
// The view's synthesized cloud columns, drawn beforehand by fs_cloud_columns.
@group(0) @binding(14) var cloud_column_depth_tex: texture_2d<f32>;
@group(0) @binding(15) var cloud_column_heights_tex: texture_2d<f32>;

const DETAIL_TILE_POINTS: f32 = 256.0;

// Height points along a cube face where the camera looks.
fn surface_resolution() -> f32 {
    if (terrain_pages.tiles > 0u) {
        return f32(terrain_pages.tiles) * (DETAIL_TILE_POINTS - 1.0);
    }
    return f32(textureDimensions(height_tex).x);
}

// The cube face that a direction points through, and its axes.
struct CubeSide {
    face: u32,
    normal: vec3<f32>,
    axis_u: vec3<f32>,
    axis_v: vec3<f32>,
}

fn cube_side(p: vec3<f32>) -> CubeSide {
    let a = abs(p);
    let down = vec3<f32>(0.0, -1.0, 0.0);
    if (a.x >= a.y && a.x >= a.z) {
        let along = select(-1.0, 1.0, p.x >= 0.0);
        return CubeSide(select(1u, 0u, p.x >= 0.0), vec3<f32>(along, 0.0, 0.0),
            vec3<f32>(0.0, 0.0, -along), down);
    }
    if (a.y >= a.z) {
        let along = select(-1.0, 1.0, p.y >= 0.0);
        return CubeSide(select(3u, 2u, p.y >= 0.0), vec3<f32>(0.0, along, 0.0),
            vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 0.0, along));
    }
    let along = select(-1.0, 1.0, p.z >= 0.0);
    return CubeSide(select(5u, 4u, p.z >= 0.0), vec3<f32>(0.0, 0.0, along),
        vec3<f32>(along, 0.0, 0.0), down);
}

// The river map at a place (water_edges.wgsl).
fn sample_river(direction: vec3<f32>) -> vec4<f32> {
    let near = textureSampleLevel(river_tex, height_sampler, direction, 0.0);
    // Most of a planet has no river or lake around.
    if (all(near == vec4<f32>(0.0))) { return near; }
    let side = cube_side(direction);
    let res = f32(textureDimensions(river_tex).x);
    let face_uv = vec2<f32>(dot(direction, side.axis_u), dot(direction, side.axis_v))
        / dot(direction, side.normal);
    let texel = (face_uv * 0.5 + 0.5) * res - 0.5;
    let base = floor(texel);
    let weights = water_weights(texel - base);
    // One filtered tap between the two middle texels, one on each outer texel.
    let middle = weights[1] + weights[2];
    let tap_weight = array<vec2<f32>, 3>(weights[0], middle, weights[3]);
    let tap_place = array<vec2<f32>, 3>(vec2<f32>(-0.5), 0.5 + weights[2] / middle, vec2<f32>(2.5));
    var sum = vec4<f32>(0.0);
    for (var j = 0; j < 3; j++) {
        for (var i = 0; i < 3; i++) {
            let at = (base + vec2<f32>(tap_place[i].x, tap_place[j].y)) / res * 2.0 - 1.0;
            sum += tap_weight[i].x * tap_weight[j].y * textureSampleLevel(river_tex, height_sampler,
                side.normal + side.axis_u * at.x + side.axis_v * at.y, 0.0);
        }
    }
    return clamp(sum, vec4<f32>(0.0), vec4<f32>(1.0));
}

// Positive cubic B-spline weights remove bilinear grid creases without
// ringing at coasts. Four filtered taps reconstruct the 4x4 neighborhood;
// directions outside the current face sample the adjoining cube face.
fn sample_surface_height(direction: vec3<f32>) -> f32 {
    let p = normalize(direction);
    let side = cube_side(p);
    let face_normal = side.normal;
    let axis_u = side.axis_u;
    let axis_v = side.axis_v;
    let face = side.face;
    let res = f32(textureDimensions(height_tex).x);
    let face_uv = vec2<f32>(dot(p, axis_u), dot(p, axis_v)) / dot(p, face_normal);
    let tiles = terrain_pages.tiles;
    if (tiles > 0u) {
        // Tiles are as fine as the pixels, so linear filtering suffices.
        // Neighbours share their edge points, so no tile needs a border.
        let place = clamp(face_uv * 0.5 + 0.5, vec2<f32>(0.0), vec2<f32>(1.0)) * f32(tiles);
        let tile = min(vec2<u32>(place), vec2<u32>(tiles - 1u));
        let slot = terrain_pages.slots[(face * tiles + tile.y) * tiles + tile.x];
        if (slot > 0u) {
            let atlas = vec2<f32>(textureDimensions(detail_tex));
            let columns = u32(atlas.x / DETAIL_TILE_POINTS);
            let origin = vec2<f32>(vec2<u32>((slot - 1u) % columns, (slot - 1u) / columns));
            let inside = (place - vec2<f32>(tile)) * (DETAIL_TILE_POINTS - 1.0) + 0.5;
            return textureSampleLevel(detail_tex, height_sampler,
                (origin * DETAIL_TILE_POINTS + inside) / atlas, 0.0).r;
        }
    }
    let texel = (face_uv * 0.5 + 0.5) * res - 0.5;
    let base = floor(texel);
    let f = fract(texel);
    let w0 = (vec2<f32>(1.0) - f) * (vec2<f32>(1.0) - f) * (vec2<f32>(1.0) - f) / 6.0;
    let w1 = (3.0 * f * f * f - 6.0 * f * f + 4.0) / 6.0;
    let w2 = (-3.0 * f * f * f + 3.0 * f * f + 3.0 * f + 1.0) / 6.0;
    let w3 = f * f * f / 6.0;
    let low_weight = w0 + w1;
    let high_weight = w2 + w3;
    let low = ((base - 1.0 + w1 / low_weight + 0.5) / res) * 2.0 - 1.0;
    let high = ((base + 1.0 + w3 / high_weight + 0.5) / res) * 2.0 - 1.0;
    let h00 = textureSampleLevel(height_tex, height_sampler, face_normal + axis_u * low.x + axis_v * low.y, 0.0).r;
    let h10 = textureSampleLevel(height_tex, height_sampler, face_normal + axis_u * high.x + axis_v * low.y, 0.0).r;
    let h01 = textureSampleLevel(height_tex, height_sampler, face_normal + axis_u * low.x + axis_v * high.y, 0.0).r;
    let h11 = textureSampleLevel(height_tex, height_sampler, face_normal + axis_u * high.x + axis_v * high.y, 0.0).r;
    return mix(mix(h00, h10, high_weight.x), mix(h01, h11, high_weight.x), high_weight.y);
}

// Sample wind+continentality cubemap: RGBA = (wind.x, wind.y, wind.z, continentality)
fn sample_wind_cont(dir: vec3<f32>) -> vec4<f32> {
    return textureSample(cloud_tex, height_sampler, dir);
}

// Sample pressure-derived 3D wind vector from cubemap
fn sample_wind_field(dir: vec3<f32>) -> vec3<f32> {
    return textureSample(cloud_tex, height_sampler, dir).xyz;
}

struct WindTangent {
    direction: vec3<f32>,
    magnitude: f32,
}

fn tangent_basis(direction: vec3<f32>) -> mat2x3<f32> {
    let reference = select(
        vec3<f32>(0.0, 1.0, 0.0),
        vec3<f32>(1.0, 0.0, 0.0),
        abs(direction.y) > 0.9,
    );
    let first = cross(reference, direction);
    let first_length = max(length(first), 1.0e-6);
    let tangent_x = first / first_length;
    return mat2x3<f32>(tangent_x, cross(direction, tangent_x));
}

// Uses GPU-computed pressure wind when available, falling back to analytical flow.
// The magnitude is preserved for cloud-detail filtering; callers needing only direction
// should use sample_wind_tangent.
fn sample_wind_tangent_data(sphere_pos: vec3<f32>) -> WindTangent {
    if (uniforms.cloud_advection > 0.5) {
        let basis = tangent_basis(sphere_pos);
        let t1 = basis[0];
        let t2 = basis[1];
        let r = 0.05; // ~320km blur radius
        let w = sample_wind_field(sphere_pos) * 2.0
              + sample_wind_field(normalize(sphere_pos + (t1 + t2) * r))
              + sample_wind_field(normalize(sphere_pos - (t1 + t2) * r));
        let tangent = w - sphere_pos * dot(w, sphere_pos);
        let speed = length(tangent);
        if (speed > 0.003) { return WindTangent(tangent / speed, speed * 0.25); }
    }
    let tilt = uniforms.axial_tilt_rad;
    let tilted_y = sphere_pos.y * cos(tilt) + sphere_pos.z * sin(tilt);
    let lat = asin(clamp(tilted_y, -1.0, 1.0));
    return WindTangent(wind_direction_at(sphere_pos, lat), 0.0);
}

fn sample_wind_tangent(sphere_pos: vec3<f32>) -> vec3<f32> {
    return sample_wind_tangent_data(sphere_pos).direction;
}

// Sample continentality (0=coast, 1=deep interior) from cubemap alpha
fn sample_continentality(dir: vec3<f32>) -> f32 {
    return textureSample(cloud_tex, height_sampler, dir).a;
}

// Wide-blur continentality for climate-scale effects (clouds, monsoon).
// Averages over ~350km radius to prevent cloud edges from tracing fine coastline detail.
// Uses tangent-plane diagonal offsets per cubemap blur best practice.
fn sample_continentality_wide(pos: vec3<f32>) -> f32 {
    var up_ref = vec3<f32>(0.0, 1.0, 0.0);
    if (abs(pos.y) > 0.95) { up_ref = vec3<f32>(1.0, 0.0, 0.0); }
    let t1 = normalize(cross(up_ref, pos));
    let t2 = normalize(cross(pos, t1));
    let r = 0.06; // ~350km on Earth-sized sphere
    return (sample_continentality(pos)
          + sample_continentality(normalize(pos + (t1 + t2) * r))
          + sample_continentality(normalize(pos + (t1 - t2) * r))
          + sample_continentality(normalize(pos - (t1 - t2) * r))
          + sample_continentality(normalize(pos - (t1 + t2) * r))) * 0.2;
}


struct VertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

// Colour of the starlight; the Sun's is the shader's white.
const SUNLIGHT: vec3<f32> = vec3<f32>(1.0, 0.98, 0.96);

fn star_color() -> vec3<f32> {
    return vec3<f32>(uniforms.star_red, uniforms.star_green, uniforms.star_blue);
}

fn smooth_step(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = clamp((x - edge0) / (edge1 - edge0), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

@vertex
fn vs_main(@builtin(vertex_index) idx: u32) -> VertexOutput {
    var out: VertexOutput;
    let x = f32(i32(idx) / 2) * 4.0 - 1.0;
    let y = f32(i32(idx) % 2) * 4.0 - 1.0;
    out.position = vec4<f32>(x, y, 0.0, 1.0);
    out.uv = vec2<f32>(x, -y) * 0.5 + 0.5;
    return out;
}

// ---- Camera ----
// Everything below draws what a ray along -z meets, starting far above the
// planet, at `ndc` in planet radii from its middle. For a camera at a distance
// each pixel gets a frame of its own, turned so that its ray runs that way.

// Turns the frame of this pixel's ray into the planet's.
var<private> eye_rotation: mat4x4<f32>;
// Direction of the star in that frame.
var<private> eye_sun: vec3<f32>;

struct Look {
    ndc: vec2<f32>,
    // Place in the picture, 1 at the planet's edge.
    picture: vec2<f32>,
    // Height of the camera on the ray; the ray points into the sky if it is
    // not above the ray's closest point to the planet.
    camera_z: f32,
    // Angle that one unit of the picture spans.
    scale: f32,
}

// Tangent of half the planet's apparent size. The sky of a far camera, whose
// rays are parallel, is the one ten radii away.
fn planet_edge_tangent() -> f32 {
    let distance = select(uniforms.camera_distance, 10.0, uniforms.camera_distance <= 0.0);
    return 1.0 / sqrt(max(distance * distance - 1.0, 1.0e-6));
}

// Axes of the smallest turn that takes the z axis to `toward`.
fn turned_axes(toward: vec3<f32>) -> mat3x3<f32> {
    let share = 1.0 / max(1.0 + toward.z, 1.0e-6);
    let mixed = -toward.x * toward.y * share;
    return mat3x3<f32>(
        vec3<f32>(1.0 - toward.x * toward.x * share, mixed, -toward.x),
        vec3<f32>(mixed, 1.0 - toward.y * toward.y * share, -toward.y),
        toward,
    );
}

// Where the picture's middle points, and the camera's axes there: right, down
// and back.
fn camera_axes() -> mat3x3<f32> {
    let aim = -vec2<f32>(uniforms.pan_x, uniforms.pan_y) / uniforms.zoom * planet_edge_tangent();
    return turned_axes(normalize(vec3<f32>(-aim, 1.0)));
}

fn camera_scale() -> f32 {
    let tangent = planet_edge_tangent();
    let aim = vec2<f32>(uniforms.pan_x, uniforms.pan_y) / uniforms.zoom * tangent;
    return tangent / sqrt(1.0 + dot(aim, aim));
}

// Aims the frame at the pixel at `uv` and returns its ray.
fn look(uv: vec2<f32>) -> Look {
    let pan = vec2<f32>(uniforms.pan_x, uniforms.pan_y);
    let picture = ((uv - 0.5) * 2.0 / 0.85 - pan) / uniforms.zoom;
    if (uniforms.camera_distance <= 0.0) {
        eye_rotation = uniforms.rotation;
        eye_sun = normalize(uniforms.light_dir);
        return Look(picture, picture, 1.0e6, 1.0);
    }
    let scale = camera_scale();
    let offset = (picture + pan / uniforms.zoom) * scale;
    let ray = normalize(camera_axes() * vec3<f32>(offset, -1.0));
    let frame = turned_axes(-ray);
    eye_rotation = uniforms.rotation * mat4x4<f32>(vec4<f32>(frame[0], 0.0), vec4<f32>(frame[1], 0.0),
        vec4<f32>(frame[2], 0.0), vec4<f32>(0.0, 0.0, 0.0, 1.0));
    eye_sun = normalize(uniforms.light_dir) * frame;
    return Look(uniforms.camera_distance * ray.xy, picture, -uniforms.camera_distance * ray.z, scale);
}

// Place in the picture of a point given in the planet's frame.
fn picture_place(point: vec3<f32>) -> vec2<f32> {
    let view = (vec4<f32>(point, 0.0) * uniforms.rotation).xyz;
    if (uniforms.camera_distance <= 0.0) { return view.xy; }
    let seen = (view - vec3<f32>(0.0, 0.0, uniforms.camera_distance)) * camera_axes();
    return seen.xy / max(-seen.z, 1.0e-3) / camera_scale()
        - vec2<f32>(uniforms.pan_x, uniforms.pan_y) / uniforms.zoom;
}

// The camera in the planet's frame.
fn camera_place() -> vec3<f32> {
    return uniforms.rotation[2].xyz * uniforms.camera_distance;
}

// Size of a pixel in planet radii where the ray `eye` meets the ground, or
// passes the planet. `picture_pixel` is its size in the picture.
fn ground_pixel(eye: Look, picture_pixel: f32) -> f32 {
    let distance = eye.camera_z - sqrt(max(1.0 - dot(eye.ndc, eye.ndc), 0.0));
    return picture_pixel * eye.scale * max(distance, 1.0e-3);
}

// ---- Ray-marched atmosphere ----

struct ScatterResult {
    in_scatter: vec3<f32>,
    transmittance: vec3<f32>,
}

// Shared incident illumination/exposure for surface and participating media.
const SUN_IRRADIANCE: f32 = 3.14159;
// Dense clouds are drawn about 2.7 times as bright as a white surface under
// SUN_IRRADIANCE, so the tonemapped view keeps them white. Ground and air
// follow part of the way on worlds with air; otherwise the air is too faint
// for its clouds, which then look yellow through it instead of blue.
const CLOUD_IRRADIANCE: f32 = 2.31;
const AIR_EXPOSURE: f32 = 1.5;

fn sun_irradiance() -> f32 {
    return SUN_IRRADIANCE * mix(1.0, AIR_EXPOSURE, select(0.0, clamp(uniforms.atmosphere_density, 0.0, 1.0), has_visible_air()));
}

// Henyey-Greenstein phase function for Mie scattering.
// g > 0: strong forward scattering (bright glow around sun).
fn henyey_greenstein(cos_theta: f32, g: f32) -> f32 {
    let g2 = g * g;
    return (1.0 - g2) / (4.0 * 3.14159 * pow(1.0 + g2 - 2.0 * g * cos_theta, 1.5));
}

// Coefficients are per planet-radius distance; density is relative surface pressure.
fn atmosphere_scale_height() -> f32 {
    return max(uniforms.atmosphere_height / 12.0, 1.0e-6);
}

// Red light lost in methane, per km at 1 bar (`METHANE` in atmosphere.rs).
const METHANE_ABSORPTION: vec3<f32> = vec3<f32>(0.061, 0.019, 0.0028);

fn atmosphere_extinction(pos: vec3<f32>) -> vec3<f32> {
    let altitude = max(length(pos) - 1.0, 0.0);
    let scale_h = atmosphere_scale_height();
    let molecular = exp(-altitude / scale_h);
    let aerosol = exp(-altitude / (scale_h * 0.15));
    var extinction = ((vec3<f32>(0.005802, 0.013558, 0.033100) * uniforms.rayleigh
        + METHANE_ABSORPTION * uniforms.methane) * molecular
        + vec3<f32>(0.004440) * aerosol)
        * max(uniforms.atmosphere_density, 0.0) * max(uniforms.planet_radius_km, 1.0);
    // Ozone absorbs orange light 25 km up and keeps twilight blue.
    let ozone_layer = max(1.0 - abs(altitude / scale_h - 3.125) / 1.875, 0.0);
    extinction += vec3<f32>(0.002620, 0.001881, 0.000230) * uniforms.ozone * ozone_layer * 8.0 / scale_h;
    if (uniforms.rocky_dust > 0.0) {
        extinction += dust_extinction(altitude) * (vec3<f32>(1.0) - DUST_ALBEDO * DUST_FORWARD);
    }
    return extinction;
}

// Suspended dust (Mars): vertical optical depth 0.25 in a clear season,
// mixed through the gas scale height; grains scatter red and absorb blue
// (single-scattering albedo after Wolff et al. 2009) with a forward-peaked
// phase function, g ~0.65. Delta-M scaling (f = g²) folds the forward peak
// into the direct beam, so the ground stays lit through the haze as on
// Mars. Per planet-radius path length.
const DUST_OPTICAL_DEPTH: f32 = 0.25;
const DUST_ALBEDO: vec3<f32> = vec3<f32>(0.97, 0.90, 0.68);
const DUST_FORWARD: f32 = 0.4225;
const DUST_ASYMMETRY: f32 = 0.395;

fn dust_extinction(altitude: f32) -> f32 {
    let scale_h = atmosphere_scale_height();
    return uniforms.rocky_dust * DUST_OPTICAL_DEPTH / scale_h * exp(-altitude / scale_h);
}

fn has_visible_air() -> bool {
    return uniforms.atmosphere_density > 0.001 && uniforms.show_atmosphere_layer >= 0.5
        && uniforms.atmosphere_height > 0.0;
}

fn sample_air_table(table: texture_2d<f32>, place: vec2<f32>) -> vec3<f32> {
    let size = vec2<f32>(textureDimensions(table));
    let uv = (clamp(place, vec2<f32>(0.0), vec2<f32>(1.0)) * (size - 1.0) + 0.5) / size;
    return textureSampleLevel(table, height_sampler, uv, 0.0).rgb;
}

// Part of the star's disk above a horizon that lies `depression` below level,
// where the disk's middle stands at the sine `elevation`.
fn star_above_horizon(elevation: f32, depression: f32) -> f32 {
    return clamp((elevation + depression) / (2.0 * max(uniforms.star_radius, 1.0e-5)) + 0.5, 0.0, 1.0);
}

// Mean cosine between a surface and the part of the star's disk that it faces.
fn star_cosine(cosine: f32) -> f32 {
    let half_disk = uniforms.star_radius;
    return select(max(0.5 * (cosine + half_disk), 0.0), cosine, cosine > half_disk);
}

fn atmosphere_sun_transmittance(pos: vec3<f32>, sun: vec3<f32>) -> vec3<f32> {
    if (!has_visible_air()) {
        let r = max(length(pos), 1.0);
        return vec3<f32>(star_above_horizon(dot(pos, sun) / r, sqrt(max(1.0 - 1.0 / (r * r), 0.0))));
    }
    let radius = max(length(pos), 1.0);
    let top = 1.0 + uniforms.atmosphere_height;
    let altitude = min(radius - 1.0, uniforms.atmosphere_height);
    let mu = dot(pos, sun) / radius;
    let horizon = sqrt(altitude * (2.0 + altitude));
    let tangent = sqrt(uniforms.atmosphere_height * (2.0 + uniforms.atmosphere_height));
    let disk = star_above_horizon(mu, horizon / radius);
    let shell = max(top * top - radius * radius * (1.0 - mu * mu), 0.0);
    let nearest = uniforms.atmosphere_height - altitude;
    let distance = max(sqrt(shell) - radius * mu, 0.0);
    let across = (distance - nearest) / max(horizon + tangent - nearest, 1.0e-6);
    return disk * sample_air_table(air_transmittance_tex, vec2<f32>(across, horizon / tangent));
}

// Irradiance of the whole sky on level ground, relative to the sunlight above
// the air.
fn atmosphere_skylight(sun_elevation_sine: f32) -> vec3<f32> {
    return sample_air_table(air_skylight_tex, vec2<f32>((sun_elevation_sine + 0.25) / 1.25, 0.0));
}

fn atmosphere_segment(pos: vec3<f32>, distance: f32, sun: vec3<f32>) -> ScatterResult {
    var result = ScatterResult(vec3<f32>(0.0), vec3<f32>(1.0));
    if (!has_visible_air() || length(pos) < 1.0
        || length(pos) > 1.0 + uniforms.atmosphere_height) { return result; }
    let altitude = max(length(pos) - 1.0, 0.0);
    let scale_h = atmosphere_scale_height();
    let factor = uniforms.atmosphere_density * max(uniforms.planet_radius_km, 1.0);
    let beta_r = vec3<f32>(0.005802, 0.013558, 0.033100) * uniforms.rayleigh * factor * exp(-altitude / scale_h);
    let beta_m = vec3<f32>(0.003996) * factor * exp(-altitude / (scale_h * 0.15));
    let extinction = atmosphere_extinction(pos);
    let cos_theta = -sun.z;
    var scattering = beta_r * (0.0596831 * (1.0 + cos_theta * cos_theta))
        + beta_m * henyey_greenstein(cos_theta, 0.76);
    var total_scattering = beta_r + beta_m;
    if (uniforms.rocky_dust > 0.0) {
        let dust = DUST_ALBEDO * (1.0 - DUST_FORWARD) * dust_extinction(altitude);
        scattering += dust * henyey_greenstein(cos_theta, DUST_ASYMMETRY);
        total_scattering += dust;
    }
    // Light that was scattered or reflected before arrives from everywhere.
    let ambient = sample_air_table(air_multiple_scattering_tex, vec2<f32>(
        0.5 * dot(normalize(pos), sun) + 0.5, sqrt(altitude / uniforms.atmosphere_height)));
    let source = (scattering * atmosphere_sun_transmittance(pos, sun) + total_scattering * ambient) * star_color() * sun_irradiance();
    result.transmittance = exp(-extinction * abs(distance));
    result.in_scatter = source / max(extinction, vec3<f32>(1.0e-8)) * (vec3<f32>(1.0) - result.transmittance);
    return result;
}

// Where step edge `t` of a ray lies between its ends, crowded toward the
// densest air: the far end on the disk, the near end behind the limb's clouds,
// the middle of a ray that passes the limb.
fn air_step_edge(t: f32, z_start: f32, z_end: f32) -> f32 {
    if (z_end >= 0.0) { return 1.0 - (1.0 - t) * (1.0 - t); }
    if (z_start <= 0.0) { return t * t; }
    let from_middle = 2.0 * t - 1.0;
    return 0.5 + 0.5 * from_middle * (0.3 + 0.7 * from_middle * from_middle);
}

fn ray_march_atmosphere(ndc: vec2<f32>, z_start: f32, z_end: f32, sun_dir: vec3<f32>) -> ScatterResult {
    var result = ScatterResult(vec3<f32>(0.0), vec3<f32>(1.0));
    let span = max(z_start - z_end, 0.0);
    for (var i = 0u; i < 16u; i++) {
        let start_t = air_step_edge(f32(i) / 16.0, z_start, z_end);
        let end_t = air_step_edge(f32(i + 1u) / 16.0, z_start, z_end);
        let segment = atmosphere_segment(vec3<f32>(ndc, z_start - (start_t + end_t) * span * 0.5), (end_t - start_t) * span, sun_dir);
        result.in_scatter += result.transmittance * segment.in_scatter;
        result.transmittance *= segment.transmittance;
    }
    return result;
}

// ---- Sub-texel cloud detail (preview only) ----
// The weather field resolves clouds at one texel (~26 km on Earth at 384)
// and its normalized condensate renders as thin gray veils. Real liquid
// clouds are optically thick (tau ~ 10-100) and cover only part of such an
// area: thin columns are broken cumulus, thick ones closed decks. Detail
// maps the solver's column optical depth to a physical one, shades it with
// two-stream reflectance and, like the Blender bridge, lets multi-octave
// Worley billows erode thin columns and margins while thick cores keep the
// solver's own structure. Ice keeps the solver's swirls; real sheets gain
// depth. Detail only scales existing condensate: empty weather stays empty,
// the pattern never depends on the cloud seed, and `cloud_detail` = 0
// renders the solver field unchanged. Export never uses this path.
const CLOUD_DETAIL_CELL_TEXELS: f32 = 2.0;
// Column optical depth below which liquid stays clear, and the depth above
// which billows no longer erode it (the bridge's 0-1 thickness window).
const CLOUD_CONTRAST_LOW: f32 = 0.05;
const CLOUD_CONTRAST_HIGH: f32 = 0.35;
// Physical optical depth per unit of solver depth above the clear level: a
// 0.35 solver column becomes tau ~11, a typical stratocumulus deck, while
// CLOUD_DEPTH_POWER keeps thin ripples translucent. A flat gain this high
// merged the solver's fine ripples into dense white blocks.
const CLOUD_DEPTH_GAIN: f32 = 36.0;
// Two-stream diffusion with asymmetry g = 0.85: a non-absorbing layer of
// optical depth tau reflects R = a tau / (1 + a tau), a = (1 - g) / 2, and
// diffusely transmits 1 - R. The compositor's Beer-Lambert segment then needs
// tau' = ln(1 + a tau), so thin cloud stays translucent and brightness keeps
// following the solver's condensate instead of clipping to flat white.
const CLOUD_DIFFUSION: f32 = 0.075;
// Largest share of a column's thickness that billows can erode.
const CLOUD_EROSION: f32 = 0.2;
// Inverted Worley F1 mean for unit jitter, and the p5-p95 range of the
// summed billows (shared with the Blender bridge), mapped to 0-1.
const CLOUD_BILLOW_MEAN: f32 = 0.48;
const CLOUD_BILLOW_RANGE: vec2<f32> = vec2<f32>(0.31, 0.65);
// Ice column optical depth over which a real cirrus sheet or anvil forms,
// and its depth gain; fainter ice keeps the solver's value.
const CLOUD_ICE_SHEET: vec2<f32> = vec2<f32>(0.004, 0.04);
const CLOUD_ICE_GAIN: f32 = 1.6;
// Skylight on cloud tops relative to the direct beam's irradiance scale.
const CLOUD_SKYLIGHT: f32 = 0.24;
// Thin-column contrast: physical depth scales by thickness^power, so the
// haze between solver ripples stays faint while their cores turn bright.
const CLOUD_DEPTH_POWER: f32 = 0.6;
// Brightening and darkening of sunward and lee puff slopes at oblique sun.
const CLOUD_RELIEF: f32 = 0.6;
const CLOUD_RELIEF_SCALE: f32 = 1.2;

fn giant_envelope() -> f32 {
    return select(0.0, uniforms.giant_envelope, WITH_GIANT);
}

fn rocky_regolith() -> f32 {
    return select(0.0, uniforms.rocky_regolith, WITH_ROCK);
}

fn rocky_airless() -> f32 {
    return select(0.0, uniforms.rocky_airless, WITH_ROCK);
}

fn cloud_detail_amount() -> f32 {
    return clamp(uniforms.cloud_detail, 0.0, 1.0);
}

fn cloud_pcg3d(input: vec3<u32>) -> vec3<u32> {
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

// F1 distance (x) and the slope of the inverted billow 1 - F1 (yzw). The
// slope blends the unit vectors toward nearby feature points by a soft
// minimum, so dome shading stays continuous across cell borders instead of
// faceting like hammered metal.
fn cloud_worley_f1(p: vec3<f32>, seed: u32) -> vec4<f32> {
    let cell = floor(p);
    let local = p - cell;
    let base = vec3<i32>(cell);
    var best = 9.0;
    var toward = vec3<f32>(0.0);
    var weight_sum = 0.0;
    for (var z = -1; z <= 1; z++) {
        for (var y = -1; y <= 1; y++) {
            for (var x = -1; x <= 1; x++) {
                let offset = vec3<i32>(x, y, z);
                let h = cloud_pcg3d(bitcast<vec3<u32>>(base + offset) ^ vec3<u32>(seed, seed * 3u, seed * 7u));
                let jitter = vec3<f32>(h & vec3<u32>(0xffffu)) / 65535.0;
                let d = vec3<f32>(offset) + jitter - local;
                let distance_sq = dot(d, d);
                best = min(best, distance_sq);
                let distance = sqrt(distance_sq);
                let weight = exp(-8.0 * distance);
                toward += weight * d / max(distance, 1.0e-5);
                weight_sum += weight;
            }
        }
    }
    return vec4<f32>(sqrt(best), toward / max(weight_sum, 1.0e-20));
}

// Share of an octave the pixel resolves. Unresolved octaves fall back to
// their mean, so distant clouds erode evenly instead of sparkling.
fn cloud_octave_resolution(footprint_cells: f32) -> f32 {
    return 1.0 - smooth_step(0.25, 0.75, footprint_cells);
}

// Billows: inverted Worley F1 octaves plus faint zero-mean wisps, 0-1 (x),
// and the gradient of the summed domes in domain units (yzw).
fn cloud_billow(p: vec3<f32>, footprint_cells: f32) -> vec4<f32> {
    var total = 0.0;
    var gradient = vec3<f32>(0.0);
    var frequency = 1.0;
    let weights = array<f32, 5>(0.5, 0.24, 0.13, 0.07, 0.04);
    for (var k = 0u; k < 5u; k++) {
        let resolved = cloud_octave_resolution(footprint_cells * frequency);
        var value = CLOUD_BILLOW_MEAN;
        if (resolved > 0.0) {
            let q = p * frequency + vec3<f32>(f32(k) * 17.31, f32(k) * 7.13, f32(k) * 3.37);
            let worley = cloud_worley_f1(q, 0x9e3779b9u + k * 131u);
            value = mix(CLOUD_BILLOW_MEAN, 1.0 - worley.x, resolved);
            // Unscaled by frequency: large domes shade, fine octaves stay flat.
            gradient += weights[k] * resolved * worley.yzw;
        }
        total += weights[k] * value;
        frequency *= 2.0;
    }
    // The bridge's finest (32x) octave, always below the preview footprint.
    total += 0.02 * CLOUD_BILLOW_MEAN;
    let wisp_resolved = cloud_octave_resolution(footprint_cells * 12.0);
    if (wisp_resolved > 0.0) {
        let q = p * 12.0 + vec3<f32>(11.0);
        total += 0.04 * wisp_resolved * (0.65 * snoise(q) + 0.35 * snoise(q * 2.03));
    }
    let range = CLOUD_BILLOW_RANGE.y - CLOUD_BILLOW_RANGE.x;
    return vec4<f32>(clamp((total - CLOUD_BILLOW_RANGE.x) / range, 0.0, 1.0), gradient / range);
}

// Compress the domain along `axis` so features elongate along it.
fn cloud_stretch(p: vec3<f32>, axis: vec3<f32>, stretch: f32) -> vec3<f32> {
    return p + axis * dot(p, axis) * (1.0 / stretch - 1.0);
}

fn cloud_detail_texel_angle() -> f32 {
    return 1.5707963 / f32(textureDimensions(weather_mass_tex).x);
}

// Detail noise for one pixel. It is evaluated once per ray: the columns one
// ray crosses differ by far less than a billow cell except near the limb,
// where the octaves are unresolved anyway.
struct CloudDetailNoise {
    // World-space weather lookup offset (up to ~0.25 texel) that hides the
    // bilinear texel lattice.
    warp: vec3<f32>,
    billow: f32,
    // Regional scale on how far billows eat in.
    variety: f32,
    // Tangent-plane slope of the billow domes per weather texel, which
    // shades sunward and lee sides of each puff.
    relief: vec3<f32>,
}

fn cloud_detail_noise(direction: vec3<f32>, angular_pixel_footprint: f32) -> CloudDetailNoise {
    let texel = cloud_detail_texel_angle();
    let basis = tangent_basis(direction);
    let p = direction / (texel * 6.0);
    let offset = vec2<f32>(snoise(p + vec3<f32>(5.1)), snoise(p + vec3<f32>(-9.7)));
    let warp = (basis[0] * offset.x + basis[1] * offset.y) * texel * 0.25;

    let cell_angle = texel * CLOUD_DETAIL_CELL_TEXELS;
    var domain = direction / cell_angle;
    var stretch_axis = vec3<f32>(0.0);
    var stretch = 1.0;
    if (uniforms.cloud_advection > 0.5) {
        let wind = textureSampleLevel(cloud_tex, height_sampler, direction, 0.0).xyz;
        let tangent = wind - direction * dot(wind, direction);
        let speed = length(tangent);
        // Faster flow draws billows out into streets along the wind.
        if (speed > 1.0e-4) {
            stretch_axis = tangent / speed;
            stretch = 1.0 + 1.6 * smooth_step(0.1, 0.8, speed);
            domain = cloud_stretch(domain, stretch_axis, stretch);
        }
    }
    let billow = cloud_billow(domain, angular_pixel_footprint / cell_angle);
    // Chain rule through the stretch, then per texel instead of per cell.
    var slope = cloud_stretch(billow.yzw, stretch_axis, stretch) / CLOUD_DETAIL_CELL_TEXELS;
    slope -= direction * dot(slope, direction);
    let q = direction * 2.5 + vec3<f32>(73.0);
    let variety = clamp(1.0 + 1.1 * (0.65 * snoise(q) + 0.35 * snoise(q * 2.03)), 0.4, 1.6);
    return CloudDetailNoise(warp, billow.x, variety, slope);
}

// Per-family optical depth multipliers (low, deep, high) for one column.
fn cloud_detail_multipliers(noise: CloudDetailNoise, mass: vec4<f32>) -> vec3<f32> {
    var multipliers = vec3<f32>(1.0);
    let liquid_depth = (mass.r * LOW_OPTICAL_WEIGHT * 0.90 + mass.g * 1.65) * CLOUD_LIGHT_EXTINCTION;
    if (liquid_depth > 0.0) {
        let thickness = clamp(
            (liquid_depth - CLOUD_CONTRAST_LOW) / (CLOUD_CONTRAST_HIGH - CLOUD_CONTRAST_LOW), 0.0, 1.0,
        );
        let solid = 1.0 - exp(-3.0 * thickness);
        // Synthesized cloud already has its own margins, cells and gaps.
        let erosion = CLOUD_EROSION * noise.variety * (1.0 - noise.billow) * (1.0 - cs_strength());
        let kept = clamp((solid - erosion) / (1.0 - erosion), 0.0, 1.0) / max(solid, 1.0e-3);
        let physical_depth = CLOUD_DEPTH_GAIN * max(liquid_depth - CLOUD_CONTRAST_LOW, 0.0) * kept
            * pow(max(thickness, 1.0e-4), CLOUD_DEPTH_POWER);
        let render_depth = log(1.0 + CLOUD_DIFFUSION * physical_depth);
        multipliers = vec3<f32>(vec2<f32>(render_depth / liquid_depth), 1.0);
    }
    let ice_depth = mass.b * 0.28 * 0.32 * CLOUD_LIGHT_EXTINCTION;
    multipliers.z = mix(1.0, CLOUD_ICE_GAIN, smooth_step(CLOUD_ICE_SHEET.x, CLOUD_ICE_SHEET.y, ice_depth));
    return mix(vec3<f32>(1.0), multipliers, cloud_detail_amount());
}

// ---- Synthesized cloud columns of the view ----
// Synthesis costs more than the rest of the planet and does not depend on the
// light, so its own pass draws one column per pixel. Rays toward the viewer
// and the sun then read each column they pass, so that clouds hide and shade
// each other and the ground.

// Distance from the planet's centre, in planet radii, at which a pixel looks
// up its column: close below the top of the clouds, where its ray enters them.
fn cloud_column_radius(direction: vec3<f32>) -> f32 {
    let top_km = sample_weather_cube(weather_geometry_tex, direction).a;
    return 1.0 + 0.94 * top_km / max(uniforms.planet_radius_km, 1.0);
}

// World direction whose column stands for all clouds along the ray: that of
// the first of the cloud samples.
fn cloud_column_direction(ndc: vec2<f32>, front_z: f32, back_z: f32) -> vec3<f32> {
    let z = front_z - 0.5 * (front_z - back_z) / f32(CLOUD_RAY_SAMPLES);
    return (eye_rotation * vec4<f32>(normalize(vec3<f32>(ndc, z)), 0.0)).xyz;
}

// Place in the columns' textures of a place in the picture, in pixels.
fn cloud_column_pixel(place: vec2<f32>) -> vec2<f32> {
    let view_size = f32(textureDimensions(cloud_column_depth_tex).x) - 2.0 * uniforms.cloud_column_margin;
    let uv = (place * uniforms.zoom + vec2<f32>(uniforms.pan_x, uniforms.pan_y)) * 0.425 + 0.5;
    return uv * view_size + uniforms.cloud_column_margin;
}

// Optical depths (low, deep, high) and layer heights (base, low top, deep top,
// ice top) of one column.
struct CloudColumn3d {
    depth: vec3<f32>,
    heights: vec4<f32>,
}

// The column over a point of the surface, averaged over 2^level pixels.
fn cloud_column_over(direction: vec3<f32>, level: f32) -> CloudColumn3d {
    let pixel = cloud_column_pixel(picture_place(direction * cloud_column_radius(direction)));
    let uv = pixel / vec2<f32>(textureDimensions(cloud_column_depth_tex));
    let depth = textureSampleLevel(cloud_column_depth_tex, height_sampler, uv, level).rgb;
    // Most of the sky is clear, and there the heights don't matter.
    if (all(depth <= vec3<f32>(0.0))) { return CloudColumn3d(vec3<f32>(0.0), vec4<f32>(0.0)); }
    return CloudColumn3d(depth, textureSampleLevel(cloud_column_heights_tex, height_sampler, uv, level));
}

struct CloudColumns {
    @location(0) depth: vec4<f32>,
    @location(1) heights: vec4<f32>,
}

@fragment
fn fs_cloud_columns(in: VertexOutput) -> CloudColumns {
    let eye = look(in.uv);
    let ndc = eye.ndc;
    var pixel_dx = dpdx(eye.picture);
    var pixel_dy = dpdy(eye.picture);
    if (uniforms.camera_distance > 0.0) {
        pixel_dx = vec2<f32>(ground_pixel(eye, length(pixel_dx)), 0.0);
        pixel_dy = pixel_dx.yx;
    }
    let footprint = cloud_sphere_pixel_footprint(ndc, pixel_dx, pixel_dy);
    // The place on the cloud tops behind the pixel. Rays that miss the ground
    // follow the same rule, or clouds would jump at the planet's edge.
    let r2 = dot(ndc, ndc);
    let ground = normalize(vec3<f32>(ndc, sqrt(max(1.0 - r2, 0.0))));
    let radius = cloud_column_radius((eye_rotation * vec4<f32>(ground, 0.0)).xyz);
    if (r2 > (radius + 0.01) * (radius + 0.01) || eye.camera_z <= 0.0) { return CloudColumns(vec4<f32>(0.0), vec4<f32>(0.0)); }
    let place = normalize(vec3<f32>(ndc, sqrt(max(radius * radius - r2, 0.0))));
    let direction = (eye_rotation * vec4<f32>(place, 0.0)).xyz;
    let cloud = cloud_synthesis_cloud(direction, footprint);
    var noise = CloudDetailNoise(vec3<f32>(0.0), 1.0, 0.0, vec3<f32>(0.0));
    // Billows erode only what is left of the solver's own field.
    if (cloud_detail_amount() > 0.0 && cs_strength() < 1.0) { noise = cloud_detail_noise(direction, footprint); }
    let depth = cloud.mass.rgb * vec3<f32>(LOW_OPTICAL_WEIGHT * 0.90, 1.65, 0.28 * 0.32) * CLOUD_LIGHT_EXTINCTION
        * cloud_detail_multipliers(noise, cloud.mass);
    return CloudColumns(vec4<f32>(depth, 0.0), cloud.geometry);
}

// Base and top of each layer in km, as in weather_cloud_layers_land_segment_cloud.
struct CloudLayerBounds {
    base: vec3<f32>,
    top: vec3<f32>,
}

fn cloud_layer_bounds(heights: vec4<f32>) -> CloudLayerBounds {
    let low_base = mix(heights.r, mix(heights.r, heights.g, 0.16), smooth_step(0.7, 1.8, heights.g - heights.r));
    let deep_base = mix(heights.r, heights.g, 0.28);
    let base = vec3<f32>(low_base, deep_base, max(heights.b, heights.a - 3.0));
    return CloudLayerBounds(base, max(vec3<f32>(heights.g, max(heights.b, deep_base + 0.5), heights.a), base + 0.05));
}

// Share of each layer's water below an altitude. The water of a layer follows
// a Kumaraswamy distribution (a, b) of the height within it: it peaks near
// the top of a thin deck, whose air rises and condenses from the base up,
// above the middle of cumulus and towers, whose tops mix with dry air, and in
// the lower half of ice cloud, whose crystals grow as they fall.
fn cloud_water_below(altitude_km: f32, bounds: CloudLayerBounds) -> vec3<f32> {
    let height = clamp((altitude_km - bounds.base) / (bounds.top - bounds.base), vec3<f32>(0.0), vec3<f32>(1.0));
    let cumulus = smooth_step(0.7, 1.8, bounds.top.x - bounds.base.x);
    let a = vec3<f32>(2.0, 2.6, 1.4);
    let b = vec3<f32>(mix(1.0, 1.6, cumulus), 1.3, 2.4);
    return 1.0 - pow(1.0 - pow(height, a), b);
}

// Optical depth of each layer along a segment that lies in one column.
fn cloud_segment_depth(column: CloudColumn3d, start: vec3<f32>, end: vec3<f32>, radius_km: f32) -> vec3<f32> {
    let bounds = cloud_layer_bounds(column.heights);
    let start_km = (length(start) - 1.0) * radius_km;
    let end_km = (length(end) - 1.0) * radius_km;
    // A level segment keeps a little height, so that the quotient stays finite.
    let middle = 0.5 * (start_km + end_km);
    let half_rise = max(0.5 * abs(end_km - start_km), 0.02);
    let share = cloud_water_below(middle + half_rise, bounds) - cloud_water_below(middle - half_rise, bounds);
    return column.depth * share * (length(end - start) * radius_km / (2.0 * half_rise));
}

// Most steps toward the sun from the ground and from within a cloud.
const CLOUD_SHADOW_STEPS: f32 = 32.0;
const CLOUD_SHADE_STEPS: f32 = 14.0;
// Finest level that light within a cloud reads: it spreads sideways there and
// evens out the smallest puffs, which otherwise look like pebbles.
const CLOUD_SHADE_LEVEL: f32 = 1.0;
// Ice crystals scatter most sunlight on in nearly its old direction, so thin
// ice cloud dims what lies below far less than it shows itself.
const CLOUD_ICE_SHADE: f32 = 0.3;

// Size of the columns' pixels at `place` in planet radii.
fn cloud_column_pixel_size(place: vec3<f32>) -> f32 {
    let view_size = f32(textureDimensions(cloud_column_depth_tex).x) - 2.0 * uniforms.cloud_column_margin;
    let picture_pixel = 1.0 / (0.425 * uniforms.zoom * view_size);
    if (uniforms.camera_distance <= 0.0) { return picture_pixel; }
    return picture_pixel * camera_scale() * length(place - camera_place());
}

// Optical depth of the clouds between a point (world space, planet radii) and
// the sun. Steps grow with distance: near clouds shade in more detail. Each
// reads columns averaged over its own length in the picture, because sharp
// ones would break a long shadow into a row of copies of its cloud. The number
// of steps is fractional, so that shadows do not jump while it changes.
fn cloud_sun_depth(start: vec3<f32>, sun: vec3<f32>, radius_km: f32, most_steps: f32, finest_level: f32) -> f32 {
    let top_km = sample_weather_cube(weather_geometry_tex, normalize(start)).a;
    let exit = max(ray_sphere_positive_intersection(start, sun, 1.0 + top_km / radius_km), 0.0);
    // What the view sees of the way toward the sun, in pixels.
    var sideways = length((vec4<f32>(sun, 0.0) * uniforms.rotation).xy);
    if (uniforms.camera_distance > 0.0) { sideways = length(cross(sun, normalize(start - camera_place()))); }
    let across = sideways * exit / cloud_column_pixel_size(start);
    let steps = clamp(across, 6.0, most_steps);
    var depth = 0.0;
    var near = start;
    var near_share = 0.0;
    for (var k = 1.0; k < steps + 1.0; k += 1.0) {
        let share = min(k / steps, 1.0);
        let far_share = share * share;
        let far = start + sun * exit * far_share;
        let level = max(log2(max(across * (far_share - near_share), 1.0)), finest_level);
        let column = cloud_column_over(normalize(near + far), level);
        if (any(column.depth > vec3<f32>(0.0))) {
            depth += dot(cloud_segment_depth(column, near, far, radius_km), vec3<f32>(1.0, 1.0, CLOUD_ICE_SHADE));
        }
        near = far;
        near_share = far_share;
    }
    // Hidden clouds can still cast shadows.
    return select(0.0, depth * clamp(uniforms.cloud_opacity, 0.0, 1.0), uniforms.cloud_coverage > 0.001);
}

// Surface shadow of the detailed clouds. The smooth solver shadow remains
// the `cloud_detail` = 0 result; detail casts each column's own billows.
fn cloud_detail_surface_shadow(
    world_direction: vec3<f32>, sun_dir: vec3<f32>, radius_km: f32, angular_pixel_footprint: f32,
) -> f32 {
    if (WITH_CLOUD_COLUMNS) {
        return exp(-cloud_sun_depth(normalize(world_direction), sun_dir, radius_km, CLOUD_SHADOW_STEPS, 0.0));
    }
    let solver_shadow = cloud_surface_shadow(world_direction, sun_dir, radius_km, angular_pixel_footprint);
    let amount = cloud_detail_amount();
    if (amount <= 0.0) { return solver_shadow; }
    let direction = normalize(world_direction);
    let local_mass = sample_weather_mass(direction);
    let weight = local_mass.r + local_mass.g + local_mass.b;
    var height_km = 1.0;
    if (weight > 0.0) {
        let g = sample_weather_cube(weather_geometry_tex, direction);
        let deep_base = mix(g.r, g.g, 0.28);
        height_km = (local_mass.r * (g.r + g.g) * 0.5 + local_mass.g * (deep_base + max(g.b, deep_base + 0.5)) * 0.5
            + local_mass.b * (max(g.b, g.a - 3.0) + g.a) * 0.5) / weight;
    }
    // The column that casts this shadow, as in cloud_surface_shadow.
    let center = normalize(direction + sun_dir * cloud_surface_shadow_offset(height_km, radius_km));
    let noise = cloud_detail_noise(center, angular_pixel_footprint);
    let mass = sample_weather_mass(normalize(center + noise.warp * amount));
    let detail = cloud_detail_multipliers(noise, mass);
    let depth = (mass.r * LOW_OPTICAL_WEIGHT * 0.90 * detail.x + mass.g * 1.65 * detail.y
        + mass.b * 0.28 * 0.32 * detail.z) * CLOUD_LIGHT_EXTINCTION;
    let shadow_scale = clamp(uniforms.cloud_coverage, 0.0, 1.0) * clamp(uniforms.cloud_opacity, 0.0, 1.0);
    // Slant path through the layer toward the sun.
    let slant = 1.0 / max(dot(direction, sun_dir), 0.15);
    return mix(solver_shadow, exp(-depth * shadow_scale * slant), amount);
}

// Share of the light that clouds turn to a sun at this sine of its elevation.
// Their sides and tops still face a sun that is level with them, and high ones
// see it from 3 degrees behind the horizon; the air dims and reddens it.
fn cloud_sun_facing(sun_elevation_sine: f32) -> f32 {
    return smooth_step(-0.06, 0.08, sun_elevation_sine);
}

// Skylight relative to a sky with the sun overhead.
fn twilight_sky(sun_elevation_sine: f32) -> vec3<f32> {
    if (!has_visible_air()) { return vec3<f32>(smooth_step(-0.025, 0.16, sun_elevation_sine)); }
    return atmosphere_skylight(sun_elevation_sine) / max(atmosphere_skylight(1.0), vec3<f32>(1.0e-6));
}

fn ray_march_clouds(
    ndc: vec2<f32>,
    z_start: f32,
    z_end: f32,
    sun_dir: vec3<f32>,
    angular_pixel_footprint: f32,
    include_atmosphere: bool,
) -> ScatterResult {
    let step_len = (z_start - z_end) / f32(CLOUD_RAY_SAMPLES);
    let radius_km = max(uniforms.planet_radius_km, 1.0);
    let display_scale = cloud_display_scale();
    let sun_world = normalize((eye_rotation * vec4<f32>(sun_dir, 0.0)).xyz);
    var transmittance = vec3<f32>(1.0);
    var in_scatter = vec3<f32>(0.0);
    let detail_amount = cloud_detail_amount();
    var detail_noise = CloudDetailNoise(vec3<f32>(0.0), 1.0, 0.0, vec3<f32>(0.0));
    // The detail noise sits before the loop, at its first sample: inside it,
    // behind a first-step check, drivers that unroll the loop compile it for
    // every step, and the NVIDIA driver did not finish within half a minute.
    let first_world = cloud_column_direction(ndc, z_start, z_end);
    if (detail_amount > 0.0) { detail_noise = cloud_detail_noise(first_world, angular_pixel_footprint); }

    for (var i = 0u; i < CLOUD_RAY_SAMPLES; i++) {
        let segment_start = vec3<f32>(ndc, z_start - f32(i) * step_len);
        let segment_end = vec3<f32>(ndc, z_start - f32(i + 1u) * step_len);
        let z = z_start - (f32(i) + 0.5) * step_len;
        let pos = vec3<f32>(ndc, z);
        let altitude_km = max((length(pos) - 1.0) * radius_km, 0.0);
        let direction = normalize(pos);
        let world = (eye_rotation * vec4<f32>(direction, 0.0)).xyz;
        var lookup = world;
        if (detail_amount > 0.0) {
            lookup = normalize(world + detail_noise.warp * detail_amount);
        }
        var sample = weather_cloud_layers_land_segment_mass(
            lookup, altitude_km, segment_start, segment_end, radius_km, angular_pixel_footprint,
            sample_weather_mass(normalize(normalize(lookup))),
        );
        if (detail_amount > 0.0) {
            let detail = cloud_detail_multipliers(detail_noise, sample.mass);
            sample.layers.low *= detail.x;
            sample.layers.deep *= detail.y;
            sample.layers.high *= detail.z;
            // The sun path sees the same eroded column, so puffs shade themselves.
            sample.low_multiplier *= detail.x;
            sample.deep_multiplier *= detail.y;
            sample.high_multiplier *= detail.z;
        }
        let layers = sample.layers;
        let extinction = (layers.low * 0.90 + layers.deep * 1.65 + layers.high * 0.32) * display_scale;
        // Density diagnostics measure condensate, not air extinction. Sharing
        // the color compositor previously added a gray atmospheric veil even
        // to empty weather, particularly at the limb.
        if (!include_atmosphere) {
            transmittance *= exp(-extinction * abs(step_len) * radius_km * CLOUD_LIGHT_EXTINCTION);
            continue;
        }
        // Thin layers can lie far from the ray segment's midpoint. Evaluate
        // their lighting inside the cloud, where the integrated density resides.
        let geometry = sample.geometry;
        let low_base = mix(geometry.r, mix(geometry.r, geometry.g, 0.16),
            smooth_step(0.7, 1.8, geometry.g - geometry.r));
        let deep_base = mix(geometry.r, geometry.g, 0.28);
        let high_base = max(geometry.b, geometry.a - 3.0);
        let start_altitude = max((length(segment_start) - 1.0) * radius_km, 0.0);
        let end_altitude = max((length(segment_end) - 1.0) * radius_km, 0.0);
        let ray_delta = segment_end - segment_start;
        let closest_t = clamp(-dot(segment_start, ray_delta) / max(dot(ray_delta, ray_delta), 1.0e-12), 0.0, 1.0);
        let min_altitude = max((length(segment_start + closest_t * ray_delta) - 1.0) * radius_km, 0.0);
        let max_altitude = max(start_altitude, end_altitude);
        let clipped_bases = clamp(vec3<f32>(low_base, deep_base, high_base),
            vec3<f32>(min_altitude), vec3<f32>(max_altitude));
        let clipped_tops = clamp(vec3<f32>(geometry.g, max(geometry.b, deep_base + 0.5), geometry.a),
            vec3<f32>(min_altitude), vec3<f32>(max_altitude));
        // Opaque columns are seen from their near boundary, not halfway through
        // their mass. This is the mean of t*exp(-tau*t) over the segment.
        let optical_depth = extinction * abs(step_len) * radius_km * CLOUD_LIGHT_EXTINCTION;
        var visible_fraction = 0.5 - optical_depth / 12.0;
        if (optical_depth >= 0.05) {
            visible_fraction = 1.0 / optical_depth - 1.0 / (exp(min(optical_depth, 80.0)) - 1.0);
        }
        let light_centres = mix(clipped_bases, clipped_tops,
            select(visible_fraction, 1.0 - visible_fraction, start_altitude >= end_altitude));
        let layer_weights = vec3<f32>(layers.low * 0.90, layers.deep * 1.65, layers.high * 0.32);
        let light_altitude = dot(light_centres, layer_weights) / max(dot(layer_weights, vec3<f32>(1.0)), 0.0001);
        let world_pos = world * (1.0 + light_altitude / radius_km);
        let light_transmittance = cloud_sun_path_transmittance(world_pos, sun_world, radius_km, sample);
        let sun_transmit = atmosphere_sun_transmittance(pos, sun_dir);
        let sun_facing = cloud_sun_facing(dot(direction, sun_dir));
        let star = star_color() / SUNLIGHT;
        // Orthographic rays are all +Z to the camera; phase must not vary with
        // screen position.  Incident energy is zero in the planet's shadow,
        // leaving only a deliberately tiny blue night ambient.
        let phase = cloud_phase(-sun_dir.z) * (4.0 * 3.14159);
        // Higher scattering orders lose directionality and penetrate the cloud
        // farther. This bounded approximation lifts dense bodies without a
        // noise-based lighting term or sun-independent illumination at night.
        let multiple_scatter = 0.38 * sqrt(light_transmittance)
            + 0.30 * (1.0 - light_transmittance);
        var direct_energy = sun_facing * (light_transmittance * (0.8 + 0.2 * min(phase, 2.5))
            + multiple_scatter) * CLOUD_IRRADIANCE;
        if (detail_amount > 0.0) {
            // Puff domes facing the sun catch more light, lee sides less. The
            // unnormalized sun tangent fades the effect out under a high sun.
            let sun_tangent = sun_world - world * dot(sun_world, world);
            let slope = clamp(dot(detail_noise.relief, sun_tangent) * CLOUD_RELIEF_SCALE, -1.0, 1.0);
            direct_energy *= 1.0 + CLOUD_RELIEF * detail_amount * slope;
        }
        // Skylight: cloud tops also see the blue sky dome, which lifts shaded
        // sides and offsets the reddened direct beam (detail only).
        // It fades and changes colour with the sky through twilight.
        let sky_light = vec3<f32>(0.42, 0.58, 1.0) * star * twilight_sky(dot(direction, sun_dir)) * CLOUD_SKYLIGHT
            * clamp(uniforms.atmosphere_density, 0.0, 1.5) * cloud_detail_amount() * CLOUD_IRRADIANCE;
        let night_ambient = vec3<f32>(0.0015, 0.0020, 0.0035);
        let low_color = night_ambient + sky_light + vec3<f32>(1.0, 1.0, 0.99) * star * sun_transmit * direct_energy * 1.08;
        let deep_color = night_ambient * 0.55 + sky_light + vec3<f32>(0.97, 0.98, 1.0) * star * sun_transmit * direct_energy * 1.0;
        let high_color = night_ambient * 1.3 + sky_light + vec3<f32>(0.92, 0.96, 1.0) * star * sun_transmit * direct_energy * 0.85;
        let cloud_color = (low_color * layers.low * 0.90
            + deep_color * layers.deep * 1.65
            + high_color * layers.high * 0.32) / max(extinction / display_scale, 0.0001);
        let segment_transmittance = exp(-extinction * abs(step_len) * radius_km * CLOUD_LIGHT_EXTINCTION);
        let segment_alpha = 1.0 - segment_transmittance;
        // Symmetric air/cloud/air integration, all in linear radiance. Air below
        // an opaque cloud is attenuated by that cloud, never added over it.
        let air_half = atmosphere_segment(pos, abs(step_len) * 0.5, sun_dir);
        in_scatter += transmittance * air_half.in_scatter;
        transmittance *= air_half.transmittance;
        in_scatter += cloud_color * transmittance * segment_alpha;
        transmittance *= segment_transmittance;
        in_scatter += transmittance * air_half.in_scatter;
        transmittance *= air_half.transmittance;
        if (max(max(transmittance.r, transmittance.g), transmittance.b) < faintest_light) { break; }
    }

    var result: ScatterResult;
    result.in_scatter = in_scatter;
    result.transmittance = transmittance;
    return result;
}

const CLOUD_VIEW_STEPS: u32 = 16u;

// Sunlight reaching a point below `depth` of cloud, relative to open sun.
// Light scattered k times keeps going mostly forward, so it is dimmed as by a
// thinner cloud, each octave more than the last (Wrenninge et al. 2013).
// `depth` is the diffusion depth of CLOUD_DIFFUSION, a fraction of the true
// one, hence the first octave's 2. The later octaves keep more energy than
// Wrenninge's halves: thick clouds hand most of their light on sideways, and
// with less of it their tops looked like stone.
const CLOUD_OCTAVE_GAIN: f32 = 1.45;

fn cloud_sunlight(depth: f32, phase: f32) -> f32 {
    let octaves = vec4<f32>(0.2 * phase, 0.24, 0.28, 0.28);
    return CLOUD_OCTAVE_GAIN * dot(octaves, exp(-depth * vec4<f32>(2.0, 1.0, 0.4, 0.1)));
}

// Point of a segment at an altitude between those of its ends.
fn point_at_altitude(start: vec3<f32>, end: vec3<f32>, start_km: f32, end_km: f32, altitude_km: f32) -> vec3<f32> {
    let rise = end_km - start_km;
    if (abs(rise) < 0.001) { return 0.5 * (start + end); }
    return mix(start, end, clamp((altitude_km - start_km) / rise, 0.0, 1.0));
}

// ray_march_clouds for synthesized clouds, through the columns of the view.
fn ray_march_cloud_columns(
    ndc: vec2<f32>, z_start: f32, z_end: f32, sun_dir: vec3<f32>, include_atmosphere: bool,
) -> ScatterResult {
    let step_len = (z_start - z_end) / f32(CLOUD_VIEW_STEPS);
    let radius_km = max(uniforms.planet_radius_km, 1.0);
    let sun_world = normalize((eye_rotation * vec4<f32>(sun_dir, 0.0)).xyz);
    let star = star_color() / SUNLIGHT;
    let phase = mix(0.8, 1.2, min(cloud_phase(-sun_dir.z) * (4.0 * 3.14159), 2.5) / 2.5);
    let sky = vec3<f32>(0.42, 0.58, 1.0) * star * CLOUD_SKYLIGHT * clamp(uniforms.atmosphere_density, 0.0, 1.5)
        * cloud_detail_amount() * CLOUD_IRRADIANCE;
    let night = vec3<f32>(0.0015, 0.0020, 0.0035);
    var result = ScatterResult(vec3<f32>(0.0), vec3<f32>(1.0));
    for (var i = 0u; i < CLOUD_VIEW_STEPS; i++) {
        let start = vec3<f32>(ndc, z_start - f32(i) * step_len);
        let end = vec3<f32>(ndc, z_start - f32(i + 1u) * step_len);
        let middle = 0.5 * (start + end);
        let direction = normalize(middle);
        let column = cloud_column_over((eye_rotation * vec4<f32>(direction, 0.0)).xyz, 0.0);
        let depths = cloud_segment_depth(column, start, end, radius_km) * cloud_display_scale();
        let depth = dot(depths, vec3<f32>(1.0));
        let passed = exp(-depth);
        if (!include_atmosphere) {
            result.transmittance *= passed;
            continue;
        }
        // Air, cloud and air again, as in ray_march_clouds.
        let air = atmosphere_segment(middle, abs(step_len) * 0.5, sun_dir);
        result.in_scatter += result.transmittance * air.in_scatter;
        result.transmittance *= air.transmittance;
        if (depth > 1.0e-5) {
            // Light the part of the segment that is seen: the mean of
            // t exp(-depth t) within the layers' extent.
            var seen = 0.5 - depth / 12.0;
            if (depth >= 0.05) { seen = 1.0 / depth - 1.0 / (exp(min(depth, 80.0)) - 1.0); }
            let bounds = cloud_layer_bounds(column.heights);
            let start_km = (length(start) - 1.0) * radius_km;
            let end_km = (length(end) - 1.0) * radius_km;
            let low = vec3<f32>(min(start_km, end_km));
            let high = vec3<f32>(max(start_km, end_km));
            let centres = mix(clamp(bounds.base, low, high), clamp(bounds.top, low, high),
                select(seen, 1.0 - seen, start_km >= end_km));
            let light_km = dot(centres, depths) / depth;
            let place = point_at_altitude(start, end, start_km, end_km, light_km);
            let lit_from = (eye_rotation * vec4<f32>(place, 0.0)).xyz;
            let sunlight = cloud_sunlight(cloud_sun_depth(lit_from, sun_world, radius_km, CLOUD_SHADE_STEPS, CLOUD_SHADE_LEVEL), phase)
                * cloud_sun_facing(dot(direction, sun_dir)) * CLOUD_IRRADIANCE;
            let sun_color = star * atmosphere_sun_transmittance(middle, sun_dir) * sunlight;
            let sky_light = sky * twilight_sky(dot(direction, sun_dir));
            let share = depths / depth;
            let tint = share.x * vec3<f32>(1.08, 1.08, 1.069) + share.y * vec3<f32>(0.97, 0.98, 1.0)
                + share.z * vec3<f32>(0.58, 0.60, 0.62);
            let color = night * dot(share, vec3<f32>(1.0, 0.55, 1.3)) + sky_light + tint * sun_color;
            result.in_scatter += color * result.transmittance * (1.0 - passed);
            result.transmittance *= passed;
        }
        result.in_scatter += result.transmittance * air.in_scatter;
        result.transmittance *= air.transmittance;
        if (max(max(result.transmittance.r, result.transmittance.g), result.transmittance.b) < faintest_light) { break; }
    }
    return result;
}

// Rays through clouds end where less light than this would get through. The
// star's disk is so bright that far less of it still shows.
var<private> faintest_light: f32 = 0.01;

// Share of the light from behind the planet that air, clouds, haze and high
// layers let through along the pixel's ray.
var<private> past_everything: vec3<f32> = vec3<f32>(1.0);

// Composite from the background toward the camera. The cloud interval includes
// its own air; integrate only the remaining atmosphere outside that interval.
fn composite_volumes(background: vec3<f32>, ndc: vec2<f32>, surface_z: f32,
    cloud_radius: f32, sun: vec3<f32>, footprint: f32, camera_z: f32) -> vec3<f32> {
    let r2 = dot(ndc, ndc);
    let atm_radius = 1.0 + max(uniforms.atmosphere_height, 0.0);
    let rim = sqrt(max(atm_radius * atm_radius - r2, 0.0));
    let za = min(rim, camera_z);
    let back = select(-rim, surface_z, surface_z >= 0.0);
    var color = background;
    if (WITH_CLOUDS && cloud_display_scale() > 0.0 && r2 < cloud_radius * cloud_radius) {
        let zc = sqrt(max(cloud_radius * cloud_radius - r2, 0.0));
        let cloud_back = select(-zc, surface_z, surface_z >= 0.0);
        if (surface_z < 0.0 && rim > zc) {
            let far_air = ray_march_atmosphere(ndc, -zc, -rim, sun);
            color = color * far_air.transmittance + far_air.in_scatter;
            past_everything *= far_air.transmittance;
        }
        var clouds: ScatterResult;
        if (WITH_CLOUD_COLUMNS) {
            clouds = ray_march_cloud_columns(ndc, zc, cloud_back, sun, true);
        } else {
            clouds = ray_march_clouds(ndc, zc, cloud_back, sun, footprint, true);
        }
        color = color * clouds.transmittance + clouds.in_scatter;
        past_everything *= clouds.transmittance;
        if (za > zc) {
            let near_air = ray_march_atmosphere(ndc, za, zc, sun);
            color = color * near_air.transmittance + near_air.in_scatter;
            past_everything *= near_air.transmittance;
        }
    } else {
        let air = ray_march_atmosphere(ndc, za, back, sun);
        color = color * air.transmittance + air.in_scatter;
        past_everything *= air.transmittance;
    }
    return color;
}

// ---- Global haze (Venus's cloud deck, Titan's smog) ----
// One layer over the ground, clouds and air. Opacity 1 is vertical optical
// depth 6, thin values are a veil that thickens toward the limb.

fn haze_optical_depth() -> f32 {
    return -log(1.0 - 0.9975 * clamp(uniforms.haze, 0.0, 1.0));
}

// E-folding height in planet radii. Smog grains form high up and mix deeper
// than the condensed droplets of a cloud deck.
fn haze_scale_height() -> f32 {
    return atmosphere_scale_height() * mix(0.35, 2.4, uniforms.haze_tint);
}

// Radius where a ray past the limb still crosses optical depth one.
fn haze_top_radius() -> f32 {
    let h = haze_scale_height();
    let tangent = haze_optical_depth() * sqrt(6.2831853 / h);
    return 1.0 + h * log(max(tangent, 1.0));
}

fn haze_albedo(p: vec3<f32>) -> vec3<f32> {
    // Disk-averaged colours: Venus after MESSENGER, Titan after Cassini.
    let color = mix(vec3<f32>(0.88, 0.77, 0.53), vec3<f32>(0.50, 0.25, 0.055), uniforms.haze_tint);
    let pole = vec3<f32>(0.0, cos(uniforms.axial_tilt_rad), sin(uniforms.axial_tilt_rad));
    let sine = dot(p, pole);
    // Superrotating winds comb the deck into streaks that trail poleward,
    // tightest at mid latitudes, where the zonal jets stand.
    let turn = 3.4 * sine * sine;
    let sheared = p * cos(turn) + cross(pole, p) * sin(turn) + pole * sine * (1.0 - cos(turn));
    let offset = noise_seed_offset(uniforms.surface_seed, 91u);
    let q = sheared + pole * sine * 3.2 + offset;
    let warp = vec3<f32>(snoise(q * 1.1), snoise(q * 1.1 + vec3<f32>(31.4)), snoise(q * 1.1 - vec3<f32>(17.2)));
    let streaks = 0.5 * snoise(q * 1.7 + 0.5 * warp) + 0.32 * snoise(q * 4.1 + 0.9 * warp)
        + 0.2 * snoise(q * 9.0 + 1.4 * warp) + 0.12 * snoise(q * 21.0 + 2.0 * warp);
    // The dark Y: a planet-wide equatorial wave whose arms open poleward
    // behind its stem (Peralta et al. 2015).
    let east = normalize(cross(pole, vec3<f32>(0.0, 0.0, 1.0)) + vec3<f32>(1.0e-5, 0.0, 0.0));
    let longitude = atan2(dot(p, cross(east, pole)), dot(p, east)) + offset.x + 0.35 * warp.x;
    let along = 6.2831853 * fract(longitude / 6.2831853);
    let latitude = asin(clamp(sine, -1.0, 1.0)) + 0.10 * warp.y;
    let opening = 0.85 * smooth_step(1.2, 4.2, along);
    let width = 0.13 + 0.10 * smooth_step(1.2, 4.2, along);
    let arm = (abs(latitude) - opening) / width;
    let wave = exp(-arm * arm) * smooth_step(0.0, 0.7, along) * (1.0 - smooth_step(4.4, 5.8, along));
    let collar = smooth_step(0.72, 0.92, abs(sine));
    // The unknown absorber shows in blue; smog is almost featureless apart
    // from a paler summer hemisphere.
    let sulphuric = 1.0 - uniforms.haze_tint;
    let absorber = streaks * mix(0.26, 0.03, uniforms.haze_tint) + (0.12 * collar - 0.20 * wave + 0.03) * sulphuric;
    let season = 0.10 * uniforms.haze_tint * clamp((uniforms.season - 0.5) * 2.0 + 0.4, -1.0, 1.0)
        * smooth_step(-0.5, 0.5, sine);
    return color * (1.0 + absorber * vec3<f32>(0.35, 0.65, 1.25) + season);
}

fn composite_haze(background: vec3<f32>, ndc: vec2<f32>, sun: vec3<f32>, s_color: vec3<f32>) -> vec3<f32> {
    let depth = haze_optical_depth();
    if (depth <= 0.0) { return background; }
    let r = length(ndc);
    let h = haze_scale_height();
    // The visible globe is the sphere where the haze turns opaque.
    let globe = ndc / haze_top_radius();
    let normal = normalize(vec3<f32>(globe, sqrt(max(1.0 - dot(globe, globe), 0.0))));
    // Slant path: 1/mu on the disk, joined to the full chord past the limb.
    let chord = sqrt(6.2831853 / h);
    let mu = max(sqrt(max(1.0 - r * r, 0.0)), 2.0 / chord);
    let slant = select(depth * chord * exp(-(r - 1.0) / h), depth / mu, r < 1.0);
    let alpha = 1.0 - exp(-slant);
    // Haze high above the ground stays sunlit past the terminator.
    let twilight = sqrt(2.0 * max(haze_top_radius() - 1.0, 0.0)) * 0.6;
    let mu0 = dot(normal, sun);
    let lit = 0.5 * (mu0 + sqrt(mu0 * mu0 + twilight * twilight * 0.25))
        * smooth_step(-twilight, twilight * 0.5, mu0);
    let p = (eye_rotation * vec4<f32>(normal, 0.0)).xyz;
    // Minnaert's law for a thick scattering deck, with forward scattering
    // that brightens the crescent.
    let k = mix(0.92, 0.80, uniforms.haze_tint);
    let forward = 1.0 + 0.8 * pow(max(-sun.z, 0.0), 2.0);
    let deck = haze_albedo(p) * pow(lit, k) * pow(max(normal.z, 0.12), k - 1.0) * forward * s_color;
    // Droplets scatter mostly forward, so the ground below keeps part of the
    // light, coloured by what the haze absorbs.
    let albedo = mix(vec3<f32>(0.99, 0.97, 0.90), vec3<f32>(0.95, 0.85, 0.55), uniforms.haze_tint);
    let sunlight = exp(-0.8 * depth / max(mu0, 0.15) * (vec3<f32>(1.0) - 0.75 * albedo));
    var color = background * mix(vec3<f32>(1.0), sunlight, step(r, 1.0)) * (1.0 - alpha) + deck * alpha;
    past_everything *= 1.0 - alpha;
    // Titan's detached layer: a thin blue-violet shell above the main haze.
    let shell = (r - haze_top_radius() - 1.6 * h) / (0.35 * h);
    color += uniforms.haze_tint * uniforms.haze * 0.10 * exp(-shell * shell) * lit
        * vec3<f32>(0.45, 0.5, 1.0) * s_color * step(1.0, r);
    return color;
}

// ---- Temperature ----
// ---- Auroras ----
// Curtains a few kilometres thick that follow the magnetic ovals, lit from
// about 100 km up: a pink lower edge and blue-violet of nitrogen, the green
// line of oxygen, and its slow red line far above; hydrogen glows rose. They
// are many thousand times fainter than daylight, so like the city lights they
// are shown as an eye used to the dark sees them, and only on the night side.

// Aim for steps this long over the ground, in planet radii.
const AURORA_STRIDE: f32 = 0.006;
const AURORA_NO_LANE: f32 = -1.0e6;

fn aurora_bell(x: f32) -> f32 {
    return exp(-x * x);
}

// Colour at height `x` (in e-folding heights over the lower edge) of curtains
// and of the even glow between them.
fn aurora_colour(x: f32, curtain: f32, veil: f32) -> vec3<f32> {
    let green = smooth_step(-0.3, 0.5, x) * exp(-max(x, 0.0) / 1.7);
    let fringe = aurora_bell((x + 0.05) / 0.35);
    let violet = smooth_step(-0.3, 0.5, x) * exp(-max(x, 0.0) / 3.0);
    let red = aurora_bell((x - 5.5) / 2.6);
    let oxygen = uniforms.aurora_oxygen
        * (vec3<f32>(0.05, 1.0, 0.20) * green * (curtain + veil)
            + vec3<f32>(1.0, 0.05, 0.04) * red * (0.03 * curtain + 0.22 * veil));
    let nitrogen = uniforms.aurora_nitrogen
        * (vec3<f32>(0.22, 0.10, 1.0) * violet * 0.10 * curtain
            + vec3<f32>(1.0, 0.18, 0.50) * fringe * 0.4 * curtain * uniforms.aurora_strength);
    let hydrogen = uniforms.aurora_hydrogen
        * vec3<f32>(1.0, 0.22, 0.55) * green * (curtain + veil);
    // Gone at the top, where the march begins.
    return (oxygen + nitrogen + hydrogen) * (1.0 - smooth_step(6.5, 10.0, x));
}

// Glow at a point of a ray: `at` holds the direction in the planet's frame and
// the height, `moved` their change since the last point, and `slide` the length
// of that way over the ground. Curtains thinner than a `pixel`, or than the
// step across them, are drawn as wide as that and dimmer. `last_lane` hands
// the curtains' coordinate from one point to the next.
fn aurora_emission(
    at: vec4<f32>, moved: vec4<f32>, sun: vec3<f32>, pixel: f32, slide: f32,
    last_lane: ptr<function, f32>,
) -> vec3<f32> {
    let previous = *last_lane;
    *last_lane = AURORA_NO_LANE;
    let q = at.xyz;
    let pole = vec3<f32>(uniforms.aurora_pole_x, uniforms.aurora_pole_y, uniforms.aurora_pole_z);
    let night = smooth_step(0.10, -0.15, dot(q, sun));
    if (night <= 0.0) {
        return vec3<f32>(0.0);
    }
    let axis = dot(q, pole);
    let colatitude = acos(min(abs(axis), 1.0));
    // 1 at magnetic midnight, 0 at noon.
    let across = q - pole * axis;
    let sunward = sun - pole * dot(sun, pole);
    let midnight = 0.5 - 0.5 * dot(across, sunward)
        / max(length(across) * length(sunward), 1.0e-5);
    let inner = mix(uniforms.aurora_inner_noon, uniforms.aurora_inner_night, midnight);
    let outer = mix(uniforms.aurora_outer_noon, uniforms.aurora_outer_night, midnight);
    let width = outer - inner;
    let place = (colatitude - inner) / width;
    let patchy = uniforms.aurora_patchy;
    if (patchy <= 0.0 && (place < -0.75 || place > 1.75)) {
        return vec3<f32>(0.0);
    }

    let offset = noise_seed_offset(uniforms.surface_seed, 223u);
    let bend = snoise(q * 5.0 + offset);
    let fold = snoise(q * 17.0 + offset * 1.7);
    let oval = aurora_bell((place - 0.5 + 0.25 * bend) / 0.5) * (0.35 + 0.65 * midnight);
    let spots = smooth_step(0.35, 1.05, snoise(q * 2.6 - offset) + 0.45 * snoise(q * 0.9 + offset)
        + 0.12 * bend);
    // Down to zero, or the skipped rest would end in a visible step.
    let zone = max(mix(oval, spots, patchy) - 0.02, 0.0);
    if (zone <= 0.0) {
        return vec3<f32>(0.0);
    }

    // Arcs side by side, about three across the oval.
    let spacing = max(width / 3.0, 0.03);
    // Folds much smaller than a step would only flicker.
    let fine = 1.0 - smooth_step(0.003, 0.008, max(pixel, slide));
    let lane = colatitude / spacing + bend + 0.3 * fold * (0.6 + 0.4 * bend)
        + 0.07 * fine * snoise(q * 61.0 - offset);
    *last_lane = lane;
    // How far the step went across the curtains: less than its way over the
    // ground where it runs along them, more where they fold.
    let even = slide / spacing;
    let crossed = select(lane - previous, even, previous == AURORA_NO_LANE);
    let blur = max(pixel, 1.2 * max(abs(crossed) * spacing, 0.4 * slide));

    let arc = floor(lane);
    let aside = lane - arc - 0.5;
    let apart = abs(aside) * spacing;
    let thin = 0.0025;
    let thick = sqrt(thin * thin + blur * blur);
    // It and the soft glow around it end halfway to the next one.
    let gap = 1.0 - 2.0 * abs(aside);
    let sheet = aurora_bell(apart / thick) * thin / thick
        * (1.0 - 16.0 * aside * aside * aside * aside);
    let halo = 0.10 * exp(-apart / (5.0 * thin + blur)) * gap * gap;

    // The points around a curtain all take its look where the ray passes
    // through it. Each with its own would draw the steps as lines.
    // Where it runs along the curtain there is no such place, and no rays.
    // Points closer together than the curtain is thick keep their own.
    let turned = crossed * crossed + 0.3 * even * even + 1.0e-9;
    let faced = crossed * crossed / turned;
    let back = aside * crossed / turned;
    let through = at - moved * clamp(back, -3.0, 3.0) * (blur * blur / (thick * thick));
    let lit = smooth_step(-0.25, 0.85, 0.75 * snoise(through.xyz * 4.0 + vec3<f32>(arc * 7.3) + offset)
        + 0.45 * snoise(through.xyz * 11.0 - vec3<f32>(arc * 3.1) + offset)) * 1.4;
    // Rays: fine folds along a curtain.
    let rays = 1.0 + 0.55 * (1.0 - smooth_step(0.004, 0.018, pixel + 2.0 * slide * (1.0 - faced)))
        * snoise(through.xyz * 130.0 + offset);
    let bright = zone * lit * 6.0;
    return (aurora_colour(through.w, bright * sheet * rays, 0.0)
        + aurora_colour(at.w, bright * halo, zone * 0.035)) * night;
}

fn aurora_glow(ndc: vec2<f32>, sun_view: vec3<f32>, pixel: f32, camera_z: f32) -> vec3<f32> {
    let r2 = dot(ndc, ndc);
    let top = uniforms.aurora_top;
    if (r2 >= top * top) {
        return vec3<f32>(0.0);
    }
    let bottom = 1.0 + uniforms.aurora_base - 0.5 * uniforms.aurora_scale;
    let z_top = min(sqrt(top * top - r2), camera_z);
    let z_bottom = sqrt(max(bottom * bottom - r2, 0.0));
    let sun = (eye_rotation * vec4<f32>(sun_view, 0.0)).xyz;
    // In front of the planet, then, past its edge, the far side.
    let near = z_top - z_bottom;
    let sides = select(1.0, 2.0, r2 >= 1.0);
    // The far side shines through the air at the planet's edge, which clears
    // within some four scale heights.
    let past_edge = smooth_step(0.0, max(2.0 * pixel, 0.35 * uniforms.aurora_base), sqrt(r2) - 1.0);
    // Slanted rays pass more curtains. Whole numbers of steps would leave
    // contours where they change; the last step lies in the dark either way.
    let steps = clamp(near * sqrt(min(r2, 1.0)) / AURORA_STRIDE, 16.0, 40.0) * sides;
    let stride = near * sides / steps;
    var glow = vec3<f32>(0.0);
    var lane = AURORA_NO_LANE;
    var last = vec4<f32>(0.0);
    var far_side = false;
    for (var i = 0.0; i < steps; i += 1.0) {
        var z = z_top - (i + 0.5) * stride;
        var seen = 1.0;
        if (z < z_bottom) {
            z -= 2.0 * z_bottom;
            seen = past_edge;
            if (!far_side && z_bottom > 0.0) {
                lane = AURORA_NO_LANE;
            }
            far_side = true;
        }
        let point = vec3<f32>(ndc, z);
        let radius = length(point);
        // Along the ground a step covers this much, less the slant upward.
        let slide = stride * sqrt(max(1.0 - z * z / (radius * radius), 0.0));
        let at = vec4<f32>(
            (eye_rotation * vec4<f32>(point / radius, 0.0)).xyz,
            (radius - 1.0 - uniforms.aurora_base) / uniforms.aurora_scale,
        );
        let moved = select(at - last, vec4<f32>(0.0), lane == AURORA_NO_LANE);
        glow += seen * aurora_emission(at, moved, sun, pixel, slide, &lane);
        last = at;
    }
    return glow * stride / uniforms.aurora_scale * mix(0.18, 0.5, uniforms.aurora_strength);
}

// ---- High layers ----

// Length of the ray's near half through a layer, weighted by its density, so
// that looking straight down gives 1, and how far above the ray's lowest point
// `r` the layer lies on average there. The substitution keeps the integrand
// smooth where the ray grazes the layer.
fn layer_path(r: f32, layer: AirLayer) -> vec2<f32> {
    let low = max(r, layer.radius - 2.6 * layer.spread);
    let high = layer.radius + 2.6 * layer.spread;
    if (low >= high) {
        return vec2<f32>(0.0);
    }
    var path = 0.0;
    var above = 0.0;
    for (var i = 0u; i < 10u; i++) {
        let s = (f32(i) + 0.5) / 10.0;
        let step_up = (high - low) * s * s;
        // Kept apart from `r`: their difference is lost in rounding where the
        // ray only grazes the layer.
        let lift = (low - r) + step_up;
        let rho = low + step_up;
        let away = (rho - layer.radius) / layer.spread;
        let part = exp(-0.5 * away * away) * s * rho / sqrt(max(lift * (rho + r), 1.0e-16));
        path += part;
        above += part * lift;
    }
    return vec2<f32>(path * 0.2 * (high - low) / (layer.spread * 2.5066283), above / max(path, 1.0e-20));
}

// Sunlight at `pos`, which may lie above the air that the tables cover.
fn sunlight_above_air(pos: vec3<f32>, sun: vec3<f32>) -> vec3<f32> {
    let top = 1.0 + uniforms.atmosphere_height;
    let along = dot(pos, sun);
    let passed = length(cross(pos, sun));
    if (dot(pos, pos) <= top * top) {
        return atmosphere_sun_transmittance(pos, sun);
    }
    if (along >= 0.0 || passed >= top) {
        return vec3<f32>(1.0);
    }
    // Where the ray toward the sun enters the air.
    return atmosphere_sun_transmittance(pos - sun * (along + sqrt(top * top - passed * passed)), sun);
}

// Light left on a ray that passes the planet's middle at distance `r`, after
// the global haze.
fn past_haze(r: f32) -> f32 {
    return exp(-exp(min((haze_top_radius() - r) / haze_scale_height(), 8.0)));
}

fn composite_high_layers(background: vec3<f32>, ndc: vec2<f32>, sun: vec3<f32>, pixel: f32) -> vec3<f32> {
    let r = length(ndc);
    let pole = vec3<f32>(0.0, cos(uniforms.axial_tilt_rad), sin(uniforms.axial_tilt_rad));
    let offset = noise_seed_offset(uniforms.surface_seed, 227u);
    // The far side shines through the air at the planet's edge.
    var past_edge = smooth_step(0.0, max(2.0 * pixel, 4.0 * atmosphere_scale_height()), r - 1.0);
    let hazy = WITH_HAZE && uniforms.haze > 0.0;
    if (hazy) {
        past_edge *= past_haze(r);
    }
    var color = background;
    for (var i = 0u; i < 4u; i++) {
        let layer = uniforms.high_layers[i];
        if (layer.depth <= 0.0 && layer.glow <= 0.0) { continue; }
        let crossing = layer_path(r, layer);
        let path = crossing.x;
        if (path <= 0.0) { continue; }
        // Even a ray along the layer's top meets it in a near and a far half.
        let z = sqrt(crossing.y * (2.0 * r + crossing.y));
        // The far half first, then the near one.
        for (var side = select(1u, 0u, r > 1.0); side < 2u; side++) {
            let seen = select(past_edge, 1.0, side == 1u);
            let point = vec3<f32>(ndc, select(-z, z, side == 1u));
            let q = normalize((eye_rotation * vec4<f32>(point, 0.0)).xyz);
            var amount = seen * path;
            if (layer.hemisphere != 0.0) {
                amount *= smooth_step(layer.from_latitude, layer.from_latitude + 0.12,
                    layer.hemisphere * dot(q, pole));
            }
            if (amount <= 0.0) { continue; }
            // Broad gaps, and finer waves where the view is not along the layer.
            let broad = snoise(q * 3.1 + offset) + 0.5 * snoise(q * 7.3 - offset);
            let ripples = snoise(vec3<f32>(q.x * 23.0, q.y * 61.0, q.z * 23.0) + offset)
                * (1.0 - smooth_step(0.004, 0.02, pixel)) * smooth_step(0.05, 0.4, z);
            amount *= max(1.0 + layer.waves * (0.75 * broad + 0.5 * ripples), 0.0);
            let elevation = dot(point, sun) / length(point);
            if (layer.depth > 0.0) {
                var sunlight = sunlight_above_air(point, sun);
                if (hazy) {
                    // The global haze stands in the way too, from where the
                    // sun is level with the layer.
                    let level = sqrt(2.0 * haze_scale_height());
                    sunlight *= mix(1.0, past_haze(length(cross(point, sun))),
                        smooth_step(level, -level, elevation));
                }
                let alpha = 1.0 - exp(-layer.depth * amount);
                let light = layer.color * star_color() * sun_irradiance()
                    * henyey_greenstein(-sun.z, layer.asymmetry) * sunlight;
                color = color * (1.0 - alpha * (1.0 - layer.asymmetry)) + light * alpha;
                past_everything *= 1.0 - alpha * (1.0 - layer.asymmetry);
            }
            // Many thousand times fainter than daylight, like the auroras.
            color += layer.color * layer.glow * amount * smooth_step(0.10, -0.20, elevation);
        }
    }
    return color;
}

fn compute_temperature(sphere_pos: vec3<f32>, height: f32, season: f32) -> f32 {
    let effective_lat = climate_latitude(sphere_pos, uniforms.axial_tilt_rad);
    let lat_normalized = min(abs(climate_thermal_latitude(sphere_pos, uniforms.axial_tilt_rad, season)) / 1.5707963, 1.0);
    let baseline = climate_temperature(sphere_pos, height, uniforms.ocean_level, uniforms.base_temp_c, uniforms.axial_tilt_rad, season,
        uniforms.atm_pressure);

    // Preview-only diagnostic ocean-current anomaly, separate from shared baseline.
    // === Ocean current approximation ===
    // Western coasts → warm poleward currents (Gulf Stream, Kuroshio)
    // Eastern coasts → cold equatorward currents (California, Benguela)
    // Wind-derived "east" direction: Ekman transport deflects surface water 90° from wind.
    // Using wind direction makes currents respond to pressure-derived wind patterns.
    var current_temp = 0.0;
    let is_ocean = height < uniforms.ocean_level;
    if (is_ocean) {
        // Wind-derived east: perpendicular to wind on the tangent plane
        // This approximates Ekman transport direction
        let wind_tang = sample_wind_tangent(sphere_pos);
        let east_dir = normalize(cross(sphere_pos, wind_tang));

        // Detect land proximity using CONTINENTALITY cubemap — no ghost rings.
        // Continentality is smoothly diffused (80 iterations), so probing east/west
        // gives a gradual signal instead of the discrete steps from height probes.
        var land_east_score: f32;
        var land_west_score: f32;
        if (uniforms.cloud_advection > 0.5) {
            // Probe continentality at two distances for broad + near detection
            let cont_e1 = sample_continentality(normalize(sphere_pos + east_dir * 0.08));
            let cont_w1 = sample_continentality(normalize(sphere_pos - east_dir * 0.08));
            let cont_e2 = sample_continentality(normalize(sphere_pos + east_dir * 0.18));
            let cont_w2 = sample_continentality(normalize(sphere_pos - east_dir * 0.18));
            // Smooth ramp: higher continentality = more definitely land in that direction
            land_east_score = smooth_step(0.0, 0.4, cont_e1 * 0.6 + cont_e2 * 0.4);
            land_west_score = smooth_step(0.0, 0.4, cont_w1 * 0.6 + cont_w2 * 0.4);
        } else {
            // Fallback without cubemap: single smooth probe
            let ol = uniforms.ocean_level;
            let he = textureSample(height_tex, height_sampler, normalize(sphere_pos + east_dir * 0.12)).r;
            let hw = textureSample(height_tex, height_sampler, normalize(sphere_pos - east_dir * 0.12)).r;
            land_east_score = smooth_step(ol - 0.03, ol + 0.10, he);
            land_west_score = smooth_step(ol - 0.03, ol + 0.10, hw);
        }

        let season_angle = (uniforms.season - 0.5) * 2.0;
        let winter_boost = 1.0 + clamp(-effective_lat * season_angle * 2.0, 0.0, 0.5);
        let lat_strength = 1.0 - abs(lat_normalized);

        // Western boundary current (Gulf Stream): warm where land is to the WEST
        current_temp += land_west_score * 4.0 * lat_strength * winter_boost;
        // Eastern boundary current (California): cold upwelling where land is to the EAST
        current_temp -= land_east_score * 3.0 * lat_strength * winter_boost;
    }

    return baseline + current_temp;
}

fn thermal_latitude(sphere_pos: vec3<f32>, season: f32) -> f32 {
    return climate_thermal_latitude(sphere_pos, uniforms.axial_tilt_rad, season);
}

fn compute_sea_level_temperature(sphere_pos: vec3<f32>, season: f32) -> f32 {
    return climate_sea_level_temperature(sphere_pos, uniforms.base_temp_c, uniforms.axial_tilt_rad, season,
        uniforms.atm_pressure);
}

fn preview_ice(p: vec3<f32>, bed: f32) -> IceSurface {
    return climate_ice_surface(p, bed, uniforms.ocean_level, uniforms.base_temp_c,
        uniforms.axial_tilt_rad, uniforms.season, uniforms.surface_seed, uniforms.ocean_fraction,
        uniforms.atm_pressure);
}

fn sample_frozen_surface(direction: vec3<f32>) -> f32 {
    let p = normalize(direction);
    let bed = sample_surface_height(p);
    if (uniforms.show_ice < 0.5 || (uniforms.show_biomes < 0.5 && uniforms.show_water < 0.5)) {
        return bed;
    }
    return climate_frozen_height(p, bed, uniforms.ocean_level, uniforms.base_temp_c,
        uniforms.axial_tilt_rad, uniforms.season, uniforms.surface_seed, uniforms.ocean_fraction,
        uniforms.atm_pressure);
}

fn wind_height_sample(direction: vec3<f32>) -> f32 {
    return textureSample(height_tex, height_sampler, direction).r;
}

// ---- Hadley cell moisture ----
fn hadley_cell_moisture(latitude_rad: f32) -> f32 {
    let lat_deg = abs(latitude_rad) * 180.0 / 3.14159;
    let hadley_lat = preview_hadley_top();
    let polar_lat = preview_subpolar_lat();

    // ITCZ: tropical wet belt (always centered near equator)
    let itcz_wet = exp(-lat_deg * lat_deg / 200.0) * 200.0;
    // Subtropical dry: centered at Hadley cell top (rotation-dependent)
    let subtropical_dry = -80.0 * exp(-((lat_deg - hadley_lat) * (lat_deg - hadley_lat)) / 60.0);
    // Mid-latitude wet belt: between Hadley top and subpolar low
    let midlat_center = (hadley_lat + polar_lat) * 0.5;
    let polar_front_wet = 90.0 * exp(-((lat_deg - midlat_center) * (lat_deg - midlat_center)) / 200.0);
    // Polar drying
    let polar_dry = -60.0 * smooth_step(polar_lat + 5.0, polar_lat + 25.0, lat_deg);
    // Higher base ensures most temperate land has enough moisture for vegetation
    return max(itcz_wet + subtropical_dry + polar_front_wet + polar_dry + 90.0, 10.0);
}


fn compute_moisture(sphere_pos: vec3<f32>, height: f32, season: f32) -> f32 {
    let tilt = uniforms.axial_tilt_rad;
    let tilted_y = sphere_pos.y * cos(tilt) + sphere_pos.z * sin(tilt);
    let effective_lat = asin(clamp(tilted_y, -1.0, 1.0));

    // Shift Hadley cells with thermal equator (same sub-solar shift as temperature)
    let season_angle = (season - 0.5) * 2.0;
    let sub_solar_lat = tilt * season_angle;

    // Monsoon: ITCZ shifts poleward over large continents in summer.
    // Uses smooth land detection to avoid continent-shaped artifacts in cloud coverage.
    var land_score: f32;
    if (uniforms.cloud_advection > 0.5) {
        land_score = sample_continentality_wide(sphere_pos);
    } else {
        // Smooth height transition — NOT binary select which creates continent outlines
        let local_h = textureSample(height_tex, height_sampler, sphere_pos).r;
        land_score = smooth_step(uniforms.ocean_level - 0.05, uniforms.ocean_level + 0.20, local_h) * 0.5;
    }
    // Reduced magnitude (was 15°): only deep interior (land_score > 0.5) shifts ITCZ noticeably
    let monsoon_pull = land_score * 8.0 * 3.14159 / 180.0 * season_angle;
    let thermal_lat = effective_lat - sub_solar_lat - monsoon_pull;

    // Share the regional climate with the weather's vegetation source.
    var moisture = climate_regional_moisture(sphere_pos, thermal_lat,
        preview_hadley_top(), preview_subpolar_lat(), uniforms.surface_seed, uniforms.ocean_fraction);

    // === Coast/interior moisture gradient ===
    // GPU-computed continentality (0=coast/ocean, ~0.8=deep interior) from cubemap
    // provides a much better signal than inline neighbor sampling, using 80 iterations
    // of diffusion. Wide-blur sample prevents moisture from tracking fine coastline detail.
    let is_land = height > uniforms.ocean_level;
    if (is_land) {
        var continentality: f32;
        if (uniforms.cloud_advection > 0.5) {
            continentality = sample_continentality_wide(sphere_pos);
        } else {
            // Fallback: 4-neighbor coast detection
            let step = 0.06;
            let h_e = textureSample(height_tex, height_sampler, sphere_pos + vec3<f32>(step, 0.0, 0.0)).r;
            let h_w = textureSample(height_tex, height_sampler, sphere_pos + vec3<f32>(-step, 0.0, 0.0)).r;
            let h_n = textureSample(height_tex, height_sampler, sphere_pos + vec3<f32>(0.0, step, 0.0)).r;
            let h_s = textureSample(height_tex, height_sampler, sphere_pos + vec3<f32>(0.0, -step, 0.0)).r;
            var ocean_count = 0.0;
            if (h_e < uniforms.ocean_level) { ocean_count += 1.0; }
            if (h_w < uniforms.ocean_level) { ocean_count += 1.0; }
            if (h_n < uniforms.ocean_level) { ocean_count += 1.0; }
            if (h_s < uniforms.ocean_level) { ocean_count += 1.0; }
            continentality = 1.0 - ocean_count / 4.0;
        }

        // Coast stays moist, deep interior dries out
        // continentality 0=coast → penetration 1.0, continentality 0.8+ → penetration 0.55
        let penetration = mix(1.0, 0.55, smooth_step(0.1, 0.7, continentality));
        moisture *= penetration;

        // === Rain shadow from mountains (>2km relief) ===
        let tangent_wind = sample_wind_tangent(sphere_pos);
        let upwind_pos = normalize(sphere_pos - tangent_wind * 0.08);
        let crosswind = cross(sphere_pos, tangent_wind) * 0.025;
        let upwind_h = (textureSample(height_tex, height_sampler, upwind_pos).r * 2.0
            + textureSample(height_tex, height_sampler, normalize(upwind_pos + crosswind)).r
            + textureSample(height_tex, height_sampler, normalize(upwind_pos - crosswind)).r) * 0.25;
        let upwind_elev = max(upwind_h - uniforms.ocean_level, 0.0);
        let my_elevation = max(height - uniforms.ocean_level, 0.0);
        if (upwind_elev > my_elevation + 0.02) {
            let relief = upwind_elev - my_elevation;
            let shadow_strength = smooth_step(0.02, 0.25, relief) * 0.55;
            moisture *= (1.0 - shadow_strength);
        }
    } else {
        moisture *= 1.3; // Over ocean
    }

    // Pressure-dependent precipitation scaling (ExoPlaSim: precip ~ P^(-0.5))
    // Thinner atmospheres cycle water faster → more precipitation per unit moisture
    // Thicker atmospheres suppress evaporation → less precipitation
    moisture *= climate_water_cycle(uniforms.atm_pressure);

    return clamp(moisture, 0.0, 400.0);
}

// Clean grayscale elevation — pure height visualization
// Maps terrain range (~-0.5 to ~0.8) to full 0..1 grayscale
fn height_color(h: f32, ocean_level: f32) -> vec3<f32> {
    let v = clamp((h + 0.5) / 1.3, 0.0, 1.0);
    return vec3<f32>(v, v, v);
}

// ---- Terrain normal from height cubemap ----
// Steepest slope the lighting shows.
const STEEPEST_RELIEF: f32 = 1.2;
// Slopes that carry the light and shade seen from orbit are a few hundred
// metres long, far finer than the height map.
const LIT_RELIEF_KM: f32 = 0.25;
// Whole mountain ranges, in steps of the finest slope.
const RANGE_STEPS: f32 = 4.0;
// Share of the unresolved relief on ground at sea level.
const PLAINS_RELIEF: f32 = 0.35;
// Turns of 15 and 45 degrees keep the slope samples off the lines of the
// height map and spread them over twelve directions.
const FINE_RING: vec2<f32> = vec2<f32>(0.9659258, 0.2588190);
const RANGE_RING: vec2<f32> = vec2<f32>(0.7071068, 0.7071068);

// Eroded land is rough at every scale: over a distance d its height changes by
// about d^0.5 (Hurst exponent 0.5), so slopes grow as d^-0.5 when the ruler
// shrinks. Restores the slope that a step this long averages away.
fn unresolved_relief_gain(step: f32) -> f32 {
    return sqrt(max(step * uniforms.planet_radius_km / LIT_RELIEF_KM, 1.0));
}

// Height gradient (xy) and mean height (z) on a ring of radius `step` around
// `p`. Three axes 60 degrees apart weigh every direction alike; a cross of four
// points favours its own axes and draws squares. `turn` (cosine, sine) rotates
// the ring. The ring is stable at cube seams and bounded at the limb.
fn terrain_gradient(p: vec3<f32>, east: vec3<f32>, north: vec3<f32>, step: f32, turn: vec2<f32>) -> vec3<f32> {
    var axis = turn;
    var gradient = vec2<f32>(0.0);
    var total = 0.0;
    for (var i = 0; i < 3; i++) {
        let offset = (east * axis.x + north * axis.y) * step;
        let ahead = sample_frozen_surface(p + offset);
        let behind = sample_frozen_surface(p - offset);
        gradient += axis * (ahead - behind);
        total += ahead + behind;
        // Next axis, 60 degrees on.
        axis = vec2<f32>(0.5 * axis.x - 0.8660254 * axis.y, 0.8660254 * axis.x + 0.5 * axis.y);
    }
    return vec3<f32>(gradient / (3.0 * step), total / 6.0);
}

fn compute_terrain_normal(sphere_pos: vec3<f32>, geo_normal: vec3<f32>, footprint: f32) -> vec3<f32> {
    // Craters and shields of dry crusts are resolved and lit as they are.
    let eroded = 1.0 - rocky_regolith();
    // A ring of one and a half texels also blurs the squares of the height map.
    let step = max(mix(2.0, 3.0, eroded) / surface_resolution(), footprint);

    // Build tangent frame in CUBEMAP space (consistent with height sampling)
    var up = vec3<f32>(0.0, 1.0, 0.0);
    if (abs(dot(sphere_pos, up)) > 0.99) { up = vec3<f32>(1.0, 0.0, 0.0); }
    let tan_world = normalize(cross(up, sphere_pos));
    let bitan_world = normalize(cross(sphere_pos, tan_world));

    var gradient = terrain_gradient(sphere_pos, tan_world, bitan_world, step, FINE_RING).xy;
    if (eroded > 0.0) {
        // Each scale gets its own gain, so ranges stand out from the grain.
        let range_step = RANGE_STEPS * step;
        let range = terrain_gradient(sphere_pos, tan_world, bitan_world, range_step, RANGE_RING);
        let gain = unresolved_relief_gain(step);
        let restored = gradient * gain + range.xy * (unresolved_relief_gain(range_step) - gain);
        // High ground is cut deeply; plains stay calm.
        let rugged = mix(PLAINS_RELIEF, 1.0, smooth_step(0.0, 0.4, range.z - uniforms.ocean_level));
        gradient = mix(gradient, restored * rugged, eroded);
    }
    gradient *= clamp(uniforms.height_scale, 0.0, 10.0) * 5.0 / max(uniforms.planet_radius_km, 1.0);
    // Steep ground leans over ever more slowly, so cliffs do not turn black.
    let steepness = dot(gradient, gradient) / (STEEPEST_RELIEF * STEEPEST_RELIEF);
    gradient /= sqrt(1.0 + eroded * steepness);

    // Perturbed normal in cubemap/world space
    let perturbed_world = normalize(sphere_pos - tan_world * gradient.x - bitan_world * gradient.y);

    // Transform back to view space using inverse rotation (transpose of orthogonal matrix)
    let inv_rot = transpose(eye_rotation);
    let perturbed_view = normalize((inv_rot * vec4<f32>(perturbed_world, 0.0)).xyz);
    return perturbed_view;
}

fn surface_relief(sphere_pos: vec3<f32>, height: f32) -> vec2<f32> {
    let step = max(0.004, 2.0 / f32(textureDimensions(height_tex).x));
    let frame = tangent_basis(sphere_pos);
    let e = sample_surface_height(sphere_pos + frame[0] * step);
    let w = sample_surface_height(sphere_pos - frame[0] * step);
    let n = sample_surface_height(sphere_pos + frame[1] * step);
    let s = sample_surface_height(sphere_pos - frame[1] * step);
    let slope = length(vec2<f32>(e - w, n - s)) / (2.0 * step);
    let incision = max(min(e, w), min(n, s)) - height;
    let valley = material_ramp(0.001, 0.012, incision);
    return vec2<f32>(slope, valley);
}

fn terrain_slope(sphere_pos: vec3<f32>) -> f32 {
    return surface_relief(sphere_pos, sample_surface_height(sphere_pos)).x;
}

// Mountain snow needs elevation, sustained cold, terrain that can retain it,
// and precipitation. Dry summits still get a sparse residual dusting.
fn mountain_snow_coverage(
    land_height: f32,
    seasonal_temp: f32,
    moisture_cm: f32,
    slope: f32,
) -> f32 {
    let altitude = smooth_step(0.34, 0.82, land_height);
    let thermal = smooth_step(2.0, -14.0, seasonal_temp);
    let slope_retention = smooth_step(5.5, 1.5, slope);
    let moisture_supply = mix(0.12, 1.0, smooth_step(15.0, 75.0, moisture_cm));
    return altitude * thermal * slope_retention * moisture_supply;
}

// ---- Surface roughness from climate and terrain material ----
fn compute_roughness(
    temp_c: f32,
    moisture_cm: f32,
    is_ocean: bool,
    land_height: f32,
    slope: f32,
    mountain_snow: f32,
) -> f32 {
    if (is_ocean) {
        return 0.10;
    }
    // Climate supplies the base material; terrain exposes rough alpine rock on
    // steep high ground, while retained snow restores a smoother surface.
    let desert_rough = smooth_step(50.0, 15.0, moisture_cm) * smooth_step(5.0, 20.0, temp_c); // dry+warm
    let vegetation = smooth_step(30.0, 120.0, moisture_cm) * smooth_step(5.0, 15.0, temp_c); // wet+warm
    let highland_rough = smooth_step(0.35, 0.70, land_height) * 0.08;
    let exposed_rock = smooth_step(0.55, 0.85, land_height) * (1.0 - mountain_snow) * 0.16;
    let slope_rough = smooth_step(0.5, 4.0, slope) * (1.0 - mountain_snow) * 0.18;
    var roughness = 0.55 + highland_rough + exposed_rock + slope_rough;
    roughness += desert_rough * 0.25; // desert roughens
    roughness -= vegetation * 0.15; // dense vegetation slightly smoother
    roughness = mix(roughness, 0.65, mountain_snow);
    // Per-pixel noise from spatial position (NOT temp/moisture which creates sharp biome edges)
    roughness += snoise(vec3<f32>(temp_c * 0.02 + moisture_cm * 0.005, moisture_cm * 0.01 - temp_c * 0.01, temp_c * 0.015)) * 0.06;
    return clamp(roughness, 0.15, 0.85);
}

// ---- Terrain ambient occlusion ----
// Samples height neighbors to darken valleys and crevices.
fn compute_ao(sphere_pos: vec3<f32>) -> f32 {
    let h_center = sample_frozen_surface(sphere_pos);

    // Two-radius sampling: wide for broad valleys, narrow for crevices
    // Both use soft thresholds to avoid pixelated edges
    var occlusion = 0.0;

    // Wide radius: catches broad valley shading (smooth)
    let wide = 0.012;
    let w_offsets = array<vec3<f32>, 4>(
        vec3<f32>(wide, 0.0, 0.0), vec3<f32>(-wide, 0.0, 0.0),
        vec3<f32>(0.0, wide, 0.0), vec3<f32>(0.0, -wide, 0.0)
    );
    for (var i = 0; i < 4; i++) {
        let neighbor = sample_frozen_surface(sphere_pos + w_offsets[i]);
        let height_diff = max(neighbor - h_center, 0.0);
        occlusion += smooth_step(0.0, 0.15, height_diff) * 0.5; // gentle, wide contribution
    }

    // Narrow radius: catches local detail (subtle)
    let narrow = 0.005;
    let n_offsets = array<vec3<f32>, 4>(
        vec3<f32>(narrow, narrow, 0.0) * 0.707, vec3<f32>(-narrow, narrow, 0.0) * 0.707,
        vec3<f32>(narrow, -narrow, 0.0) * 0.707, vec3<f32>(-narrow, -narrow, 0.0) * 0.707
    );
    for (var j = 0; j < 4; j++) {
        let neighbor = sample_frozen_surface(sphere_pos + n_offsets[j]);
        let height_diff = max(neighbor - h_center, 0.0);
        occlusion += smooth_step(0.0, 0.10, height_diff) * 0.3; // subtle, tight contribution
    }

    // Softer darkening: max ~60% darken (was 80%), higher floor
    let ao = 1.0 - occlusion * 0.08;
    return clamp(ao, 0.4, 1.0);
}

// ---- PBR: GGX normal distribution ----
fn ggx_distribution(n_dot_h: f32, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let a2 = a * a;
    let d = n_dot_h * n_dot_h * (a2 - 1.0) + 1.0;
    return a2 / max(3.14159 * d * d, 1.0e-9);
}

// Smith's separable GGX visibility term prevents grazing-angle energy spikes.
fn ggx_smith_g1(n_dot_x: f32, roughness: f32) -> f32 {
    let a = roughness * roughness;
    let nd = clamp(n_dot_x, 0.0, 1.0);
    return 2.0 * nd / max(nd + sqrt(a * a + (1.0 - a * a) * nd * nd), 1.0e-4);
}

fn ggx_smith_visibility(n_dot_l: f32, n_dot_v: f32, roughness: f32) -> f32 {
    return ggx_smith_g1(n_dot_l, roughness) * ggx_smith_g1(n_dot_v, roughness);
}

// ---- PBR: Schlick Fresnel ----
fn fresnel_schlick(h_dot_v: f32, f0: f32) -> f32 {
    return f0 + (1.0 - f0) * pow(1.0 - h_dot_v, 5.0);
}

// ---- Urban density: procedural city placement ----
// Returns 0.0 (wilderness) to 1.0 (dense urban). Based on climate habitability.
// Worlds hot enough to melt keep one side toward their star, so the magma
// ocean stays below the sun.
fn preview_magma(rotated: vec3<f32>, normal: vec3<f32>, light: vec3<f32>) -> RockyMagma {
    return rk_magma(rotated, uniforms.surface_seed, uniforms.rocky_insolation,
        dot(normal, light), rk_ramp(0.1, 0.65, normal.z));
}

fn compute_urban_density(sphere_pos: vec3<f32>, height: f32) -> f32 {
    let dev = uniforms.night_lights;
    if (dev <= 0.0) { return 0.0; }

    // Only on land
    if (height <= uniforms.ocean_level) { return 0.0; }

    let land_h = (height - uniforms.ocean_level) / max(1.0 - uniforms.ocean_level, 0.01);
    let temp = compute_temperature(sphere_pos, height, 0.5);

    // Habitability score — restrict to temperate zones (no arctic/cold cities)
    var score = 0.0;
    // Temperate climate: must be warm enough (8-25°C sweet spot)
    score += smooth_step(8.0, 18.0, temp) * smooth_step(35.0, 22.0, temp) * 0.4;
    // Low elevation preferred
    score += (1.0 - smooth_step(0.0, 0.25, land_h)) * 0.2;
    // Coastal boost
    let stp = 0.06;
    let h_e = textureSample(height_tex, height_sampler, sphere_pos + vec3<f32>(stp, 0.0, 0.0)).r;
    let h_w = textureSample(height_tex, height_sampler, sphere_pos + vec3<f32>(-stp, 0.0, 0.0)).r;
    let h_n = textureSample(height_tex, height_sampler, sphere_pos + vec3<f32>(0.0, stp, 0.0)).r;
    let h_s = textureSample(height_tex, height_sampler, sphere_pos + vec3<f32>(0.0, -stp, 0.0)).r;
    var ocean_near = 0.0;
    if (h_e < uniforms.ocean_level) { ocean_near += 1.0; }
    if (h_w < uniforms.ocean_level) { ocean_near += 1.0; }
    if (h_n < uniforms.ocean_level) { ocean_near += 1.0; }
    if (h_s < uniforms.ocean_level) { ocean_near += 1.0; }
    score += min(ocean_near / 2.0, 1.0) * 0.25;
    // Hard cutoff: no cities below 5°C mean annual
    score *= smooth_step(3.0, 10.0, temp);

    // City pattern: web/dot network instead of blobs
    // Very high frequency for tiny dots
    let dots = snoise(sphere_pos * 120.0) * 0.5 + 0.5;
    let dots2 = snoise(sphere_pos * 250.0 + vec3<f32>(7.3, 2.1, 5.9)) * 0.5 + 0.5;
    // Web-like connections: abs(noise) creates thin lines at zero crossings
    let web1 = 1.0 - abs(snoise(sphere_pos * 60.0 + vec3<f32>(3.1, 8.7, 1.3))) * 2.0;
    let web2 = 1.0 - abs(snoise(sphere_pos * 130.0 + vec3<f32>(11.3, 4.7, 7.1))) * 2.0;
    let webs = max(max(web1, 0.0), max(web2, 0.0));
    // Combine dots + webs
    let city_pattern = max(dots * dots2 * 1.5, webs * 0.6);

    // Cubic dev ramp: very sparse at low values, rapidly grows near 1.0
    // 0.01→0.000001, 0.1→0.001, 0.5→0.125, 1.0→1.0
    let dev_scaled = dev * dev * dev;
    let urban_raw = score * city_pattern;
    let threshold = (1.0 - dev_scaled) * 0.45;
    return smooth_step(threshold, threshold + 0.04, urban_raw);
}

// ---- Starfield + sun orb background ----
// Angle from where the ray points in the sky to the star, in the ray's frame,
// for a sky at `picture`. The air bends rays toward the planet, which lifts and
// flattens a setting sun.
fn star_offset(eye: Look) -> vec2<f32> {
    var toward = eye_sun.xy / -eye_sun.z;
    if (uniforms.camera_distance <= 0.0) { toward -= eye.picture * planet_edge_tangent(); }
    let r = length(eye.ndc);
    // Just inside the planet's edge too: a pixel there still shows some sky.
    // Without the branch the whole shader ran 40% slower on an RTX 4090.
    if (r > 0.99) {
        toward += eye.ndc / r * uniforms.air_refraction * exp(min(1.0 - r, 0.0) / atmosphere_scale_height());
    }
    return toward;
}

struct StarDisk {
    // As bright as it is: against a white surface under its light, the more the
    // smaller it looks.
    light: vec3<f32>,
    // Share of the pixel that shows it.
    cover: f32,
}

// `pixel` is an angle, `pixel_away` how much `away`, the angle to the star,
// changes over one pixel. The air squeezes a setting star, which makes that
// larger. `above` is the share of the pixel above the planet's edge.
fn star_disk(away: f32, pixel: f32, pixel_away: f32, above: f32) -> StarDisk {
    if (eye_sun.z >= 0.0 || uniforms.star_radius <= 0.0) { return StarDisk(vec3<f32>(0.0), 0.0); }
    // A star smaller than a pixel keeps its light, spread over the pixel.
    let drawn = max(uniforms.star_radius, 0.7 * pixel);
    // A quarter turn from the star the angle jumps to infinity, hence the limit.
    let soft = 0.7 * clamp(pixel_away, pixel, 10.0 * pixel);
    let cover = above * (1.0 - smooth_step(drawn - soft, drawn + soft, away));
    if (cover <= 0.0) { return StarDisk(vec3<f32>(0.0), 0.0); }
    // The edge shows higher, cooler layers: darker, and most of all in blue.
    let across = min(away / drawn, 1.0);
    let darkening = vec3<f32>(0.5, 0.6, 0.75);
    let limb = (1.0 - darkening * (1.0 - sqrt(1.0 - across * across))) / (1.0 - darkening / 3.0);
    return StarDisk(star_color() * limb * sun_irradiance() / (3.14159 * drawn * drawn), cover);
}

// Lays the star's disk over what else the pixel shows and applies the tone
// curve (Reinhard). The disk is thousands of times brighter than white, so a
// sliver of it would fill the pixel: its edge is smooth only when the two mix
// after the curve.
fn tone_with_star(color: vec3<f32>, disk: StarDisk) -> vec3<f32> {
    let toned = color / (color + vec3<f32>(1.0));
    if (disk.cover <= 0.0) { return toned; }
    // The curve would turn even a red disk white. Its brightest channel stops
    // just short of that, and the others follow.
    var bright = color + disk.light * past_everything;
    bright *= min(24.0 / max(max(max(bright.r, bright.g), bright.b), 1.0e-6), 1.0);
    return mix(toned, bright / (bright + vec3<f32>(1.0)), disk.cover);
}

// Light left of a ray that grazes the planet at distance `r` from its middle,
// after the whole way through the air.
fn past_air(r: f32) -> vec3<f32> {
    if (r <= 1.0) { return vec3<f32>(0.0); }
    var light = vec3<f32>(1.0);
    let altitude = r - 1.0;
    if (has_visible_air() && altitude < uniforms.atmosphere_height) {
        let horizon = sqrt(altitude * (2.0 + altitude));
        let tangent = sqrt(uniforms.atmosphere_height * (2.0 + uniforms.atmosphere_height));
        let nearest = uniforms.atmosphere_height - altitude;
        let shell = nearest * (2.0 + uniforms.atmosphere_height + altitude);
        let half_way = sample_air_table(air_transmittance_tex, vec2<f32>(
            (sqrt(max(shell, 0.0)) - nearest) / max(horizon + tangent - nearest, 1.0e-6), horizon / tangent));
        light = half_way * half_way;
    }
    if (WITH_HAZE && uniforms.haze > 0.0) { light *= past_haze(r); }
    return light;
}

struct VisibleStar {
    // Relative to the light above the air.
    light: vec3<f32>,
    // Direction in which the camera sees it.
    toward: vec3<f32>,
}

// Starlight that reaches the camera past the planet and its air.
fn starlight_at_camera() -> VisibleStar {
    let distance = select(uniforms.camera_distance, 10.0, uniforms.camera_distance <= 0.0);
    let sun = normalize(uniforms.light_dir);
    if (sun.z >= -0.01) { return VisibleStar(vec3<f32>(0.0), sun); }
    let from_middle = atan2(length(sun.xy), -sun.z);
    var light = vec3<f32>(0.0);
    var weights = 0.0;
    var lifted = 0.0;
    for (var i = 0u; i < 11u; i++) {
        let across = (f32(i) - 5.0) / 5.5;
        let weight = sqrt(1.0 - across * across);
        let angle = from_middle + across * uniforms.star_radius;
        // The lowest point of the bent ray from that part of the disk.
        let straight = distance * sin(angle);
        let reach = max(distance * cos(angle), 0.0) * uniforms.air_refraction;
        var low = straight;
        var high = straight + reach;
        for (var k = 0u; k < 8u; k++) {
            let r = 0.5 * (low + high);
            if (r - reach * exp((1.0 - max(r, 1.0)) / atmosphere_scale_height()) < straight) { low = r; } else { high = r; }
        }
        let part = weight * past_air(low);
        light += part;
        lifted += dot(part, vec3<f32>(1.0)) * (asin(min(low / distance, 1.0)) - asin(min(straight / distance, 1.0)));
        weights += weight;
    }
    let seen = from_middle + lifted / max(dot(light, vec3<f32>(1.0)), 1.0e-6);
    let sideways = sun.xy / max(length(sun.xy), 1.0e-6);
    return VisibleStar(light / weights, vec3<f32>(sideways * sin(seen), -cos(seen)));
}

// Light that the lens scatters around the star. It depends on the picture, not
// on the sky, like the glare in a photograph.
fn star_glare(picture: vec2<f32>) -> vec3<f32> {
    if (uniforms.star_glare <= 0.0) { return vec3<f32>(0.0); }
    let star = starlight_at_camera();
    let light = star_color() * star.light;
    let sun = star.toward;
    if (all(light <= vec3<f32>(0.0))) { return vec3<f32>(0.0); }
    var place: vec2<f32>;
    if (uniforms.camera_distance <= 0.0) {
        place = sun.xy / -sun.z / planet_edge_tangent();
    } else {
        let seen = sun * camera_axes();
        if (seen.z >= -0.01) { return vec3<f32>(0.0); }
        place = seen.xy / -seen.z / camera_scale() - vec2<f32>(uniforms.pan_x, uniforms.pan_y) / uniforms.zoom;
    }
    // Distance on the picture, 1 from its middle to its edge.
    let away = length(picture - place) * uniforms.zoom * 0.85;
    let bloom = STAR_BLOOM / pow(1.0 + away * away / (STAR_BLOOM_SIZE * STAR_BLOOM_SIZE), 1.5);
    let veil = STAR_VEIL * exp(-3.0 * away);
    // Grain keeps the faint slope from showing steps.
    let grain = fract(sin(dot(picture * uniforms.zoom, vec2<f32>(127.1, 311.7))) * 43758.5453) - 0.5;
    return uniforms.star_glare * light * (bloom + veil) * (1.0 + 0.1 * grain);
}

const STAR_BLOOM: f32 = 3.0;
const STAR_BLOOM_SIZE: f32 = 0.02;
const STAR_VEIL: f32 = 0.004;

fn starfield(picture: vec2<f32>) -> vec3<f32> {
    var bg = vec3<f32>(0.0, 0.0, 0.0); // pure black space

    // Stars: hash-based bright dots at pseudo-random positions
    // Quantize picture to a grid, hash each cell to decide if it has a star
    let star_scale = 120.0; // density: higher = more stars
    let cell = floor(picture * star_scale);
    let cell_uv = fract(picture * star_scale); // position within cell [0,1]

    // Hash cell coordinates to get pseudo-random star position + brightness
    let h1 = fract(sin(dot(cell, vec2<f32>(127.1, 311.7))) * 43758.5453);
    let h2 = fract(sin(dot(cell, vec2<f32>(269.5, 183.3))) * 28461.6432);
    let h3 = fract(sin(dot(cell, vec2<f32>(419.2, 371.9))) * 59182.7314);

    // Star exists if hash exceeds threshold (~15% of cells have a star)
    if (h1 > 0.85) {
        let star_size = 0.03 + h1 * 0.04; // tiny points
        // Random position in the cell, whose edge would cut the star.
        let star_pos = mix(vec2<f32>(star_size), vec2<f32>(1.0 - star_size), vec2<f32>(h2, h3));
        let dist = length(cell_uv - star_pos);
        let brightness = (1.0 - smooth_step(0.0, star_size, dist)) * (0.4 + h2 * 0.6);
        // Slight color variation: warm (h3<0.3), blue (h3>0.7), white (middle)
        var star_color = vec3<f32>(1.0);
        if (h3 < 0.3) { star_color = vec3<f32>(1.0, 0.9, 0.7); }
        else if (h3 > 0.7) { star_color = vec3<f32>(0.7, 0.85, 1.0); }
        bg += star_color * brightness;
    }

    return bg;
}

// ---- Main fragment shader ----
// ---- Rocky worlds (rocky.wgsl) ----
// The terrain pass's parameters, so surface units line up with the relief
// in the height cubemap.
fn rocky_params() -> RockyParams {
    var prm: RockyParams;
    prm.seed = uniforms.surface_seed;
    prm.radius_km = max(uniforms.planet_radius_km, 100.0);
    prm.gravity = uniforms.rocky_gravity;
    prm.crater_age = uniforms.rocky_crater_age;
    prm.erosion = uniforms.rocky_erosion;
    prm.mare = uniforms.rocky_mare;
    prm.volcanism = uniforms.rocky_volcanism;
    prm.dichotomy = uniforms.rocky_dichotomy;
    prm.lid = uniforms.rocky_lid;
    prm.min_crater_km = 4.0 * 1.5707963 * prm.radius_km / surface_resolution();
    prm.airless = rocky_airless();
    prm.dust = uniforms.rocky_dust;
    prm.ice = uniforms.rocky_ice;
    return prm;
}

fn rocky_surface_albedo(p: vec3<f32>, height: f32, relief: vec2<f32>) -> vec3<f32> {
    let prm = rocky_params();
    let units = rk_material(p, prm);
    let gradient = relief.x * 5.0 / prm.radius_km;
    return rk_albedo(p, prm, units, gradient, relief.y, height * 5.0, uniforms.rocky_insolation);
}

fn rocky_frost(p: vec3<f32>) -> f32 {
    let pole_temp = uniforms.base_temp_c + 15.0 - 50.0;
    return rk_frost(p, rocky_params(), climate_latitude(p, uniforms.axial_tilt_rad),
        uniforms.axial_tilt_rad, uniforms.season, pole_temp, uniforms.rocky_water_ice);
}

// Horizon visibility toward a direction: march over the height field (with
// the normal map's height exaggeration) and keep the steepest occluder.
// The ground curves away below a straight ray (+d²/2 in planet radii), and
// the shadow edge is softened over the star's disk (0.53° at 1 AU, scaling
// with distance).
fn rocky_horizon(p: vec3<f32>, direction: vec3<f32>, height: f32) -> f32 {
    let sin_e = dot(direction, p);
    if (sin_e > 0.5 || sin_e < -0.1) {
        return 1.0;
    }
    let scale = clamp(uniforms.height_scale, 0.0, 10.0) * 5.0 / max(uniforms.planet_radius_km, 1.0);
    let tangent = direction - p * sin_e;
    let toward = tangent / max(length(tangent), 1.0e-6);
    let tan_e = sin_e / max(sqrt(max(1.0 - sin_e * sin_e, 0.0)), 1.0e-4);
    let texel = 2.0 / surface_resolution();
    // Fine terrain starts closer; longer strides still reach as far.
    let coarse_texel = 2.0 / f32(textureDimensions(height_tex).x);
    let stride = 1.45 * select(1.0, pow(coarse_texel / texel, 1.0 / 13.0), coarse_texel > texel);
    let z0 = height * scale;
    let disk = 0.0093 * sqrt(max(uniforms.rocky_insolation, 0.0));
    var lit = 1.0;
    var distance = texel;
    for (var i = 0u; i < 14u; i++) {
        let q = normalize(p + toward * distance);
        let z = sample_surface_height(q) * scale;
        let ray = z0 + distance * tan_e + 0.5 * distance * distance;
        let penumbra = max(distance * disk, 1.0e-6);
        lit = min(lit, clamp((ray - z) / penumbra + 0.5, 0.0, 1.0));
        distance *= stride;
    }
    return lit;
}

// Cast shadows of the relief at low sun, the signature of airless
// terminators. Where the viewer cannot see the point, the pixel shows the
// occluder instead. Near zero phase that occluder is the shadow's lit
// caster (a shadow lies behind it), so the full-phase limb stays evenly
// bright; toward quadrature the occluder is as likely shadowed as the point.
fn rocky_terrain_shadow(p: vec3<f32>, sun_world: vec3<f32>, view_world: vec3<f32>, height: f32) -> f32 {
    let lit = rocky_horizon(p, sun_world, height);
    if (lit >= 1.0) {
        return 1.0;
    }
    let caster_seen = smooth_step(0.5, 1.0, dot(sun_world, view_world));
    if (caster_seen <= 0.0) {
        return lit;
    }
    let hidden = 1.0 - rocky_horizon(p, view_world, height);
    return 1.0 - (1.0 - lit) * (1.0 - hidden * caster_seen);
}

// Geologic units: highlands tan, lowland plains green, volcanic provinces
// red, maria blue, fresh craters white, rays yellow; shaded by elevation.
fn rocky_geology(p: vec3<f32>, height: f32) -> vec3<f32> {
    let units = rk_material(p, rocky_params());
    var color = vec3<f32>(0.62, 0.55, 0.42);
    color = mix(color, vec3<f32>(0.34, 0.58, 0.32), units.provinces.plains);
    color = mix(color, vec3<f32>(0.80, 0.28, 0.16), units.provinces.volcanic);
    color = mix(color, vec3<f32>(0.16, 0.24, 0.50), units.provinces.mare);
    color = mix(color, vec3<f32>(0.96), units.fresh);
    color = mix(color, vec3<f32>(1.0, 0.85, 0.30), units.ray * 0.8);
    return color * (0.7 + 0.3 * clamp(height * 0.5 + 0.5, 0.0, 1.0));
}

// ---- Giant planets (giant.wgsl) ----
fn giant_params() -> GiantParams {
    var prm: GiantParams;
    prm.seed = uniforms.surface_seed;
    prm.envelope = giant_envelope();
    prm.ice = uniforms.giant_ice;
    prm.temperature = uniforms.giant_temperature;
    prm.bands = uniforms.giant_bands;
    prm.haze = uniforms.giant_haze;
    prm.storms = uniforms.giant_storms;
    prm.storm_size = uniforms.storm_size;
    prm.storm_strength = uniforms.giant_storm_strength;
    prm.equator = 1.0 - 2.0 * uniforms.giant_ice;
    prm.tilt = uniforms.axial_tilt_rad;
    prm.season = uniforms.season;
    return prm;
}

// ---- Rings ----
// A thin ring of icy particles in the equatorial plane (Saturn's main
// rings: C 1.24-1.53, B 1.53-1.95, Cassini Division 1.96-2.03, A 2.03-2.27
// planet radii; Miller et al. 2024). The normal optical depth follows that
// template stretched over the inner-outer span, with seeded ringlets and
// gaps; dense rings are reddish (organics in the ice), sparse ones darker
// and greyer. Single scattering in a thin layer (Chandrasekhar; Cuzzi et
// al. 1984) with a Lambert-sphere particle phase function, an opposition
// surge and a multiple-scattering gain for dense rings.

// Spin axis in view space: the planet frame's tilted pole (climate.wgsl)
// carried through the view rotation.
fn ring_normal() -> vec3<f32> {
    let pole = vec3<f32>(0.0, cos(uniforms.axial_tilt_rad), sin(uniforms.axial_tilt_rad));
    return normalize(pole * mat3x3<f32>(eye_rotation[0].xyz, eye_rotation[1].xyz,
        eye_rotation[2].xyz));
}

fn ring_hash(x: f32) -> f32 {
    return fract(sin(x * 127.1 + f32(uniforms.surface_seed % 4096u) * 0.731) * 43758.5453);
}

// Normal optical depth at radius r (planet radii).
fn ring_optical_depth(r: f32) -> f32 {
    let span = uniforms.ring_outer - uniforms.ring_inner;
    if (r < uniforms.ring_inner || r > uniforms.ring_outer || span <= 0.0) {
        return 0.0;
    }
    let f = (r - uniforms.ring_inner) / span;
    // Seeded boundaries around Saturn's: C/B at 0.28, B/Cassini at 0.70,
    // Cassini/A at 0.77.
    let cb = 0.28 + (ring_hash(1.0) - 0.5) * 0.10;
    let bd = 0.70 + (ring_hash(2.0) - 0.5) * 0.08;
    let da = bd + 0.05 + ring_hash(3.0) * 0.04;
    let c_ring = 0.07 + 0.35 * smoothstep(0.55, 0.6, fract(f * 23.0 + ring_hash(4.0)))
        * smoothstep(0.75, 0.7, fract(f * 23.0 + ring_hash(4.0))) * step(0.45, ring_hash(floor(f * 23.0)));
    let b_core = 1.0 + 2.6 * smoothstep(cb, mix(cb, bd, 0.45), f);
    let a_ring = 0.55 - 0.15 * smoothstep(da, 1.0, f);
    var tau = c_ring;
    tau = mix(tau, b_core, smoothstep(cb - 0.004, cb + 0.004, f));
    tau = mix(tau, 0.12, smoothstep(bd - 0.003, bd + 0.003, f));
    tau = mix(tau, a_ring, smoothstep(da - 0.004, da + 0.004, f));
    // Ringlets and plateaux on every scale.
    let fine = snoise(vec3<f32>(f * 180.0, f32(uniforms.surface_seed % 1024u), 0.5)) * 0.5
        + snoise(vec3<f32>(f * 900.0, 3.1, f32(uniforms.surface_seed % 1024u))) * 0.3;
    tau *= max(1.0 + 0.45 * fine, 0.1);
    // Narrow gaps cleared by embedded moons and resonances (Encke, Keeler).
    for (var i = 0u; i < 4u; i++) {
        let center = mix(da + 0.02, 0.995, ring_hash(10.0 + f32(i)));
        let width = 0.002 + 0.004 * ring_hash(20.0 + f32(i));
        tau *= 1.0 - 0.95 * exp(-pow((f - center) / width, 2.0));
    }
    // Soft outer and inner edges at the pixel scale.
    tau *= smoothstep(0.0, 0.004, f) * smoothstep(1.0, 0.996, f);
    return tau * uniforms.ring_opacity;
}

struct RingSample {
    color: vec3<f32>, // radiance (I/F times the star colour), linear
    alpha: f32,       // coverage of what lies behind
    depth: f32,       // view-space z of the hit
    hit: bool,
}

// Particle phase function of a Lambertian sphere, normalised to 4π.
fn ring_particle_phase(phase: f32) -> f32 {
    return 0.8488 * (sin(phase) + (3.14159 - phase) * cos(phase));
}

fn ring_sample(ndc: vec2<f32>, sun_dir: vec3<f32>, s_color: vec3<f32>) -> RingSample {
    var out = RingSample(vec3<f32>(0.0), 0.0, 0.0, false);
    let n = ring_normal();
    if (abs(n.z) < 1.0e-4) {
        return out; // edge-on: a ~10 m thick sheet vanishes
    }
    let z = -(ndc.x * n.x + ndc.y * n.y) / n.z;
    let hit = vec3<f32>(ndc, z);
    let r = length(hit);
    let tau = ring_optical_depth(r);
    if (tau <= 0.0 || r < 1.0) {
        return out;
    }
    let mu = abs(n.z);
    let mu0 = abs(dot(n, sun_dir));
    let lit_face = dot(n, sun_dir) * n.z > 0.0;
    let phase = acos(clamp(sun_dir.z, -1.0, 1.0));
    // Dense rings are reddish ice (A, B), sparse ones darker and greyer (C,
    // Cassini Division).
    let dense = smoothstep(0.15, 1.2, tau);
    let albedo = mix(vec3<f32>(0.34, 0.31, 0.27), vec3<f32>(0.62, 0.54, 0.42), dense);
    let p = ring_particle_phase(phase);
    let surge = 1.0 + 0.6 * exp(-phase / 0.08);
    var reflectance: vec3<f32>;
    if (mu0 < 1.0e-4) {
        reflectance = vec3<f32>(0.0);
    } else if (lit_face) {
        reflectance = albedo * p / 4.0 * mu0 / (mu + mu0)
            * (1.0 - exp(-tau * (1.0 / mu + 1.0 / mu0)));
    } else {
        // Diffuse transmission through the layer to the unlit face.
        var through: f32;
        if (abs(mu0 - mu) < 1.0e-3) {
            through = tau / mu * exp(-tau / mu);
        } else {
            through = mu0 / (mu0 - mu) * (exp(-tau / mu0) - exp(-tau / mu));
        }
        reflectance = albedo * p / 4.0 * through;
    }
    // Multiple scattering between particles brightens dense rings.
    reflectance *= surge * (1.0 + albedo * (1.0 - exp(-tau)));
    // The planet's shadow: a cylinder along the sun direction.
    let along = dot(hit, sun_dir);
    let across = length(hit - sun_dir * along);
    let shadow = select(1.0, smoothstep(0.985, 1.015, across), along < 0.0);
    out.color = reflectance * shadow * s_color * sun_irradiance() / 3.14159;
    out.alpha = 1.0 - exp(-tau / mu);
    out.depth = z;
    out.hit = true;
    return out;
}

// Sunlight reaching view-space point `pos` through the ring plane.
fn ring_sun_transmittance(pos: vec3<f32>, sun_dir: vec3<f32>) -> f32 {
    let n = ring_normal();
    let sun_n = dot(sun_dir, n);
    if (abs(sun_n) < 1.0e-4) {
        return 1.0;
    }
    let s = -dot(pos, n) / sun_n;
    if (s <= 0.0) {
        return 1.0;
    }
    let tau = ring_optical_depth(length(pos + sun_dir * s));
    return exp(-tau / abs(sun_n));
}

fn shade_planet(in: VertexOutput) -> vec4<f32> {
    let body = shade_body(in);
    if (VIEW != 0u || !WITH_RINGS || uniforms.ring_inner <= 0.01
        || uniforms.ring_outer <= uniforms.ring_inner) {
        return body;
    }
    let eye = look(in.uv);
    let ndc = eye.ndc;
    let ring = ring_sample(ndc, eye_sun, star_color());
    // A ring behind the camera is out of sight.
    if (!ring.hit || ring.depth >= eye.camera_z) {
        return body;
    }
    let r2 = dot(ndc, ndc);
    // Hidden where the planet lies in front of the ring.
    if (r2 < 1.0 && ring.depth < sqrt(1.0 - r2)) {
        return body;
    }
    // Over the tonemapped body, as the starfield and atmosphere are.
    let ring_tm = ring.color / (ring.color + vec3<f32>(1.0));
    return vec4<f32>(body.rgb * (1.0 - ring.alpha) + ring_tm, body.a);
}

// Rays averaged in a pixel on the planet's edge.
const EDGE_RAYS: u32 = 4u;

fn shade_body(in: VertexOutput) -> vec4<f32> {
    let eye = look(in.uv);
    let ndc = eye.ndc;
    // Compute derivatives before branch divergence; shared density receives this explicitly.
    var pixel_dx = dpdx(eye.picture);
    var pixel_dy = dpdy(eye.picture);
    let picture_pixel = max(length(pixel_dx), length(pixel_dy));
    let star_away = length(star_offset(eye));
    let star_away_pixel = length(vec2<f32>(dpdx(star_away), dpdy(star_away)));
    // Keep terrain's existing filter unchanged in this cloud-only refinement.
    let terrain_pixel_ray = normalize(vec3<f32>(ndc, 0.5));
    var terrain_pixel_footprint = max(length(dpdx(terrain_pixel_ray)), length(dpdy(terrain_pixel_ray)));
    var pixel_width = picture_pixel;
    if (uniforms.camera_distance > 0.0) {
        // The frame turns from pixel to pixel, so derivatives do not hold.
        pixel_width = ground_pixel(eye, picture_pixel);
        pixel_dx = vec2<f32>(pixel_width, 0.0);
        pixel_dy = pixel_dx.yx;
        terrain_pixel_footprint = max(
            length(normalize(vec3<f32>(ndc + pixel_dx, 0.5)) - terrain_pixel_ray),
            length(normalize(vec3<f32>(ndc + pixel_dy, 0.5)) - terrain_pixel_ray));
    }
    let angular_pixel_footprint = cloud_sphere_pixel_footprint(ndc, pixel_dx, pixel_dy);
    let r2 = dot(ndc, ndc);

    let sun_dir = eye_sun;
    let s_color = star_color();

    // Shell cutoff is supplied from temperature/gravity, separate from density.
    let atm_h = max(uniforms.atmosphere_height, 0.0);
    let atm_radius = 1.0 + atm_h;
    let has_atm = uniforms.atmosphere_density > 0.001 && atm_h > 0.000001;
    let limb_direction = (eye_rotation * vec4<f32>(normalize(vec3<f32>(ndc, 0.0001)), 0.0)).xyz;
    let limb_geometry = sample_weather_cube(weather_geometry_tex, limb_direction);
    let cloud_top_radius = 1.0 + limb_geometry.a / max(uniforms.planet_radius_km, 1.0);
    let visible_cloud_top = select(1.0, cloud_top_radius, WITH_CLOUDS && cloud_display_scale() > 0.0);
    var outer_r = max(select(1.005, atm_radius + 0.015, has_atm), visible_cloud_top);
    if (VIEW == 0u && WITH_HAZE && uniforms.haze > 0.0) {
        outer_r = max(outer_r, haze_top_radius() + 4.0 * haze_scale_height());
    }

    let aurora = VIEW == 0u && WITH_AURORA && uniforms.aurora_strength > 0.0;
    if (aurora) {
        outer_r = max(outer_r, uniforms.aurora_top);
    }
    if (VIEW == 0u && WITH_HIGH_LAYERS) {
        for (var i = 0u; i < 4u; i++) {
            let layer = uniforms.high_layers[i];
            outer_r = max(outer_r, layer.radius + 2.6 * layer.spread);
        }
    }

    // Miss everything — outside both planet and atmosphere → show starfield
    let sky_pixel = picture_pixel * camera_scale();
    // None where even the outermost of the edge's rays below meets the ground:
    // it would pass only the near half of the air and leave the star too bright.
    let above_edge = smooth_step(-0.35, 1.0, (sqrt(r2) - 1.0) / pixel_width);
    let disk = star_disk(star_away, sky_pixel, star_away_pixel, above_edge);
    if (disk.cover > 0.0) { faintest_light = 1.0e-7; }
    let stars = starfield(eye.picture);
    var glare = vec3<f32>(0.0);
    if (VIEW == 0u) { glare = star_glare(eye.picture); }
    if (r2 > outer_r * outer_r || eye.camera_z <= 0.0) {
        return vec4<f32>(tone_with_star(stars + glare, disk), 1.0);
    }

    let hit_planet = r2 < 1.0;

    // Outside the planet's edge only stars lie behind the clouds and air.
    // Limb and disk share one volume composite, which is slow to compile.
    var surface = stars;
    var cloud_radius = visible_cloud_top;
    // At the edge a pixel shows ground, cloud tops and air side by side, and
    // one ray would pick one of them: a saw-tooth. Average a few rays there.
    let r = sqrt(r2);
    // Width of the square pixel across the edge.
    let width = pixel_width * (abs(ndc.x) + abs(ndc.y)) / max(r, 0.5);
    let at_edge = VIEW == 0u && (has_atm || visible_cloud_top > 1.0)
        && r > 1.0 - 0.5 * width && r < visible_cloud_top + 0.5 * width;
    if (hit_planet || (at_edge && r < 1.0 + 0.5 * width)) {
        let ground = ndc * min(1.0, 0.99999 / max(r, 0.5));
        surface = shade_surface(ground, sun_dir, s_color, angular_pixel_footprint, terrain_pixel_footprint);
        if (VIEW != 0u) {
            return vec4<f32>(surface, 1.0);
        }
        let rotated = (eye_rotation * vec4<f32>(normalize(vec3<f32>(ground, sqrt(1.0 - dot(ground, ground)))), 0.0)).xyz;
        let geometry = sample_weather_cube(weather_geometry_tex, rotated);
        cloud_radius = 1.0 + geometry.a / max(uniforms.planet_radius_km, 1.0);
    }
    var color = surface;
    if (VIEW == 0u) {
        let rays = select(1u, EDGE_RAYS, at_edge);
        color = vec3<f32>(0.0);
        for (var i = 0u; i < rays; i++) {
            // Across the edge, where the picture changes.
            let shift = ((f32(i) + 0.5) / f32(rays) - 0.5) * width;
            let ray = ndc * (1.0 + shift / max(r, 0.5));
            let ray2 = dot(ray, ray);
            let hit = ray2 < 1.0;
            // The last ray passes farthest out, where the star would show.
            past_everything = vec3<f32>(1.0);
            color += composite_volumes(select(stars, surface, hit), ray, select(-1.0, sqrt(max(1.0 - ray2, 0.0)), hit),
                cloud_radius, sun_dir, angular_pixel_footprint, eye.camera_z);
        }
        color /= f32(rays);
        if (WITH_HAZE) {
            color = composite_haze(color, ndc, sun_dir, s_color);
        }
        if (WITH_HIGH_LAYERS) {
            color = composite_high_layers(color, ndc, sun_dir, pixel_width);
        }
        if (aurora) {
            color += aurora_glow(ndc, sun_dir, pixel_width, eye.camera_z);
        }
        color += glare;
    }

    color = tone_with_star(color, disk);

    // Edge AA at planet boundary (when no atmosphere provides the transition)
    if (hit_planet && !has_atm) {
        let stars_tm = tone_with_star(stars + glare, disk);
        let edge = select(0.01, min(0.01, 2.0 * pixel_width), uniforms.camera_distance > 0.0);
        let edge_aa = 1.0 - smooth_step(1.0 - edge, 1.0, sqrt(r2));
        color = mix(stars_tm, color, edge_aa);
    }

    return vec4<f32>(color, 1.0);
}

// Linear light leaving the surface or a giant's cloud deck, before clouds and
// air in front of it; the finished colour of the map views.
fn shade_surface(ndc: vec2<f32>, sun_dir: vec3<f32>, s_color: vec3<f32>,
    angular_pixel_footprint: f32, terrain_pixel_footprint: f32) -> vec3<f32> {
    let r2 = dot(ndc, ndc);
    let normal = normalize(vec3<f32>(ndc.x, ndc.y, sqrt(1.0 - r2)));
    let rotated = (eye_rotation * vec4<f32>(normal, 0.0)).xyz;

    // Sample height from pre-computed cubemap
    var height = sample_surface_height(rotated);
    var is_ocean = height < uniforms.ocean_level;
    let river = sample_river(rotated);
    var lake = 0.0;
    var stream = vec2<f32>(0.0);
    if (any(river > vec4<f32>(0.0))) {
        // Fine tiles hold the bumpy ground under a lake; the coarse terrain has
        // its level surface, which decides where the lake is frozen.
        let level = select(height, textureSampleLevel(height_tex, height_sampler, rotated, 0.0).r,
            terrain_pages.tiles > 0u);
        stream = river_cover(river.rg, height - level, angular_pixel_footprint)
            * vec2<f32>(1.0, 1.0 - river.b);
        if (uniforms.show_water > 0.5) {
            lake = lake_cover(river.a, height - level, angular_pixel_footprint);
            // Lakes cover odd hollows below sea level, but not the shore of the sea.
            is_ocean = is_ocean && lake <= 0.5;
            if (is_ocean) {
                lake = 0.0;
            } else {
                height = max(mix(height, level, lake), uniforms.ocean_level);
            }
        }
    }

    let color_var = snoise(rotated * 8.0 + noise_seed_offset(uniforms.surface_seed, 72u));

    let pure_elevation = uniforms.show_biomes < 0.5 && uniforms.show_water < 0.5;
    var surface_color: vec3<f32>;
    var ice_surface = preview_ice(rotated, height);
    if (rocky_regolith() > 0.0) {
        // Dry worlds: polar frost instead of the hydrological ice sheets.
        let frost = rocky_frost(rotated);
        ice_surface.coverage = mix(ice_surface.coverage, frost, rocky_regolith());
        ice_surface.snow = mix(ice_surface.snow, 1.0, rocky_regolith());
    }
    let polar_ice = select(0.0, ice_surface.coverage, uniforms.show_ice > 0.5);
    var terrain_land_height = 0.0;
    var terrain_slope_value = 0.0;
    var mountain_snow = 0.0;

    // Base layer: when biomes OFF, always show clean grayscale elevation for everything
    if (pure_elevation) {
        // Pure elevation mode — no ocean/land distinction, just height
        surface_color = height_color(height, uniforms.ocean_level);
    } else if (is_ocean && uniforms.show_water > 0.5) {
        let depth = clamp((uniforms.ocean_level - height) / max(uniforms.ocean_level + 1.0, 0.5), 0.0, 1.0);
        surface_color = surface_ocean_albedo(rotated, uniforms.surface_seed, depth,
            compute_temperature(rotated, height, uniforms.season));
    } else if (is_ocean) {
        // Water OFF but biomes ON: show height-based grayscale for below-sea-level
        surface_color = height_color(height, uniforms.ocean_level);
    } else {
        let seasonal_temp_local = compute_temperature(rotated, height, uniforms.season);
        let mean_temp = compute_temperature(rotated, height, 0.5);
        let mean_moisture_local = compute_moisture(rotated, height, 0.5);
        terrain_land_height = clamp(
            (height - uniforms.ocean_level) / max(1.0 - uniforms.ocean_level, 0.01), 0.0, 1.0);
        let relief = surface_relief(rotated, height);
        terrain_slope_value = relief.x;
        if (uniforms.show_biomes > 0.5) {
            if (rocky_regolith() < 1.0) {
                surface_color = surface_land_albedo(rotated, uniforms.surface_seed, mean_temp,
                    mean_moisture_local, seasonal_temp_local, terrain_land_height,
                    relief.x, relief.y, uniforms.ocean_fraction, stream);
                surface_color = surface_sand_seas(surface_color, rotated, uniforms.surface_seed,
                    terrain_land_height, relief.x, uniforms.ocean_fraction, uniforms.rocky_dust);
            }
            // Without liquid water there is no soil or life: bare regolith.
            if (rocky_regolith() > 0.0) {
                let regolith = rocky_surface_albedo(rotated, height, relief);
                surface_color = select(mix(surface_color, regolith, rocky_regolith()),
                    regolith, rocky_regolith() >= 1.0);
            }
        } else {
            surface_color = height_color(height, uniforms.ocean_level);
        }
        surface_color = mix(surface_color,
            surface_lake_albedo(rotated, uniforms.surface_seed, seasonal_temp_local), lake);

        mountain_snow = select(
            0.0,
            mountain_snow_coverage(
                terrain_land_height,
                seasonal_temp_local,
                mean_moisture_local,
                terrain_slope_value,
            ),
            uniforms.show_ice > 0.5,
        );
        if (rocky_regolith() > 0.0) {
            mountain_snow *= 1.0 - rocky_regolith();
        }
        if (mountain_snow > 0.0) {
            let fresh_snow = vec3<f32>(0.90, 0.93, 0.96) + vec3<f32>(0.012) * color_var;
            let glacier_blue = vec3<f32>(0.78, 0.86, 0.93);
            let snow_color = mix(fresh_snow, glacier_blue, terrain_land_height * mountain_snow);
            surface_color = mix(surface_color, snow_color, mountain_snow);
        }
        if (river.b > 0.0 && uniforms.show_ice > 0.5) {
            surface_color = mix(surface_color,
                surface_glacier_albedo(seasonal_temp_local, color_var), river.b);
        }

    }

    // One blue-white albedo for the shared ocean/land polar cap boundary.
    if (!pure_elevation && polar_ice > 0.0) {
        var polar_ice_albedo = mix(vec3<f32>(0.56, 0.72, 0.82), vec3<f32>(0.90, 0.93, 0.96),
            ice_surface.snow) + vec3<f32>(color_var * 0.012);
        if (rocky_regolith() > 0.0) {
            // Dusty frost (Mars residual caps ~0.5-0.7 albedo).
            let frost_albedo = vec3<f32>(0.74, 0.71, 0.67) * (1.0 + 0.05 * color_var);
            polar_ice_albedo = mix(polar_ice_albedo, frost_albedo, rocky_regolith());
        }
        surface_color = mix(surface_color, polar_ice_albedo, polar_ice);
    }

    // A giant's cloud deck hides the surface below it.
    let giant = select(0.0, giant_envelope(), !pure_elevation);
    if (giant > 0.0) {
        let deck = gg_albedo(rotated, giant_params(), terrain_pixel_footprint / max(sqrt(1.0 - r2), 0.15));
        surface_color = mix(surface_color, deck, giant);
    }

    // Day-side urban grey patches (gated by show_cities)
    if (uniforms.show_cities > 0.5 && uniforms.night_lights > 0.0 && !is_ocean && giant < 1.0) {
        let urban = compute_urban_density(rotated, height);
        if (urban > 0.01) {
            let concrete = vec3<f32>(0.30, 0.30, 0.31); // cool dark grey
            // Darken toward concrete rather than full replace — preserves some surface variation
            let darkened = mix(surface_color * 0.5, concrete, 0.6);
            surface_color = mix(surface_color, darkened, urban * uniforms.night_lights);
        }
    }

    // Map and debug views
    if (VIEW != 0u) {
        let temp = compute_temperature(rotated, height, uniforms.season);
        let moisture = compute_moisture(rotated, height, uniforms.season);
        var debug_color: vec3<f32>;

        switch (VIEW) {
            case 1u: { let h = (height + 1.0) * 0.5; debug_color = vec3<f32>(h, h, h); }
            case 2u: {
                let t = clamp(temp / 50.0, -1.0, 1.0);
                if (t < 0.0) { debug_color = mix(vec3<f32>(0.0, 0.0, 1.0), vec3<f32>(1.0), t + 1.0); }
                else { debug_color = mix(vec3<f32>(1.0), vec3<f32>(1.0, 0.0, 0.0), t); }
            }
            case 3u: {
                let m = clamp(moisture / 300.0, 0.0, 1.0);
                if (m < 0.5) { debug_color = mix(vec3<f32>(0.6, 0.4, 0.1), vec3<f32>(0.1, 0.6, 0.1), m * 2.0); }
                else { debug_color = mix(vec3<f32>(0.1, 0.6, 0.1), vec3<f32>(0.1, 0.2, 0.8), (m - 0.5) * 2.0); }
            }
            case 4u: {
                let mean_t = compute_temperature(rotated, height, 0.5);
                let mean_m = compute_moisture(rotated, height, 0.5);
                debug_color = surface_land_albedo(rotated, uniforms.surface_seed,
                    mean_t, mean_m, mean_t, terrain_land_height, terrain_slope_value,
                    0.0, uniforms.ocean_fraction,
                    stream);
            }
            case 5u: {
                if (is_ocean) {
                    if (compute_temperature(rotated, height, uniforms.season) < -2.0) { debug_color = vec3<f32>(1.0); }
                    else { debug_color = vec3<f32>(0.0, 0.2, 0.8); }
                } else {
                    if (temp < -15.0) { debug_color = vec3<f32>(0.9, 0.95, 1.0); }
                    else {
                        let lh = clamp((height - uniforms.ocean_level) / max(1.0 - uniforms.ocean_level, 0.01), 0.0, 1.0);
                        debug_color = mix(vec3<f32>(0.2, 0.6, 0.1), vec3<f32>(0.5, 0.3, 0.1), lh);
                    }
                }
            }
            case 6u: {
                // Plate motion: plates tinted over elevation, boundaries colored
                // by type (convergent red, transform yellow, divergent cyan),
                // and arrows for each plate's local Euler velocity.
                if (height < uniforms.ocean_level) {
                    debug_color = vec3<f32>(0.10, 0.16, 0.32);
                } else {
                    debug_color = mix(vec3<f32>(0.32, 0.42, 0.24), vec3<f32>(0.62, 0.56, 0.42), clamp((height - uniforms.ocean_level) * 3.0, 0.0, 1.0));
                }
                if (plate_motion.count > 0u) {
                    let warped = plate_warp_position(rotated);
                    let pair = plate_nearest_pair(warped);
                    let from_mantle = plume_volcano_count() > 0u;
                    if (from_mantle) {
                        debug_color = mix(debug_color, mantle_heat_tint(warped), 0.6);
                    } else {
                        debug_color = mix(debug_color, plate_tint(pair.a) * 0.75, 0.22);
                    }
                    if (plate_motion.plates[pair.a].plate_type > 0.5) {
                        debug_color *= 1.08;
                    }

                    let zoom = max(uniforms.zoom, 1.0);
                    let edge = 1.0 - smooth_step(0.006 / zoom, 0.012 / zoom, pair.gap);
                    if (edge > 0.0 && pair.a != pair.b) {
                        let btype = plate_boundary_type(warped, pair.a, pair.b);
                        let convergent = vec3<f32>(1.0, 0.22, 0.12);
                        let transform = vec3<f32>(1.0, 0.85, 0.2);
                        let divergent = vec3<f32>(0.2, 0.85, 1.0);
                        let boundary_color = select(
                            mix(transform, divergent, btype),
                            mix(transform, convergent, -btype),
                            btype < 0.0
                        );
                        debug_color = mix(debug_color, boundary_color, edge);
                    }

                    let cells = 7.0 * clamp(round(zoom), 1.0, 6.0);
                    let history = plate_history_lines(warped, zoom);
                    debug_color = mix(debug_color, history.rgb, history.w);
                    if (from_mantle) {
                        debug_color = mix(debug_color, vec3<f32>(0.12, 0.02, 0.05), plume_dots(warped, 0.034 / zoom));
                        debug_color = mix(debug_color, vec3<f32>(1.0, 0.9, 0.35), plume_dots(warped, 0.022 / zoom));
                    }
                    let arrow = plate_arrow_coverage(rotated, cells);
                    debug_color = mix(debug_color, vec3<f32>(0.97, 0.97, 0.94), arrow * 0.9);
                } else {
                    // No plate data uploaded: fall back to height-gradient edges.
                    let step = 0.01;
                    let h_r = textureSampleLevel(height_tex, height_sampler, rotated + vec3<f32>(step, 0.0, 0.0), 0.0).r;
                    let h_u = textureSampleLevel(height_tex, height_sampler, rotated + vec3<f32>(0.0, step, 0.0), 0.0).r;
                    let gradient = abs(h_r - height) + abs(h_u - height);
                    if (gradient > 0.02) {
                        debug_color = mix(debug_color, vec3<f32>(1.0, 0.3, 0.1), clamp((gradient - 0.02) * 20.0, 0.0, 1.0));
                    }
                }
            }
            case 7u: {
                // Roughness visualization (uses actual compute_roughness)
                let rt = compute_temperature(rotated, height, uniforms.season);
                let rm = compute_moisture(rotated, height, uniforms.season);
                let r = compute_roughness(
                    rt,
                    rm,
                    is_ocean,
                    terrain_land_height,
                    terrain_slope_value,
                    mountain_snow,
                );
                let frozen_r = mix(r, ice_surface.roughness, polar_ice);
                debug_color = vec3<f32>(frozen_r);
            }
            case 8u: {
                // AO visualization
                let ao_val = select(1.0, compute_ao(rotated), !is_ocean);
                debug_color = vec3<f32>(ao_val, ao_val, ao_val);
            }
            case 9u: {
                // Integrated density, so debug visualizes the same volume as preview.
                let debug_geometry = sample_weather_cube(weather_geometry_tex, rotated);
                let debug_top = 1.0 + debug_geometry.a / max(uniforms.planet_radius_km, 1.0);
                let z_debug_top = sqrt(max(debug_top * debug_top - r2, 0.0));
                let z_surface = sqrt(max(1.0 - r2, 0.0));
                var clouds: ScatterResult;
                if (WITH_CLOUD_COLUMNS) {
                    clouds = ray_march_cloud_columns(ndc, z_debug_top, z_surface, sun_dir, false);
                } else {
                    clouds = ray_march_clouds(ndc, z_debug_top, z_surface, sun_dir, angular_pixel_footprint, false);
                }
                let cd = 1.0 - clouds.transmittance.x;
                debug_color = vec3<f32>(cd, cd, cd);
            }
            case 10u: {
                // Emission export: city lights, magma and lava at plate boundaries
                let urban = compute_urban_density(rotated, height);
                debug_color = vec3<f32>(urban, urban * 0.8, urban * 0.3);
                let solid = 1.0 - giant_envelope();
                if (rocky_regolith() > 0.0) {
                    debug_color += preview_magma(rotated, normal, eye_sun).glow
                        * rocky_regolith() * solid;
                }
                if (uniforms.lava_glow > 0.0 && !is_ocean) {
                    debug_color += plate_lava(rotated, uniforms.lava_glow) * solid;
                }
            }
            case 11u: {
                // Boundary type proxy: use height gradient magnitude and sign to visualize
                // tectonic boundary character. Red=convergent (steep rise), blue=divergent
                // (rift drop), green=transform (lateral offset, low gradient).
                // Samples neighbours to compute gradient vector, then classifies.
                let bstep = 0.008;
                let h_r = textureSample(height_tex, height_sampler, rotated + vec3<f32>(bstep, 0.0, 0.0)).r;
                let h_l = textureSample(height_tex, height_sampler, rotated - vec3<f32>(bstep, 0.0, 0.0)).r;
                let h_u = textureSample(height_tex, height_sampler, rotated + vec3<f32>(0.0, bstep, 0.0)).r;
                let h_d = textureSample(height_tex, height_sampler, rotated - vec3<f32>(0.0, bstep, 0.0)).r;
                let grad_x = (h_r - h_l) * 0.5;
                let grad_y = (h_u - h_d) * 0.5;
                let grad_mag = sqrt(grad_x * grad_x + grad_y * grad_y);
                // Classify: strong positive rise → convergent (red), strong negative → divergent (blue),
                // high grad_mag but mixed sign → transform (green).
                let rise = (h_r - h_l + h_u - h_d) * 0.25; // net rise
                let convergent_str = clamp(rise * 20.0, 0.0, 1.0);
                let divergent_str  = clamp(-rise * 20.0, 0.0, 1.0);
                let transform_str  = clamp(grad_mag * 15.0 - convergent_str - divergent_str, 0.0, 1.0);
                debug_color = vec3<f32>(convergent_str, transform_str, divergent_str);
            }
            case 12u: {
                // Unified climate-driven polar coverage; altitude snow is separate.
                debug_color = vec3<f32>(polar_ice, polar_ice, polar_ice);
            }
            case 13u: {
                // Terrain normals — visualize shading_normal as RGB (normal map style)
                var n: vec3<f32>;
                if (is_ocean) {
                    n = normal;
                } else {
                    n = compute_terrain_normal(rotated, normal, terrain_pixel_footprint / max(normal.z, 0.15));
                }
                // Remap from [-1,1] to [0,1] for display
                debug_color = n * 0.5 + vec3<f32>(0.5);
            }
            case 14u: {
                // Wind direction: unified view — cubemap wind when available, analytical fallback.
                let tangent_w = sample_wind_tangent(rotated);

                // Local east/north with smooth pole blend (no ring artifact)
                let ct_w = cos(uniforms.axial_tilt_rad);
                let st_w = sin(uniforms.axial_tilt_rad);
                let tilted_pole = vec3<f32>(0.0, ct_w, st_w);
                let pc = abs(dot(rotated, tilted_pole));
                let ub = smooth_step(0.80, 0.99, pc);
                let up_ref_w = normalize(mix(tilted_pole, vec3<f32>(1.0, 0.0, 0.0), ub));
                let local_east = normalize(cross(up_ref_w, rotated));
                let local_north = normalize(cross(rotated, local_east));

                let wind_east = dot(tangent_w, local_east);
                let wind_north = dot(tangent_w, local_north);
                let speed = length(vec2<f32>(wind_east, wind_north));

                // Wider color ramp: full 0→1 range instead of narrow smooth_step band.
                // Prevents the visualization from making cell boundaries look sharper than they are.
                let east_frac = (wind_east / max(speed, 0.01) + 1.0) * 0.5;
                let merid_frac = abs(wind_north) / max(speed, 0.01);
                debug_color = vec3<f32>(
                    east_frac,                          // R: east (0=west, 1=east) — linear, no threshold
                    merid_frac * 0.4 + speed * 0.3,     // G: meridional + speed
                    1.0 - east_frac                     // B: west — linear complement
                ) * (0.5 + speed * 0.5);
            }
            case 15u: {
                // Ocean currents: warm (red) vs cold (blue) current zones
                if (is_ocean) {
                    let oc_temp = compute_temperature(rotated, height, uniforms.season);
                    let oc_lat = asin(clamp(rotated.y, -1.0, 1.0));
                    let oc_lat_norm = abs(oc_lat) / 1.5708;
                    // Expected temp at this latitude without currents
                    let expected_temp = compute_sea_level_temperature(rotated, uniforms.season);
                    let anomaly = oc_temp - expected_temp;
                    // Warm anomaly → red, cold → blue, neutral → grey
                    let warm = clamp(anomaly / 8.0, 0.0, 1.0);
                    let cold = clamp(-anomaly / 6.0, 0.0, 1.0);
                    debug_color = mix(vec3<f32>(0.3, 0.3, 0.4), vec3<f32>(0.9, 0.2, 0.1), warm);
                    debug_color = mix(debug_color, vec3<f32>(0.1, 0.3, 0.9), cold);
                } else {
                    let lh = clamp((height - uniforms.ocean_level) * 3.0, 0.0, 1.0);
                    debug_color = vec3<f32>(lh * 0.3 + 0.1);
                }
            }
            case 16u: {
                let cont = textureSample(cloud_tex, height_sampler, rotated).a;
                debug_color = mix(vec3<f32>(0.1, 0.2, 0.5), vec3<f32>(0.8, 0.5, 0.2), cont);
            }
            case 17u: {
                // Pressure: sampled from cloud_tex (swapped to pressure cubemap for this view)
                // Pressure stored as raw hPa; map deviation from 1013 to color
                let p = textureSample(cloud_tex, height_sampler, rotated).r;
                let dev = (p - 1013.0) / 20.0; // ±20 hPa range
                let low = clamp(-dev, 0.0, 1.0);
                let high = clamp(dev, 0.0, 1.0);
                debug_color = mix(vec3<f32>(0.3, 0.3, 0.3), vec3<f32>(0.2, 0.4, 0.9), low);
                debug_color = mix(debug_color, vec3<f32>(0.9, 0.3, 0.1), high);
            }
            case 18u: {
                // Legacy: merged into view 14 (sample_wind_tangent shows cubemap when available)
                debug_color = vec3<f32>(0.3, 0.3, 0.3);
            }
            case 20u: {
                let cloud = cloud_synthesis_cloud(rotated, angular_pixel_footprint);
                let column = cloud_column_sample_cloud(rotated, angular_pixel_footprint,
                    cloud.mass, cloud.geometry, cs_strength() <= 0.0);
                debug_color = vec3<f32>(1.0 - exp(-column.y));
            }
            case 22u: { debug_color = rocky_geology(rotated, height); }
            case 21u: {
                let column = cloud_column_sample_synthesized(rotated, angular_pixel_footprint);
                let altitude = select(0.0, column.base_km + column.thickness_km, column.y > 0.0);
                debug_color = vec3<f32>(clamp(altitude / 20.0, 0.0, 1.0));
            }
            default: { debug_color = surface_color; }
        }
        return debug_color;
    }

    // ---- PBR Lighting ----
    let is_water = is_ocean || lake > 0.5;
    let light = eye_sun;
    let view_dir = vec3<f32>(0.0, 0.0, 1.0); // Camera looks along -Z, view = +Z
    let half_sum = light + view_dir;
    let half_vec = half_sum / max(length(half_sum), 1.0e-6);

    // Compute terrain-perturbed normal (flat for ocean — water surface is smooth)
    var shading_normal: vec3<f32>;
    if (is_water || stream.y > 0.5) {
        shading_normal = normal; // Geometric sphere normal — flat water
    } else {
        shading_normal = compute_terrain_normal(rotated, normal, terrain_pixel_footprint / max(normal.z, 0.15));
    }
    if (giant > 0.0) {
        shading_normal = normalize(mix(shading_normal, normal, giant));
    }

    // PBR inputs
    let n_dot_l = star_cosine(dot(shading_normal, light));
    let n_dot_v = max(dot(shading_normal, view_dir), 0.001);
    let n_dot_h = max(dot(shading_normal, half_vec), 0.0);
    let h_dot_v = max(dot(half_vec, view_dir), 0.0);

    // Roughness and Fresnel base reflectance
    let temp_for_rough = compute_temperature(rotated, height, uniforms.season);
    let moist_for_rough = compute_moisture(rotated, height, uniforms.season);
    let substrate_roughness = select(
        0.55,
        compute_roughness(
            temp_for_rough,
            moist_for_rough,
            is_water,
            terrain_land_height,
            terrain_slope_value,
            mountain_snow,
        ),
        !pure_elevation,
    );
    var roughness = mix(substrate_roughness, ice_surface.roughness,
        select(polar_ice, 0.0, pure_elevation));
    if (rocky_regolith() > 0.0 && !pure_elevation) {
        // Fluffy regolith scatters diffusely; no glossy highlight.
        roughness = mix(roughness, 0.95, rocky_regolith() * (1.0 - polar_ice));
    }
    // Air/water normal-incidence reflectance for n=1.333 is 0.0204.
    let f0 = mix(select(0.04, 0.0204, is_water), 0.018, select(polar_ice, 0.0, pure_elevation));

    // GGX specular
    let d = ggx_distribution(n_dot_h, roughness);
    let f = fresnel_schlick(h_dot_v, f0);
    let visibility = ggx_smith_visibility(n_dot_l, n_dot_v, roughness);
    // At the planet's edge the ground that mirrors a low sun fills a sliver of
    // the outermost pixel only, and would light all of it: a dot. Leave it out.
    // By angle, because measuring the distance to the edge in pixels made the
    // whole shader 40% slower on an RTX 4090.
    let specular = d * f * visibility / max(4.0 * n_dot_v * n_dot_l, 0.001) * smooth_step(0.01, 0.03, normal.z);

    // Diffuse (energy-conserving: reduce diffuse where specular is strong)
    let diffuse = surface_color * (1.0 - f) / 3.14159;

    // Ambient (subtle, directional — slightly brighter on the lit hemisphere)
    let ao = select(1.0, compute_ao(rotated), !is_water && uniforms.show_ao > 0.5 && giant < 1.0);
    var ambient = surface_color * (0.002 + 0.04 * max(dot(normal, light), 0.0)) * ao;

    var direct = (diffuse + specular) * n_dot_l;
    if (rocky_airless() > 0.0) {
        // Airless regolith: Hapke's law, and no skylight, so shadows stay
        // black. The law holds all the reflected light, highlight included.
        // Toward the limb relief normals tilt past the view direction; fade
        // them to the sphere so back-facing facets do not speckle the
        // evenly bright full-phase limb.
        let limb_normal = normalize(mix(shading_normal, normal, 1.0 - smooth_step(0.0, 0.3, normal.z)));
        let mu0 = star_cosine(dot(limb_normal, light));
        let mu = max(dot(limb_normal, view_dir), 0.001);
        let cos_phase = clamp(dot(light, view_dir), -1.0, 1.0);
        let regolith = rk_regolith_light(surface_color, mu0, mu, cos_phase, uniforms.rocky_ice)
            * rk_phase_exposure(cos_phase, uniforms.rocky_ice) / 3.14159;
        direct = mix(direct, regolith, rocky_airless());
        ambient *= 1.0 - 0.95 * rocky_airless();
    }
    if (giant > 0.0) {
        // Cloud-deck limb darkening instead of Lambert; no glossy highlight.
        let mu0 = star_cosine(dot(normal, light));
        let phase = degrees(acos(clamp(dot(light, view_dir), -1.0, 1.0)));
        let deck = gg_photometry(mu0, max(normal.z, 0.0), phase, uniforms.giant_haze);
        direct = mix(direct, diffuse * deck, giant);
    }
    if (WITH_RINGS && uniforms.ring_inner > 0.01 && uniforms.ring_outer > uniforms.ring_inner) {
        // The rings' shadow.
        direct *= ring_sun_transmittance(normal, light);
    }
    if (rocky_regolith() > 0.0 && !pure_elevation) {
        let sun_world = normalize((eye_rotation * vec4<f32>(light, 0.0)).xyz);
        let view_world = normalize((eye_rotation * vec4<f32>(view_dir, 0.0)).xyz);
        direct *= rocky_terrain_shadow(rotated, sun_world, view_world, height);
    }

    // Combine — tint direct light by star color
    let sun_transmittance = atmosphere_sun_transmittance(normal * 1.000001, light);
    if (has_visible_air()) {
        // Skylight replaces the fixed ambient term. Water mirrors it, strongest
        // at grazing angles.
        let sky = atmosphere_skylight(dot(normal, light)) * s_color * sun_irradiance();
        let mirrored = select(0.0, fresnel_schlick(n_dot_v, f0) / 3.14159, is_water);
        ambient = surface_color * 0.002 * ao + (diffuse * ao + mirrored) * sky;
    }
    var lit_color = ambient + direct * s_color * sun_irradiance() * sun_transmittance;
    // Cloud shadow on surface (independent from visible cloud self-shading)
    if (WITH_CLOUDS && uniforms.show_cloud_shadows > 0.5) {
        let sun_world = normalize((eye_rotation * vec4<f32>(sun_dir, 0.0)).xyz);
        let surface_shadow = cloud_detail_surface_shadow(rotated, sun_world, max(uniforms.planet_radius_km, 1.0), angular_pixel_footprint);
        lit_color *= mix(1.0, surface_shadow, 0.85);
    }

    // Thermal glow of a hot giant's deck, strongest on the night side.
    if (giant > 0.0) {
        lit_color += gg_emission(giant_params()) * giant;
    }

    // ---- Rock that starlight melts ----
    if (rocky_regolith() > 0.0 && giant < 1.0) {
        let magma = preview_magma(rotated, normal, light);
        lit_color = lit_color * mix(0.12, 1.0, magma.crust) + magma.glow * rocky_regolith();
    }

    // ---- Lava glow at tectonic boundaries ----
    if (uniforms.lava_glow > 0.0 && !is_ocean && giant < 1.0) {
        lit_color += plate_lava(rotated, uniforms.lava_glow);
    }

    // ---- Night-side city lights (gated by show_cities) ----
    var city_glow_through = vec3<f32>(0.0);
    var city_glow_amount = 0.0;
    if (uniforms.show_cities > 0.5 && uniforms.night_lights > 0.0 && !is_ocean && giant < 1.0) {
        let night_factor = smooth_step(0.05, -0.1, dot(normal, light));
        if (night_factor > 0.01) {
            let urban = compute_urban_density(rotated, height);
            if (urban > 0.01) {
                let sparkle = snoise(rotated * 300.0) * 0.3 + snoise(rotated * 600.0) * 0.2 + 0.5;
                let light_intensity = urban * night_factor * uniforms.night_lights * max(sparkle, 0.3);
                // City color from hue slider
                let amber = vec3<f32>(1.2, 0.85, 0.3);
                let white_led = vec3<f32>(1.1, 1.05, 1.0);
                let cool_blue = vec3<f32>(0.5, 0.7, 1.2);
                let hue = uniforms.city_light_hue;
                var city_col: vec3<f32>;
                if (hue < 0.5) {
                    city_col = mix(amber, white_led, hue * 2.0);
                } else {
                    city_col = mix(white_led, cool_blue, (hue - 0.5) * 2.0);
                }
                // Dim lights under cloud cover
                let cloud_above = weather_column_density(rotated, angular_pixel_footprint);
                let cloud_block = exp(-cloud_above * 4.0); // thick clouds block most light
                lit_color += city_col * light_intensity * 1.2 * cloud_block;
                // Save glow for scatter through clouds
                city_glow_through = city_col * light_intensity * 0.3;
                city_glow_amount = cloud_above;
            }
        }
    }

    // City light scatter through clouds (needs both cities and clouds)
    if (uniforms.show_cities > 0.5 && uniforms.show_clouds > 0.5 && city_glow_amount > 0.05) {
        let scatter_strength = (1.0 - exp(-city_glow_amount * 2.0)) * 0.4; // thicker clouds scatter more
        lit_color += city_glow_through * scatter_strength;
    }

    return lit_color;
}


// Offline sRGB attachments encode automatically. egui samples a gamma-encoded
// UNORM user texture, so its entry point must encode explicitly exactly once.
@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    return shade_planet(in);
}

@fragment
fn fs_main_display(in: VertexOutput) -> @location(0) vec4<f32> {
    let color = shade_planet(in);
    let linear = max(color.rgb, vec3<f32>(0.0));
    let encoded = select(1.055 * pow(linear, vec3<f32>(1.0 / 2.4)) - 0.055,
        12.92 * linear, linear <= vec3<f32>(0.0031308));
    return vec4<f32>(encoded, color.a);
}
