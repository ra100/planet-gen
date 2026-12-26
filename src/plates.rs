use crate::continents::{self, Block, Continent};
use bytemuck::{Pod, Zeroable};

/// GPU-compatible plate data. Passed to compute shader as storage buffer.
#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable, Debug)]
pub struct PlateGpu {
    pub center: [f32; 3],
    pub plate_type: f32, // 1.0 = continental, 0.0 = oceanic
    /// Euler angular velocity (ω), not a velocity sampled at `center`.
    /// Shaders derive local tangential velocity with `cross(ω, position)`.
    pub velocity: [f32; 3],
    pub _pad: f32,
}

/// Parameters for plate generation.
pub struct PlateGenParams {
    pub seed: u32,
    pub mass_earth: f32,
    pub ocean_fraction: f32,
    pub tectonics_factor: f32,
    /// How much of the globe continents cover, relative to Earth.
    pub continental_scale: f32,
    /// Override plate count (0 = auto from physics).
    pub num_plates_override: u32,
    /// Number of continents (1-10). 0 = derive from ocean_fraction.
    pub num_continents: u32,
    /// How much continents differ in size. 0 = equal, 1 = one large, many small.
    pub continent_size_variety: f32,
}

/// Generate tectonic plates from planet parameters: one plate around each
/// continent and oceanic plates between them. The records of the continents'
/// crust follow the plates (see `TectonicHistory::gpu_records`).
///
/// A plate's `center` is longer than 1 by how much ground it holds: the plate
/// with the largest `dot(center, position)` owns a point, so the edge between a
/// large and a small plate lies nearer to the small one.
pub fn generate_plates(params: &PlateGenParams) -> Vec<PlateGpu> {
    let base_n = plate_target(params);
    let continental_count = continent_count(params, base_n);
    let n = plate_total(params);
    let continents = continents::place(
        params.seed,
        continental_count,
        params.continental_scale,
        params.continent_size_variety,
        &[],
    );
    let velocities = generate_angular_velocities(n, params.seed, params.tectonics_factor);

    let mut centers: Vec<[f32; 3]> = continents
        .iter()
        .enumerate()
        .map(|(i, continent)| {
            // Off its middle, a continent has an active coast on one side and a
            // quiet one on the other.
            let turn = std::f32::consts::PI * hash_f32(params.seed.wrapping_add(7777), i as u32, 3);
            let (east, north) = continents::tangents(continent.center);
            let off = 0.3 * continent.radius;
            let (sin, cos) = off.sin_cos();
            let hold = 1.0 / (0.8 * continent.radius).min(1.0).cos();
            std::array::from_fn(|axis| {
                let side = east[axis] * turn.cos() + north[axis] * turn.sin();
                hold * (continent.center[axis] * cos + side * sin)
            })
        })
        .collect();
    let mut oceans: Vec<[f32; 3]> = Vec::new();
    while centers.len() + oceans.len() < n {
        oceans.push(open_ocean(params.seed, &continents, &oceans));
    }
    centers.extend(oceans);

    let mut records: Vec<PlateGpu> = centers
        .into_iter()
        .zip(velocities)
        .enumerate()
        .map(|(i, (center, velocity))| PlateGpu {
            center,
            plate_type: if i < continental_count { 1.0 } else { 0.0 },
            velocity,
            _pad: 0.0,
        })
        .collect();
    let blocks: Vec<Block> = continents.into_iter().flat_map(|c| c.blocks).collect();
    records.push(meta_record(0, 0, 0, blocks.len()));
    records.extend(blocks.iter().map(block_record));
    records
}

/// Plates that the physics or the override asks for.
fn plate_target(params: &PlateGenParams) -> usize {
    if params.num_plates_override > 0 {
        params.num_plates_override as usize
    } else {
        compute_plate_count(params.mass_earth, params.tectonics_factor)
    }
}

/// How many continents the planet has.
pub fn continent_count(params: &PlateGenParams, plates: usize) -> usize {
    if params.num_continents > 0 {
        params.num_continents as usize
    } else {
        ((plates as f32) * (1.0 - params.ocean_fraction)).round() as usize
    }
}

/// All plates, with at least three for the ocean floor.
pub fn plate_total(params: &PlateGenParams) -> usize {
    let target = plate_target(params);
    target.max(continent_count(params, target) + 3)
}

/// Of a few random places, the one farthest from the continents and from the
/// oceanic plates so far.
fn open_ocean(seed: u32, continents: &[Continent], oceans: &[[f32; 3]]) -> [f32; 3] {
    let room = |place: [f32; 3]| {
        let shore = continents
            .iter()
            .map(|c| continents::angle(place, c.center) - 0.8 * c.radius);
        let plates = oceans.iter().map(|o| 0.5 * continents::angle(place, *o));
        shore.chain(plates).fold(f32::MAX, f32::min)
    };
    (0..16)
        .map(|draw| {
            let index = 100 + 16 * oceans.len() as u32 + draw;
            continents::random_place(seed, index)
        })
        .max_by(|a, b| room(*a).total_cmp(&room(*b)))
        .expect("the range is not empty")
}

