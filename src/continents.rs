//! Continents as pieces of thick crust that ride on the plates.
//!
//! A continent is a handful of overlapping round *blocks*. A plate carries it
//! with ocean floor around it, so continents stay apart even where their plates
//! touch, and their number and sizes can be chosen freely. The terrain shader
//! joins the blocks smoothly and bends their outline (`crust` in plates.wgsl).

use crate::plates::hash_f32;

/// Share of the globe that continental crust covers at scale 1, shelves
/// included. The sea level decides how much of it is dry.
const CRUST_SHARE: f32 = 0.36;
/// Scales that leave room for an ocean.
pub const SCALES: std::ops::RangeInclusive<f32> = 0.25..=1.5;
/// Least width of the ocean between two continents (radians), before the
/// coasts are bent.
const STRAIT: f32 = 0.24;
/// How steeply sizes fall from the largest continent to the smallest at full
/// variety: the k-th one covers `k^-FALL_OFF` of the largest.
const FALL_OFF: f32 = 1.6;
/// Points that measure the area of one continent.
const AREA_SAMPLES: usize = 700;

type Vec3 = [f32; 3];

/// A round piece of continental crust.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Block {
    pub center: Vec3,
    /// Angular radius in radians.
    pub radius: f32,
}

impl Block {
    /// Angle between the edges of two blocks, negative where they overlap.
    pub fn gap(&self, other: &Self) -> f32 {
        angle(self.center, other.center) - self.radius - other.radius
    }
}

#[derive(Clone, Debug)]
pub struct Continent {
    pub center: Vec3,
    /// Radius of a circle with the same area.
    pub radius: f32,
    pub blocks: Vec<Block>,
}

impl Continent {
    fn turn(&mut self, axis: Vec3, by: f32) {
        self.center = rotate(self.center, axis, by);
        for block in &mut self.blocks {
            block.center = rotate(block.center, axis, by);
        }
    }

    /// Width of the ocean between two continents.
    pub fn strait(&self, other: &Self) -> f32 {
        self.blocks
            .iter()
            .flat_map(|a| other.blocks.iter().map(|b| a.gap(b)))
            .fold(f32::MAX, f32::min)
    }
}

/// Share of the continental crust that each of `count` continents gets, largest
/// first. `variety` 0 gives equal shares, 1 one large continent and many small.
pub fn shares(count: usize, variety: f32) -> Vec<f32> {
    let sizes: Vec<f32> = (1..=count)
        .map(|rank| (rank as f32).powf(-FALL_OFF * variety.clamp(0.0, 1.0)))
        .collect();
    let total: f32 = sizes.iter().sum();
    sizes.into_iter().map(|size| size / total).collect()
}

/// `count` separate continents, largest first, that together cover `scale`
/// times as much as Earth's. They start at `places`, or at
/// random ones past the end of that list, and make room for each other.
pub fn place(seed: u32, count: usize, scale: f32, variety: f32, places: &[Vec3]) -> Vec<Continent> {
    let area = CRUST_SHARE * scale.clamp(*SCALES.start(), *SCALES.end());
    let mut continents: Vec<Continent> = shares(count, variety)
        .into_iter()
        .enumerate()
        .map(|(index, share)| {
            let place = places
                .get(index)
                .copied()
                .unwrap_or_else(|| random_place(seed, index as u32));
            shape(seed, index as u32, place, share * area)
        })
        .collect();
    make_room(&mut continents);
    continents
}

/// A continent that covers `area` of the globe around `center`.
fn shape(seed: u32, index: u32, center: Vec3, area: f32) -> Continent {
    let radius = (1.0 - 2.0 * area).clamp(-1.0, 1.0).acos();
    let draw = |channel| hash_f32(seed.wrapping_add(8200), index, channel);
    let (east, north) = tangents(center);
    let start = std::f32::consts::PI * draw(0);
    // Around a core, blocks of different sizes reach out to different sides.
    let outline: Vec<(f32, f32, f32)> = std::iter::once((0.0, 0.0, 0.62))
        .chain((0..4).map(|k| {
            let bearing = start + 1.75 * k as f32 + 0.5 * draw(10 + k);
            (
                bearing,
                0.72 + 0.22 * draw(20 + k),
                0.46 + 0.16 * draw(30 + k),
            )
        }))
        .collect();
    let blocks = |scale: f32| -> Vec<Block> {
        outline
            .iter()
            .map(|(bearing, distance, size)| {
                let side = add(times(east, bearing.cos()), times(north, bearing.sin()));
                let (sin, cos) = (distance * radius * scale).sin_cos();
                Block {
                    center: normalize(add(times(center, cos), times(side, sin))),
                    radius: size * radius * scale,
                }
            })
            .collect()
    };
    // Scales the outline until the blocks together cover the area.
    let mut scale = 1.0;
    for _ in 0..5 {
        scale *= (area / covered(&blocks(scale), center, 2.0 * radius)).sqrt();
    }
    Continent {
        center,
        radius,
        blocks: blocks(scale),
    }
}

