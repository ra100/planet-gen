// Linear reflectance, shared by the globe and texture export. All spatial
// fields live on the sphere so region boundaries cannot follow cube faces.
fn material_ramp(a: f32, b: f32, x: f32) -> f32 {
    let t = clamp((x - a) / (b - a), 0.0, 1.0);
    return t * t * (3.0 - 2.0 * t);
}

struct SurfaceProvince {
    sand: vec3<f32>,
    soil: vec3<f32>,
    rock: vec3<f32>,
    variation: f32,
    grain: f32,
}

fn surface_province(p: vec3<f32>, seed: u32) -> SurfaceProvince {
    let offset = noise_seed_offset(seed, 71u);
    let warp = vec3<f32>(
        snoise(p * 2.1 + offset),
        snoise(p * 2.1 + offset + vec3<f32>(17.0, 0.0, 0.0)),
        snoise(p * 2.1 + offset + vec3<f32>(0.0, 29.0, 0.0)),
    );
    let province = p * 1.8 + warp * 0.24 + offset;
    let iron = material_ramp(-0.04, 0.50, snoise(province));
    let pale = material_ramp(-0.20, 0.40, snoise(province + vec3<f32>(31.0, 7.0, 11.0)));
    let mafic = material_ramp(0.30, 0.68, snoise(province + vec3<f32>(5.0, 43.0, 2.0)));
    var material: SurfaceProvince;
    material.sand = mix(vec3<f32>(0.50, 0.36, 0.20), vec3<f32>(0.38, 0.15, 0.065), iron);
    material.sand = mix(material.sand, vec3<f32>(0.76, 0.70, 0.56), pale);
    material.sand = mix(material.sand, vec3<f32>(0.095, 0.084, 0.071), mafic * 0.7);
    material.soil = mix(vec3<f32>(0.19, 0.135, 0.075), vec3<f32>(0.25, 0.087, 0.036), iron);
    material.soil = mix(material.soil, vec3<f32>(0.35, 0.30, 0.21), pale * 0.65);
    material.rock = mix(vec3<f32>(0.19, 0.18, 0.155), vec3<f32>(0.29, 0.17, 0.105), iron * 0.6);
    material.rock = mix(material.rock, vec3<f32>(0.43, 0.42, 0.37), pale);
    material.rock = mix(material.rock, vec3<f32>(0.085, 0.09, 0.088), mafic);
    material.variation = snoise(p * 19.0 + warp * 1.6 + offset);
    material.grain = snoise(p * 83.0 + offset) * 0.65 + snoise(p * 211.0 + offset) * 0.35;
    return material;
}

// A local incision proxy, not a catchment simulation. Only existing terrain
// troughs can receive wet channels; exposed slopes and dry basins cannot.
fn surface_drainage(land_height: f32, temp: f32, moisture: f32, valley: f32) -> f32 {
    let runoff = material_ramp(45.0, 130.0, moisture) * material_ramp(0.0, 8.0, temp);
    let lowland = 1.0 - material_ramp(0.06, 0.30, land_height);
    return material_ramp(0.25, 0.85, valley) * runoff * lowland;
}

fn surface_land_albedo(
    p: vec3<f32>, seed: u32, mean_temp: f32, moisture: f32,
    seasonal_temp: f32, land_height: f32, slope: f32, valley: f32,
    ocean_fraction: f32, river: vec2<f32>,
) -> vec3<f32> {
    let province = surface_province(p, seed);
    let water_supply = material_ramp(0.02, 0.30, ocean_fraction);
    // `river` holds banks and open water of the river map. Groundwater keeps
    // the banks green where rain alone would not.
    let rainfed = max(moisture * (1.0 + province.variation * 0.12), 0.0);
    let wetness = max(rainfed, mix(rainfed, 105.0, river.x));
    let warmth = material_ramp(-12.0, 7.0, mean_temp);
    let tropical = material_ramp(16.0, 28.0, mean_temp);
    let growth = material_ramp(18.0, 85.0, wetness) * warmth * water_supply;
    let canopy = material_ramp(55.0, 145.0, wetness) * material_ramp(-3.0, 13.0, mean_temp);
    let bare_sand = material_ramp(45.0, 10.0, wetness) * material_ramp(0.0, 20.0, mean_temp);
    var substrate = mix(province.soil, province.sand, bare_sand);
    substrate *= mix(1.0, 0.64, material_ramp(40.0, 170.0, wetness));
    let dry_grass = mix(vec3<f32>(0.23, 0.205, 0.085), vec3<f32>(0.29, 0.245, 0.105), tropical);
    let meadow = mix(vec3<f32>(0.105, 0.14, 0.065), vec3<f32>(0.085, 0.135, 0.044), tropical);
    let grass = mix(dry_grass, meadow, material_ramp(30.0, 100.0, wetness));
    let conifer = vec3<f32>(0.029, 0.058, 0.038);
    let deciduous = vec3<f32>(0.043, 0.091, 0.035);
    let rainforest = vec3<f32>(0.023, 0.062, 0.030);
    var forest = mix(conifer, deciduous, material_ramp(0.0, 14.0, mean_temp));
    forest = mix(forest, rainforest, tropical);
    forest *= 1.0 + province.variation * 0.18 + province.grain * 0.06;
    var vegetation = mix(grass, forest, canopy);
    let winter = material_ramp(0.0, 18.0, mean_temp - seasonal_temp);
    vegetation = mix(vegetation, vegetation * vec3<f32>(1.20, 0.89, 0.70), winter * (1.0 - tropical) * 0.45);
    var color = mix(substrate, vegetation, growth);
    let tundra = mix(vec3<f32>(0.19, 0.185, 0.12), vec3<f32>(0.10, 0.125, 0.084), material_ramp(25.0, 100.0, wetness));
    color = mix(tundra, color, warmth);
    color = mix(substrate, color, water_supply);

    // The treeline follows temperature; rock exposure also needs relief. This
    // leaves cold flat lowlands as tundra instead of painting them as mountains.
    let highland = material_ramp(0.10, 0.48, land_height);
    let treeless = 1.0 - material_ramp(-5.0, 10.0, mean_temp + province.variation * 2.0);
    let steep = material_ramp(0.8, 3.5, slope);
    let exposure = clamp(highland * treeless * 0.9 + steep * highland * 0.6, 0.0, 1.0);
    let rock = province.rock * (1.0 + province.variation * 0.13 + province.grain * 0.09);
    color = mix(color, rock, exposure);

    let drainage = surface_drainage(land_height, seasonal_temp, wetness, valley) * water_supply;
    let riparian = mix(vec3<f32>(0.055, 0.085, 0.033), forest, canopy);
    color = mix(color, riparian, drainage * 0.35);
    let channel = material_ramp(0.68, 0.97, drainage);
    let sediment = mix(vec3<f32>(0.018, 0.045, 0.041), province.soil * 0.40, material_ramp(120.0, 260.0, wetness));
    // Incision is a local relief proxy; keep it a tint rather than painting
    // isolated depressions as opaque water without a connected river network.
    color = mix(color, sediment, channel * 0.25);

    let muddy = mix(vec3<f32>(0.022, 0.050, 0.052), province.soil * 0.45, 0.35);
    color = mix(color, muddy, river.y * water_supply * material_ramp(-6.0, 3.0, seasonal_temp));

    let beach = (1.0 - material_ramp(0.0, 0.004, land_height))
        * (1.0 - material_ramp(0.35, 1.6, slope)) * material_ramp(-3.0, 10.0, seasonal_temp);
    let damp_sand = mix(province.sand * 0.52, province.sand, material_ramp(0.0, 0.0025, land_height));
    color = mix(color, damp_sand, beach * water_supply);
    return clamp(color * (1.0 + province.grain * 0.035), vec3<f32>(0.005), vec3<f32>(0.85));
}