/// Marker in `plate_type` for the record that separates real plates from the
/// records that follow them.
pub const META_RECORD_MARKER: f32 = -1.0;

/// The record after the plates: how many records of each kind follow it, as
/// u32 bits.
pub(crate) fn meta_record(
    seeds: usize,
    features: usize,
    volcanoes: usize,
    blocks: usize,
) -> PlateGpu {
    let bits = |count: usize| f32::from_bits(count as u32);
    PlateGpu {
        center: [bits(seeds), bits(features), bits(volcanoes)],
        plate_type: META_RECORD_MARKER,
        velocity: [bits(blocks), 0.0, 0.0],
        _pad: 0.0,
    }
}

/// A block of continental crust; the shader compares straight distances.
pub(crate) fn block_record(block: &Block) -> PlateGpu {
    PlateGpu {
        center: block.center,
        plate_type: 0.0,
        velocity: [2.0 * (0.5 * block.radius).sin(), 0.0, 0.0],
        _pad: 0.0,
    }
}

/// Number of real plates in a slice of records.
pub fn plate_count(records: &[PlateGpu]) -> usize {
    records
        .iter()
        .position(|record| record.plate_type == META_RECORD_MARKER)
        .unwrap_or(records.len())
}

/// The blocks of continental crust in a slice of records.
pub fn crust_blocks(records: &[PlateGpu]) -> Vec<Block> {
    let Some(meta) = records.get(plate_count(records)) else {
        return Vec::new();
    };
    let blocks = meta.velocity[0].to_bits() as usize;
    records[records.len() - blocks..]
        .iter()
        .map(|record| Block {
            center: record.center,
            radius: 2.0 * (0.5 * record.velocity[0]).asin(),
        })
        .collect()
}

fn compute_plate_count(mass_earth: f32, tectonics_factor: f32) -> usize {
    // Base count from physics: small planets ~5-6, Earth-like ~8-14, large ~15-20
    let base = 6.0 + mass_earth * 4.0 + tectonics_factor * 6.0;
    let raw = (base * 0.8) as usize;
    // Round to even numbers to reduce frequency of discrete jumps when sliding parameters
    let even = (raw / 2) * 2;
    even.clamp(4, 24)
}

/// Generate seed-derived Euler angular velocities for each plate.
/// Local tangential velocity is derived in the shader as `cross(ω, position)`.
fn generate_angular_velocities(n: usize, seed: u32, tectonics_factor: f32) -> Vec<[f32; 3]> {
    if tectonics_factor == 0.0 {
        return vec![[0.0; 3]; n];
    }

    let mut velocities = Vec::with_capacity(n);
    let speed = tectonics_factor * 0.5;

    for i in 0..n {
        // Each plate gets a unique Euler rotation pole derived from its index + seed
        let pole_seed = seed.wrapping_add(1000);
        let px = hash_f32(pole_seed, i as u32, 0);
        let py = hash_f32(pole_seed, i as u32, 1);
        let pz = hash_f32(pole_seed, i as u32, 2);
        let pole_len = (px * px + py * py + pz * pz).sqrt().max(1e-6);
        let pole = [px / pole_len, py / pole_len, pz / pole_len];

        velocities.push([pole[0] * speed, pole[1] * speed, pole[2] * speed]);
    }
    velocities
}

