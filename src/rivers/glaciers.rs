//! Glaciers of past ice ages, and those that are left today.
//!
//! Ice follows the same network as the rivers. Snow that outlasts the summer
//! feeds it, and it melts away further down, so every glacier has an end.
//! Unlike a river, ice also cuts below the level of the ground ahead: once it
//! is gone, the hollows hold lakes, and those that open to the sea are fjords.

use super::{Drainage, Mesh, Rivers, climate, route, smoothstep, thermal_drop};

/// How much colder an ice age is, in °C.
const ICE_AGE_COOLING: f32 = 10.0;
/// Deepest cut of a large glacier between steep walls: 1.3 km.
const DEEPEST_CUT: f32 = 0.26;
/// Ice flux that cuts to about two thirds of that depth, in cells that each
/// gather a metre of ice a year.
const CUTTING_FLUX: f32 = 2.5;
/// Cells from the coast, some 20 km each, over which ice still cuts far below
/// the sea. Fjords rarely reach further inland; troughs beyond hold lakes.
const FJORD_LENGTH: f32 = 11.0;
/// Ice flux of the glaciers whose hollows hold lakes.
const LAKE_FLUX: f32 = 3.0;
/// Hollows shallower than this (40 m) silt up instead of holding a lake.
const LAKE_DEPTH: f32 = 0.008;
/// Cells of the smallest lakes, in the best places for them. Rubble that the
/// ice leaves behind fills smaller hollows.
const SMALLEST_LAKE: f32 = 4.0;
/// Share of a hollow's greatest depth that its outlet has cut down since, which
/// leaves water in the deep parts and none in every side valley.
const DRAINED: f32 = 0.35;

/// What the ice did to the land, cell by cell.
pub(super) struct Glaciers {
    /// Rock that the ice removed.
    pub cut: Vec<f32>,
    /// Sea, with the fjords that it filled.
    pub sea: Vec<bool>,
    /// Water surface of the lakes, and minus infinity elsewhere.
    pub lakes: Vec<f32>,
    /// Ice that flows through every cell today, and where it goes next.
    pub flow: Vec<f32>,
    pub receiver: Vec<u32>,
}

/// Most snow that the winds bring to a place, relative to its latitude's mean.
const WETTEST_SNOW: f32 = 1.2;

