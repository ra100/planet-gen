//! How the weight of the air shapes the climate, for the parts that run on the
//! CPU. Mirrors the functions of the same purpose in `climate.wgsl`, where the
//! sources are. Every term is neutral at Earth's 1 bar.

/// Pressures that the scalings cover, in bar.
fn air_mass(pressure_bar: f32) -> f32 {
    pressure_bar.clamp(0.1, 100.0)
}

/// Equator-to-pole and seasonal temperature contrast relative to 1 bar;
/// mirrors `climate_contrast`.
pub fn temperature_contrast(pressure_bar: f32) -> f32 {
    air_mass(pressure_bar).powf(-0.26)
}

/// Rain relative to 1 bar; mirrors `climate_water_cycle`.
pub fn water_cycle(pressure_bar: f32) -> f32 {
    air_mass(pressure_bar).powf(-0.5)
}

/// Rotation relative to Earth, raised by the weight of the air: Hadley width
/// goes with rotation^-0.3 and pressure^-0.16 (Chemke & Kaspi 2017). Mirrors
/// `climate_effective_rotation` in `climate.wgsl`, as the three latitudes
/// below mirror the wind field's cells.
fn effective_rotation(rotation_relative: f32, pressure_bar: f32) -> f32 {
    (rotation_relative * air_mass(pressure_bar).powf(0.16 / 0.3)).max(0.1)
}

/// Width of the jets relative to 1 bar; mirrors `climate_cell_scale`.
pub fn cell_scale(rotation_relative: f32, pressure_bar: f32) -> f32 {
    let jets = smooth_step(
        0.1,
        0.3,
        effective_rotation(rotation_relative, pressure_bar),
    );
    1.0 + (air_mass(pressure_bar).powf(-0.2) - 1.0) * jets
}

/// Hadley cell edge latitude in degrees; mirrors `climate_hadley_edge`
/// (Kaspi & Showman rotation scaling, temperature widening).
pub fn hadley_edge_deg(rotation_relative: f32, base_temp_c: f32, pressure_bar: f32) -> f32 {
    let omega = effective_rotation(rotation_relative, pressure_bar);
    let mut edge = (30.0 / omega.powf(0.3)).min(70.0);
    if base_temp_c <= 21.0 {
        edge += (base_temp_c - 15.0).clamp(-20.0, 6.0) * 0.25;
    } else {
        edge += 1.5 - (base_temp_c - 21.0).clamp(0.0, 14.0) * 0.25;
    }
    edge.clamp(10.0, 70.0)
}

/// Subpolar low latitude in degrees; mirrors `climate_subpolar_low`.
pub fn subpolar_low_deg(rotation_relative: f32, pressure_bar: f32) -> f32 {
    let omega = rotation_relative.max(0.1);
    let at_one_bar = (60.0 / omega.powf(0.2)).min(80.0);
    if pressure_bar == 1.0 {
        return at_one_bar;
    }
    let hadley = (30.0 / effective_rotation(rotation_relative, pressure_bar).powf(0.3)).min(70.0);
    let jet = at_one_bar - (30.0 / omega.powf(0.3)).min(70.0);
    (hadley + jet * cell_scale(rotation_relative, pressure_bar)).min(80.0)
}

/// Storm-track latitude: cyclones form on the poleward side of the Hadley
/// edge and occlude toward the subpolar low (about 46 degrees on Earth).
pub fn storm_track_deg(rotation_relative: f32, base_temp_c: f32, pressure_bar: f32) -> f32 {
    let hadley = hadley_edge_deg(rotation_relative, base_temp_c, pressure_bar);
    let subpolar = subpolar_low_deg(rotation_relative, pressure_bar).max(hadley + 10.0);
    hadley + 0.55 * (subpolar - hadley)
}

fn smooth_step(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}