// Sand seas of a dry world with air: wind piles oxidized dust and sand in the
// lowlands and strips it from high, steep ground. `dust` 0 leaves the land as is.
fn surface_sand_seas(
    color: vec3<f32>, p: vec3<f32>, seed: u32, land_height: f32, slope: f32,
    ocean_fraction: f32, dust: f32,
) -> vec3<f32> {
    let dry = material_ramp(0.30, 0.05, ocean_fraction);
    if (dust * dry <= 0.0) { return color; }
    let offset = noise_seed_offset(seed, 92u);
    let broad = snoise(p * 1.6 + offset);
    let fine = snoise(p * 6.0 + offset + vec3<f32>(0.5 * broad));
    let ripple = snoise(vec3<f32>(p.x * 22.0, p.y * 70.0, p.z * 22.0) + offset + vec3<f32>(1.5 * fine));
    let lowland = material_ramp(0.55, 0.12, land_height + 0.10 * fine);
    let settled = lowland * material_ramp(4.0, 0.8, slope) * mix(0.72, 1.0, material_ramp(-0.5, 0.2, broad));
    let dunes = mix(vec3<f32>(0.56, 0.31, 0.13), vec3<f32>(0.66, 0.44, 0.23), material_ramp(-0.4, 0.6, fine))
        * (1.0 + 0.07 * ripple);
    let rock = color * mix(vec3<f32>(1.0), vec3<f32>(1.15, 0.86, 0.62), dry * dust);
    return mix(rock, dunes, clamp(dust * 1.3, 0.0, 1.0) * dry * settled);
}

fn surface_ocean_albedo(p: vec3<f32>, seed: u32, depth: f32, temp: f32) -> vec3<f32> {
    let province = surface_province(p, seed);
    let warm = material_ramp(8.0, 25.0, temp);
    let shallow_cold = vec3<f32>(0.027, 0.075, 0.09);
    let shallow_warm = vec3<f32>(0.035, 0.19, 0.17);
    let shelf = mix(shallow_cold, shallow_warm, warm);
    let bottom = mix(shelf, province.sand * vec3<f32>(0.12, 0.30, 0.28), 0.30);
    let coastal = mix(bottom, vec3<f32>(0.009, 0.047, 0.095), material_ramp(0.002, 0.038, depth));
    // Only shallow water reveals the seabed. Abyssal relief must not read as
    // blue terrain; open-ocean reflectance saturates quickly with depth.
    return mix(coastal, vec3<f32>(0.006, 0.020, 0.052), material_ramp(0.035, 0.15, depth));
}

// A lake: shallow water, under ice through the cold season.
fn surface_lake_albedo(p: vec3<f32>, seed: u32, temp: f32) -> vec3<f32> {
    return mix(vec3<f32>(0.56, 0.72, 0.82), surface_ocean_albedo(p, seed, 0.06, temp),
        material_ramp(-8.0, -1.0, temp));
}

// Ice of a valley glacier: bare and blue-grey low down, snowy higher up, with
// dark bands of rubble (`grain`) where tributaries have merged.
fn surface_glacier_albedo(temp: f32, grain: f32) -> vec3<f32> {
    let snowy = material_ramp(2.0, -10.0, temp);
    let ice = mix(vec3<f32>(0.50, 0.63, 0.71), vec3<f32>(0.88, 0.92, 0.96), snowy);
    return ice * (1.0 - 0.14 * (1.0 - snowy) * material_ramp(0.1, 0.6, grain));
}