impl Glaciers {
    /// `None` on worlds that are too warm even for ice-age glaciers.
    pub fn new(
        mesh: &Mesh,
        heights: &[f32],
        sea_level: f32,
        wetness: &[f32],
        rivers: &Rivers,
    ) -> Option<Self> {
        if rivers.glaciers <= 0.0 {
            return None;
        }
        let drainage = route(mesh, heights, sea_level);
        let walls = walls(mesh, heights);
        // Ice from many cells leaves through one valley, so its tongue melts
        // over far less ground than it gathered on.
        let flux_after = |cooling: f32, tongue_melt: f32, valley: &dyn Fn(usize) -> f32| {
            let balance: Vec<f32> = (0..heights.len())
                .map(|cell| {
                    let (height, direction) = (heights[cell], mesh.points[cell]);
                    if height <= sea_level {
                        return 0.0;
                    }
                    match mass_balance(direction, height, sea_level, wetness[cell], rivers, cooling)
                    {
                        gain if gain > 0.0 => gain * valley(cell),
                        loss => loss * tongue_melt,
                    }
                })
                .collect();
            // Where no valley holds a glacier together, it spreads and thins.
            ice_flux(&drainage, &balance, |cell| 0.5 + 0.5 * valley(cell))
        };
        let flux = flux_after(ICE_AGE_COOLING, 2.0, &|_| 1.0);
        if flux.iter().all(|&flux| flux <= 0.0) {
            return None;
        }
        let coast = cells_to_sea(&drainage);
        let mut cut: Vec<f32> = (0..heights.len())
            .map(|cell| {
                let above_sea = heights[cell] - sea_level;
                if above_sea <= 0.0 || flux[cell] <= 0.0 {
                    return 0.0;
                }
                let annual = climate(
                    mesh.points[cell],
                    heights[cell],
                    sea_level,
                    wetness[cell],
                    rivers,
                )
                .temperature
                    - ICE_AGE_COOLING;
                // Ice frozen to its bed does not slide, and cuts nothing. On
                // open plains it spreads out and only scrapes the ground.
                let sliding = smoothstep(-40.0, -15.0, annual);
                let confined = 0.12 + 0.88 * smoothstep(0.01, 0.10, walls[cell]);
                // Glaciers that calve into the sea flow fastest near it.
                let calving = 1.0 + 1.5 * (-coast[cell] / 5.0).exp();
                let depth = DEEPEST_CUT
                    * rivers.glaciers
                    * sliding
                    * confined
                    * calving
                    * (1.0 - (-flux[cell] / CUTTING_FLUX).exp());
                let deepest = above_sea + 0.05 * (FJORD_LENGTH - coast[cell]);
                depth.min(deepest.max(0.3 * above_sea))
            })
            .collect();
        // Glaciers that reach the sea cut through the shore.
        for &cell in drainage.order.iter().rev() {
            let (cell, receiver) = (cell as usize, drainage.receiver[cell as usize] as usize);
            if heights[receiver] <= sea_level && receiver != cell {
                cut[receiver] = cut[receiver].max(cut[cell]);
            }
        }

        let mut bed: Vec<f32> = heights.iter().zip(&cut).map(|(h, cut)| h - cut).collect();
        let sea = flood(mesh, heights, &bed, sea_level);
        // Hollows below sea level that the sea does not reach are lakes too.
        let dammed: Vec<f32> = bed
            .iter()
            .zip(&sea)
            .map(|(&bed, &sea)| {
                if sea {
                    sea_level
                } else {
                    bed.max(sea_level + 1.0e-4)
                }
            })
            .collect();
        let surface = route(mesh, &dammed, sea_level).surface;
        let hollow = |cell: usize| {
            !sea[cell] && cut[cell] > LAKE_DEPTH && surface[cell] - bed[cell] > LAKE_DEPTH
        };
        let mut water = vec![f32::NEG_INFINITY; heights.len()];
        for basin in basins(mesh, hollow) {
            let depth = |cell: usize| surface[cell] - bed[cell];
            let deepest = basin
                .iter()
                .fold(0.0, |deepest, &cell| depth(cell).max(deepest));
            for cell in basin {
                water[cell] = (surface[cell] - DRAINED * deepest).max(sea_level + 1.0e-4);
            }
        }
        let wet = |cell: usize| water[cell] - bed[cell] > LAKE_DEPTH;
        let from_edge = steps_from_ice_edge(mesh, heights, &flux, sea_level);
        let lake_country = |cell: usize| {
            // Moraines dam lakes where the ice ended, and steep valleys hold
            // them anywhere. Open ground under the middle of an ice sheet was
            // only scraped.
            let margin = 1.0 - smoothstep(5.0, 14.0, from_edge[cell]);
            let mountains = smoothstep(0.08, 0.18, walls[cell]);
            // Water that never thaws is part of the frozen ground, and little rain
            // leaves a dry hollow.
            let today = climate(
                mesh.points[cell],
                heights[cell],
                sea_level,
                wetness[cell],
                rivers,
            );
            margin.max(mountains)
                * smoothstep(-14.0, -7.0, today.temperature)
                * smoothstep(100.0, 300.0, today.rain)
        };
        let mut lakes = vec![f32::NEG_INFINITY; heights.len()];
        let mut filled = Vec::new();
        for basin in basins(mesh, wet) {
            let good: f32 = basin.iter().map(|&cell| lake_country(cell)).sum();
            // The worse the place, the larger a hollow has to be to last.
            let lasts = good * good >= SMALLEST_LAKE * basin.len() as f32;
            if lasts && basin.iter().any(|&cell| flux[cell] > LAKE_FLUX) {
                for cell in basin {
                    lakes[cell] = water[cell];
                }
            } else {
                filled.extend(basin);
            }
        }
        for cell in filled {
            bed[cell] = water[cell].min(heights[cell]);
            cut[cell] = heights[cell] - bed[cell];
        }
        // Today's ice shows as valley glaciers between mountains; the ice caps of
        // climate.wgsl cover open ground.
        let flow = flux_after(0.0, 8.0, &|cell| smoothstep(0.10, 0.25, walls[cell]));
        Some(Self {
            cut,
            sea,
            lakes,
            flow,
            receiver: drainage.receiver,
        })
    }