/// Share of the globe under `blocks`, all within `reach` of `center`.
fn covered(blocks: &[Block], center: Vec3, reach: f32) -> f32 {
    let (east, north) = tangents(center);
    let cap = 1.0 - reach.min(std::f32::consts::PI).cos();
    let golden = std::f32::consts::PI * (3.0 - 5.0_f32.sqrt());
    let inside = (0..AREA_SAMPLES)
        .filter(|i| {
            let up = 1.0 - cap * (*i as f32 + 0.5) / AREA_SAMPLES as f32;
            let out = (1.0 - up * up).max(0.0).sqrt();
            let (sin, cos) = (golden * *i as f32).sin_cos();
            let side = add(times(east, cos), times(north, sin));
            let point = add(times(center, up), times(side, out));
            blocks
                .iter()
                .any(|block| dot(point, block.center) > block.radius.cos())
        })
        .count();
    (inside.max(1) as f32 / AREA_SAMPLES as f32) * 0.5 * cap
}

/// Pushes continents apart until an ocean lies between any two. Large ones
/// give way less.
fn make_room(continents: &mut [Continent]) {
    for _ in 0..400 {
        let mut settled = true;
        for b in 1..continents.len() {
            let (before, rest) = continents.split_at_mut(b);
            let second = &mut rest[0];
            for first in before {
                let missing = STRAIT - first.strait(second);
                if missing <= 0.0 {
                    continue;
                }
                settled = false;
                let across = cross(first.center, second.center);
                let axis = if dot(across, across) > 1.0e-8 {
                    normalize(across)
                } else {
                    tangents(first.center).0
                };
                let (a, b) = (first.radius.powi(2), second.radius.powi(2));
                let push = 0.5 * missing + 0.002;
                first.turn(axis, -push * b / (a + b));
                second.turn(axis, push * a / (a + b));
            }
        }
        if settled {
            return;
        }
    }
}

/// A place anywhere on the globe, equally likely everywhere.
pub fn random_place(seed: u32, index: u32) -> Vec3 {
    let y = hash_f32(seed.wrapping_add(8100), index, 0);
    let (sin, cos) = (std::f32::consts::PI * hash_f32(seed.wrapping_add(8100), index, 1)).sin_cos();
    let out = (1.0 - y * y).max(0.0).sqrt();
    [out * cos, y, out * sin]
}

/// Two directions along the ground at `p`.
pub fn tangents(p: Vec3) -> (Vec3, Vec3) {
    let helper = if p[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let east = normalize(cross(helper, p));
    (east, cross(p, east))
}

pub fn angle(a: Vec3, b: Vec3) -> f32 {
    let across = cross(a, b);
    dot(across, across).sqrt().atan2(dot(a, b))
}

fn rotate(v: Vec3, axis: Vec3, by: f32) -> Vec3 {
    let (sin, cos) = by.sin_cos();
    normalize(add(
        add(times(v, cos), times(cross(axis, v), sin)),
        times(axis, dot(axis, v) * (1.0 - cos)),
    ))
}

fn dot(a: Vec3, b: Vec3) -> f32 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Vec3, b: Vec3) -> Vec3 {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    [a[0] + b[0], a[1] + b[1], a[2] + b[2]]
}

fn times(a: Vec3, by: f32) -> Vec3 {
    a.map(|c| c * by)
}

fn normalize(a: Vec3) -> Vec3 {
    times(a, 1.0 / dot(a, a).sqrt().max(1.0e-12))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn continents_stay_apart_and_cover_the_same_share_of_the_globe() {
        for seed in [1, 42, 137, 2024] {
            for count in 1..=10 {
                for variety in [0.0, 0.35, 1.0] {
                    let continents = place(seed, count, 1.0, variety, &[]);
                    assert_eq!(continents.len(), count);
                    for (i, a) in continents.iter().enumerate() {
                        for b in &continents[i + 1..] {
                            let strait = a.strait(b);
                            assert!(strait > 0.8 * STRAIT, "{seed} {count} {variety}: {strait}");
                        }
                    }
                    let blocks: Vec<Block> =
                        continents.iter().flat_map(|c| c.blocks.clone()).collect();
                    let share = covered(&blocks, [0.0, 1.0, 0.0], std::f32::consts::PI);
                    assert!(
                        (share - CRUST_SHARE).abs() < 0.04,
                        "{seed} {count}: {share}"
                    );
                }
            }
        }
    }

    #[test]
    fn variety_makes_one_continent_large_and_the_others_small() {
        assert!(shares(5, 0.0).iter().all(|s| (s - 0.2).abs() < 1.0e-6));
        let varied = shares(5, 1.0);
        assert!(varied[0] > 0.5, "{varied:?}");
        assert!(varied.windows(2).all(|pair| pair[1] < pair[0]));
        assert!((varied.iter().sum::<f32>() - 1.0).abs() < 1.0e-6);
    }
}