/// Simple deterministic hash returning a float in [-1, 1].
pub(crate) fn hash_f32(seed: u32, index: u32, channel: u32) -> f32 {
    let mut h = seed
        .wrapping_mul(374761393)
        .wrapping_add(index.wrapping_mul(668265263))
        .wrapping_add(channel.wrapping_mul(1274126177));
    h = (h ^ (h >> 13)).wrapping_mul(1103515245);
    h = h ^ (h >> 16);
    // Map to [-1, 1]
    (h as f32 / u32::MAX as f32) * 2.0 - 1.0
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The plates alone, without the records that follow them.
    fn generate_plates(params: &PlateGenParams) -> Vec<PlateGpu> {
        let mut records = super::generate_plates(params);
        records.truncate(plate_count(&records));
        records
    }

    fn local_velocity(omega: [f32; 3], position: [f32; 3]) -> [f32; 3] {
        [
            omega[1] * position[2] - omega[2] * position[1],
            omega[2] * position[0] - omega[0] * position[2],
            omega[0] * position[1] - omega[1] * position[0],
        ]
    }

    fn magnitude(vector: [f32; 3]) -> f32 {
        (vector[0].powi(2) + vector[1].powi(2) + vector[2].powi(2)).sqrt()
    }

    fn boundary_classification_and_stress(
        velocity_a: [f32; 3],
        velocity_b: [f32; 3],
        boundary_normal: [f32; 3],
    ) -> (f32, f32) {
        let approach_speed = (velocity_a[0] - velocity_b[0]) * boundary_normal[0]
            + (velocity_a[1] - velocity_b[1]) * boundary_normal[1]
            + (velocity_a[2] - velocity_b[2]) * boundary_normal[2];
        (
            (-approach_speed * 5.0).clamp(-1.0, 1.0),
            (approach_speed * 3.0).clamp(0.0, 1.0),
        )
    }

    #[test]
    fn plate_gpu_layout_is_32_bytes() {
        assert_eq!(std::mem::size_of::<PlateGpu>(), 32);
    }

    #[test]
    fn earth_like_plate_count() {
        let params = PlateGenParams {
            seed: 42,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 0.85,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 0,
            continent_size_variety: 0.0,
        };
        let plates = generate_plates(&params);
        assert!(
            plates.len() >= 8 && plates.len() <= 16,
            "Earth-like should have 8-16 plates, got {}",
            plates.len()
        );
    }

    #[test]
    fn continental_fraction_matches_ocean() {
        let params = PlateGenParams {
            seed: 42,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 0.85,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 0,
            continent_size_variety: 0.0,
        };
        let plates = generate_plates(&params);
        let continental = plates.iter().filter(|p| p.plate_type > 0.5).count();
        let expected = ((plates.len() as f32) * 0.3).round() as usize;
        assert_eq!(
            continental, expected,
            "Continental plates should be ~30% of total"
        );
    }

    #[test]
    fn centers_reach_the_sphere_and_a_little_beyond() {
        let params = PlateGenParams {
            seed: 42,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 0.85,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 0,
            continent_size_variety: 0.0,
        };
        let plates = generate_plates(&params);
        for (i, p) in plates.iter().enumerate() {
            let len = (p.center[0].powi(2) + p.center[1].powi(2) + p.center[2].powi(2)).sqrt();
            assert!(
                (0.999..1.9).contains(&len),
                "Plate {} center out of range: len={}",
                i,
                len
            );
        }
    }

    #[test]
    fn different_seeds_produce_different_plates() {
        let p1 = generate_plates(&PlateGenParams {
            seed: 1,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 0.85,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 0,
            continent_size_variety: 0.0,
        });
        let p2 = generate_plates(&PlateGenParams {
            seed: 999,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 0.85,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 0,
            continent_size_variety: 0.0,
        });
        let diff: f32 = p1
            .iter()
            .zip(p2.iter())
            .map(|(a, b)| {
                (a.center[0] - b.center[0]).abs()
                    + (a.center[1] - b.center[1]).abs()
                    + (a.center[2] - b.center[2]).abs()
            })
            .sum::<f32>()
            / p1.len() as f32;
        assert!(
            diff > 0.01,
            "Different seeds should produce different plates"
        );
    }

    #[test]
    fn small_planet_fewer_plates() {
        let plates = generate_plates(&PlateGenParams {
            seed: 42,
            mass_earth: 0.1,
            ocean_fraction: 0.3,
            tectonics_factor: 0.2,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 0,
            continent_size_variety: 0.0,
        });
        assert!(
            plates.len() <= 8,
            "Small planet should have ≤8 plates, got {}",
            plates.len()
        );
    }

    #[test]
    fn velocities_are_nonzero_with_tectonics() {
        let params = PlateGenParams {
            seed: 42,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 0.85,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 0,
            continent_size_variety: 0.0,
        };
        let plates = generate_plates(&params);
        for (i, p) in plates.iter().enumerate() {
            let mag =
                (p.velocity[0].powi(2) + p.velocity[1].powi(2) + p.velocity[2].powi(2)).sqrt();
            assert!(
                mag > 0.001,
                "Plate {} velocity should be non-zero, got {}",
                i,
                mag
            );
        }
    }

    #[test]
    fn angular_velocities_are_finite_and_deterministic() {
        let params = PlateGenParams {
            seed: 42,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 0.85,
            continental_scale: 1.0,
            num_plates_override: 8,
            num_continents: 0,
            continent_size_variety: 0.5,
        };
        let first = generate_plates(&params);
        let second = generate_plates(&params);

        for (first, second) in first.iter().zip(second.iter()) {
            assert!(first.velocity.iter().all(|component| component.is_finite()));
            assert_eq!(
                first.velocity.map(f32::to_bits),
                second.velocity.map(f32::to_bits)
            );
        }
    }

    #[test]
    fn zero_tectonics_produces_zero_angular_velocity() {
        let plates = generate_plates(&PlateGenParams {
            seed: 42,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 0.0,
            continental_scale: 1.0,
            num_plates_override: 8,
            num_continents: 0,
            continent_size_variety: 0.5,
        });

        assert!(plates.iter().all(|plate| plate.velocity == [0.0, 0.0, 0.0]));
    }

    #[test]
    fn velocities_scale_with_tectonics_factor() {
        let plates_low = generate_plates(&PlateGenParams {
            seed: 42,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 0.1,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 0,
            continent_size_variety: 0.0,
        });
        let plates_high = generate_plates(&PlateGenParams {
            seed: 42,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 1.0,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 0,
            continent_size_variety: 0.0,
        });
        let avg_low: f32 = plates_low
            .iter()
            .map(|p| (p.velocity[0].powi(2) + p.velocity[1].powi(2) + p.velocity[2].powi(2)).sqrt())
            .sum::<f32>()
            / plates_low.len() as f32;
        let avg_high: f32 = plates_high
            .iter()
            .map(|p| (p.velocity[0].powi(2) + p.velocity[1].powi(2) + p.velocity[2].powi(2)).sqrt())
            .sum::<f32>()
            / plates_high.len() as f32;
        assert!(
            avg_high > avg_low * 2.0,
            "High tectonics_factor should produce faster plates: low={:.4}, high={:.4}",
            avg_low,
            avg_high
        );
    }

    #[test]
    fn local_euler_velocities_are_tangent_to_sphere() {
        let params = PlateGenParams {
            seed: 42,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 0.85,
            continental_scale: 1.0,
            num_plates_override: 8,
            num_continents: 0,
            continent_size_variety: 0.0,
        };
        let plates = generate_plates(&params);
        for (i, p) in plates.iter().enumerate() {
            let velocity = local_velocity(p.velocity, p.center);
            let dot =
                velocity[0] * p.center[0] + velocity[1] * p.center[1] + velocity[2] * p.center[2];
            assert!(
                dot.abs() < 1e-6,
                "Plate {} local velocity not tangent to sphere: dot = {:.4}",
                i,
                dot
            );
        }
    }

    #[test]
    fn euler_pole_has_near_zero_local_velocity() {
        let omega = [0.3, -0.4, 0.0];
        let omega_magnitude = magnitude(omega);
        let pole = [
            omega[0] / omega_magnitude,
            omega[1] / omega_magnitude,
            omega[2] / omega_magnitude,
        ];

        assert!(magnitude(local_velocity(omega, pole)) < 1e-6);
    }

    #[test]
    fn euler_velocity_matches_90_degree_magnitude() {
        let omega = [0.0, 0.0, 0.5];
        let equatorial_position = [1.0, 0.0, 0.0];

        assert!(
            (magnitude(local_velocity(omega, equatorial_position)) - magnitude(omega)).abs() < 1e-6
        );
    }

    #[test]
    fn local_motion_classifies_convergence_and_stress_deterministically() {
        let position = [0.0, 0.0, 1.0];
        let boundary_normal_a_to_b = [1.0, 0.0, 0.0];
        let convergent_a = local_velocity([0.0, 1.0, 0.0], position);
        let convergent_b = local_velocity([0.0, -1.0, 0.0], position);
        let divergent_a = local_velocity([0.0, -1.0, 0.0], position);
        let divergent_b = local_velocity([0.0, 1.0, 0.0], position);

        let convergent =
            boundary_classification_and_stress(convergent_a, convergent_b, boundary_normal_a_to_b);
        let divergent =
            boundary_classification_and_stress(divergent_a, divergent_b, boundary_normal_a_to_b);

        assert!(
            convergent.0 < 0.0,
            "convergent boundary must classify negative"
        );
        assert!(
            convergent.1 > 0.0,
            "convergent boundary must have positive stress"
        );
        assert!(
            divergent.0 > 0.0,
            "divergent boundary must classify positive"
        );
        assert_eq!(divergent.1, 0.0, "divergent boundary must have zero stress");
    }

    #[test]
    fn num_continents_controls_continental_count() {
        for nc in 1..=8u32 {
            let plates = generate_plates(&PlateGenParams {
                seed: 42,
                mass_earth: 1.0,
                ocean_fraction: 0.7,
                tectonics_factor: 0.85,
                continental_scale: 1.0,
                num_plates_override: 0,
                num_continents: nc,
                continent_size_variety: 0.0,
            });
            let continental = plates.iter().filter(|p| p.plate_type > 0.5).count();
            assert_eq!(
                continental, nc as usize,
                "Expected {} continental plates, got {}",
                nc, continental
            );
        }
    }
}