    /// Water surface of the lake among these cells, and how much of the place
    /// it covers.
    pub fn lake(&self, shares: &[(usize, f32)]) -> Option<(f32, f32)> {
        let (mut surface, mut share) = (0.0, 0.0);
        for &(cell, weight) in shares {
            if self.lakes[cell].is_finite() {
                surface += self.lakes[cell] * weight;
                share += weight;
            }
        }
        (share > 0.0).then(|| (surface / share, smoothstep(0.3, 0.5, share)))
    }
}

/// Snow of a year less what melts in summer, in metres of water. The same
/// balance as the ice caps of climate.wgsl.
fn mass_balance(
    direction: [f32; 3],
    height: f32,
    sea_level: f32,
    wetness: f32,
    rivers: &Rivers,
    cooling: f32,
) -> f32 {
    // Without a limit, every short slope on a wet coast gets a fjord of its own,
    // which turns the shore into a comb.
    let wetness = wetness.min(WETTEST_SNOW);
    let here = climate(direction, height, sea_level, wetness, rivers);
    let at_equator = here.temperature + thermal_drop(here.latitude, rivers) - cooling;
    let summer = at_equator - thermal_drop((here.latitude - rivers.axial_tilt_rad).abs(), rivers);
    let winter = at_equator - thermal_drop(here.latitude + rivers.axial_tilt_rad, rivers);
    let snow = here.rain * 1.0e-3 * smoothstep(-2.0, 12.0, -winter);
    snow - 0.16 * summer.max(0.0)
}

/// Ice that leaves every cell, of which the `kept` share stays together. A glacier ends where all of it has melted.
fn ice_flux(drainage: &Drainage, balance: &[f32], kept: impl Fn(usize) -> f32) -> Vec<f32> {
    let mut flux = balance.to_vec();
    for &cell in drainage.order.iter().rev() {
        let cell = cell as usize;
        flux[cell] = flux[cell].max(0.0) * kept(cell);
        let receiver = drainage.receiver[cell] as usize;
        if receiver != cell {
            flux[receiver] += flux[cell];
        }
    }
    flux
}

/// Steps from every cell to the sea along the way its ice flows.
fn cells_to_sea(drainage: &Drainage) -> Vec<f32> {
    let mut steps = vec![0.0; drainage.receiver.len()];
    for &cell in &drainage.order {
        let receiver = drainage.receiver[cell as usize];
        if receiver != cell {
            steps[cell as usize] = steps[receiver as usize] + 1.0;
        }
    }
    steps
}

/// Steps from every cell to the nearest place where the ice of the ice age ended
/// on land.
fn steps_from_ice_edge(mesh: &Mesh, heights: &[f32], flux: &[f32], sea_level: f32) -> Vec<f32> {
    let bare = |cell: usize| heights[cell] > sea_level && flux[cell] <= 0.0;
    let mut steps = vec![f32::INFINITY; heights.len()];
    let mut queue: std::collections::VecDeque<usize> = (0..heights.len())
        .filter(|&cell| flux[cell] > 0.0 && mesh.around(cell).any(bare))
        .collect();
    for &cell in &queue {
        steps[cell] = 0.0;
    }
    while let Some(cell) = queue.pop_front() {
        for neighbor in mesh.around(cell) {
            if steps[neighbor].is_infinite() {
                steps[neighbor] = steps[cell] + 1.0;
                queue.push_back(neighbor);
            }
        }
    }
    steps
}

/// Groups of neighbouring cells that are all `inside`.
fn basins(mesh: &Mesh, inside: impl Fn(usize) -> bool) -> Vec<Vec<usize>> {
    let mut seen = vec![false; mesh.len()];
    let mut basins = Vec::new();
    for start in 0..mesh.len() {
        if seen[start] || !inside(start) {
            continue;
        }
        seen[start] = true;
        let mut basin = vec![start];
        let mut next = 0;
        while let Some(&cell) = basin.get(next) {
            next += 1;
            for neighbor in mesh.around(cell) {
                if !seen[neighbor] && inside(neighbor) {
                    seen[neighbor] = true;
                    basin.push(neighbor);
                }
            }
        }
        basins.push(basin);
    }
    basins
}

/// How far the highest ground within two cells stands above each cell.
fn walls(mesh: &Mesh, heights: &[f32]) -> Vec<f32> {
    let highest_around = |heights: &[f32]| -> Vec<f32> {
        (0..heights.len())
            .map(|cell| {
                mesh.around(cell)
                    .fold(heights[cell], |highest, n| highest.max(heights[n]))
            })
            .collect()
    };
    highest_around(&highest_around(heights))
        .iter()
        .zip(heights)
        .map(|(highest, height)| highest - height)
        .collect()
}

/// The sea, spread into every hollow below its level that it can reach.
fn flood(mesh: &Mesh, heights: &[f32], bed: &[f32], sea_level: f32) -> Vec<bool> {
    let mut sea: Vec<bool> = heights.iter().map(|&height| height <= sea_level).collect();
    let mut shore: Vec<usize> = (0..sea.len()).filter(|&cell| sea[cell]).collect();
    while let Some(cell) = shore.pop() {
        for neighbor in mesh.around(cell) {
            if !sea[neighbor] && bed[neighbor] <= sea_level {
                sea[neighbor] = true;
                shore.push(neighbor);
            }
        }
    }
    sea
}

#[cfg(test)]
mod tests {
    use super::super::RiverNetwork;
    use super::super::tests::{EARTH, carve_on_grid, heights, mesh, terrain};
    use super::*;
    use crate::terrain_compute::TectonicTerrain;

    /// Cool enough that an ice age covers the poleward half of the continent.
    const COOL: Rivers = Rivers {
        glaciers: 1.0,
        base_temp_c: 8.0,
        ..EARTH
    };

    fn carved(rivers: &Rivers) -> TectonicTerrain {
        let mut terrain = terrain(129);
        carve_on_grid(&mut terrain, rivers);
        terrain
    }

    #[test]
    fn snow_outlasts_the_summer_near_the_poles_and_on_high_ground() {
        let upright = Rivers {
            axial_tilt_rad: 0.0,
            glaciers: 1.0,
            ..EARTH
        };
        let tilted = Rivers {
            axial_tilt_rad: 0.41,
            ..upright
        };
        let balance = |rivers: &Rivers, degrees: f32, km: f32, cooling: f32| {
            // The pole leans toward +Z.
            let along = degrees.to_radians() + std::f32::consts::FRAC_PI_2 - rivers.axial_tilt_rad;
            let direction = [0.0, -along.cos(), along.sin()];
            mass_balance(direction, km / 5.0, 0.0, 1.0, rivers, cooling)
        };
        assert!(balance(&tilted, 85.0, 0.5, 0.0) > 0.0);
        assert!(balance(&tilted, 60.0, 0.1, 0.0) < 0.0, "Scotland today");
        assert!(balance(&tilted, 60.0, 0.5, ICE_AGE_COOLING) > 0.0);
        assert!(balance(&tilted, 0.0, 0.1, ICE_AGE_COOLING) < 0.0);
        assert!(balance(&upright, 45.0, 3.0, 0.0) > balance(&upright, 45.0, 1.0, 0.0));
        // Heavy air carries warmth to the poles, thin air leaves them cold.
        let at = |surface_pressure_bar: f32| Rivers {
            surface_pressure_bar,
            ..tilted
        };
        assert!(balance(&at(10.0), 85.0, 0.5, 0.0) < 0.0);
        assert!(balance(&at(0.25), 60.0, 0.5, 0.0) > balance(&tilted, 60.0, 0.5, 0.0));
    }

    #[test]
    fn lakes_are_never_tiny_nor_on_frozen_or_dry_ground() {
        let (_, mesh) = mesh(65);
        let heights = heights(&mesh);
        let even = vec![1.0; heights.len()];
        let lakes_of = |rivers: &Rivers, wetness: &[f32]| {
            let glaciers =
                Glaciers::new(&mesh, &heights, 0.0, wetness, rivers).expect("an ice age");
            let lakes = glaciers.lakes;
            basins(&mesh, |cell| lakes[cell].is_finite())
        };
        let lakes = lakes_of(&COOL, &even);
        assert!(!lakes.is_empty());
        for lake in &lakes {
            assert!(lake.len() as f32 >= SMALLEST_LAKE, "{} cells", lake.len());
            let warmest = lake.iter().map(|&cell| {
                climate(mesh.points[cell], heights[cell], 0.0, 1.0, &COOL).temperature
            });
            assert!(warmest.fold(f32::NEG_INFINITY, f32::max) > -14.0);
        }
        let dry = vec![0.1; heights.len()];
        assert!(lakes_of(&COOL, &dry).is_empty(), "no water, no lakes");
    }

    #[test]
    fn glaciers_shrink_on_warm_ground_until_they_end() {
        let drainage = Drainage {
            order: vec![0, 1, 2, 3],
            receiver: vec![0, 0, 1, 2],
            surface: Vec::new(),
        };
        let flux = ice_flux(&drainage, &[0.0, -3.0, -1.0, 2.5], |_| 1.0);
        assert_eq!(flux, [0.0, 0.0, 1.5, 2.5]);
    }

    #[test]
    fn ice_opens_fjords_and_leaves_lakes_above_the_sea() {
        let (_, mesh) = mesh(65);
        let heights = heights(&mesh);
        let glaciers = Glaciers::new(&mesh, &heights, 0.0, &vec![1.0; heights.len()], &COOL)
            .expect("an ice age");
        let land = |cell: &usize| heights[*cell] > 0.0;
        let fjords = (0..heights.len())
            .filter(land)
            .filter(|&cell| glaciers.sea[cell])
            .count();
        let lakes: Vec<usize> = (0..heights.len())
            .filter(|&cell| glaciers.lakes[cell].is_finite())
            .collect();
        assert!(fjords > 10, "{fjords} fjord cells");
        assert!(lakes.len() > 5, "{} lake cells", lakes.len());
        for cell in lakes {
            assert!(glaciers.lakes[cell] > 0.0 && !glaciers.sea[cell]);
            assert!(glaciers.lakes[cell] > heights[cell] - glaciers.cut[cell]);
        }

        let (rivers_only, both) = (
            carved(&Rivers {
                glaciers: 0.0,
                ..COOL
            }),
            carved(&COOL),
        );
        let pairs = || {
            let after = both.faces.iter().flatten();
            rivers_only.faces.iter().flatten().zip(after)
        };
        let flooded = pairs().filter(|(old, new)| **old > 0.0 && **new <= 0.0);
        let land = pairs().filter(|(old, _)| **old > 0.0).count();
        let share = flooded.count() as f32 / land as f32;
        assert!((0.002..0.15).contains(&share), "{share} of the land sank");
        assert!(pairs().all(|(old, new)| *old > 0.0 || old == new));
    }

    #[test]
    fn hot_worlds_have_no_ice_age() {
        let hot = Rivers {
            base_temp_c: 60.0,
            ..COOL
        };
        let without = Rivers {
            glaciers: 0.0,
            ..hot
        };
        assert_eq!(carved(&hot).faces, carved(&without).faces);
    }

    #[test]
    fn glaciers_do_not_need_rivers() {
        let ice_only = Rivers {
            strength: 0.0,
            ..COOL
        };
        assert_ne!(carved(&ice_only).faces, terrain(129).faces);
        let nothing = Rivers {
            ocean_fraction: 0.0,
            ..ice_only
        };
        let dry = terrain(33);
        let network = RiverNetwork::trace(&dry, 0.0, &nothing, None);
        assert!(pollster::block_on(network).is_none());
    }
}
