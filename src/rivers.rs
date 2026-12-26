//! River valleys carved by a drainage network that spans the whole planet.
//!
//! Every land cell drains to the sea along a single path, across cube faces: lakes are filled to their outlet (Barnes et al. 2014) and
//! the rivers cut down by the stream power law, solved implicitly from the
//! mouths upstream (Braun & Willett 2013). That stays stable for any step, so
//! a handful of rounds shapes a continent. Hollows below sea level far from the
//! sea are land too, see [`inland`].
//!
//! The network has a fixed number of points, scattered evenly so that rivers
//! run along no grid. Small streams go another way over the slightest bump, so
//! preview and export trace the same relief, whatever the resolution of the
//! terrain that they carve.

mod glaciers;
mod inland;
mod mesh;
mod rain;

use glaciers::Glaciers;
use inland::Inland;
use mesh::Mesh;
pub use mesh::MeshCache;
pub use rain::Winds;

use std::collections::HashMap;
use std::sync::Arc;

use crate::climate::{hadley_edge_deg, subpolar_low_deg, temperature_contrast, water_cycle};
use crate::cube_sphere::cube_to_sphere;
use crate::export::direction_to_face_uv;
use crate::task::{Pacer, for_all};
use crate::terrain_compute::TectonicTerrain;

/// What decides where rivers and glaciers flow and how deep they cut.
#[derive(Debug, Clone, Copy)]
pub struct Rivers {
    /// Valley depth: 0 leaves the terrain alone, 1 is Earth-like.
    pub strength: f32,
    /// Depth of the troughs that glaciers cut: 0 for none, 1 is Earth-like.
    pub glaciers: f32,
    pub seed: u32,
    pub base_temp_c: f32,
    pub axial_tilt_rad: f32,
    pub ocean_fraction: f32,
    /// Heavy air evens out temperatures, narrows the rain belts and rains less.
    pub surface_pressure_bar: f32,
    /// Relative to Earth. Moves the rain belts.
    pub rotation_rate: f32,
}

impl Rivers {
    /// False on worlds where no valley can form.
    pub fn flow(&self) -> bool {
        (self.strength > 0.0 || self.glaciers > 0.0) && self.ocean_fraction > 0.0
    }
}

/// Points of the network along a cube face edge, about 20 km apart on Earth.
const RESOLUTION: usize = 512;
/// Rounds of routing and cutting. Valleys capture their neighbours in between.
const ROUNDS: u32 = 6;
/// Incision per round for a cell that drains one cell of full runoff.
const INCISION: f32 = 0.5;
/// Share of the way to the mean height around it that soil creep moves a place
/// without a stream in each round, and the flow of a stream that halves it.
const CREEP: f32 = 0.4;
const CREEP_FLOW: f32 = 8.0;
/// Share of the eroded rock that the crust makes up for by floating higher:
/// crust over mantle density.
const REBOUND: f32 = 0.82;
/// Cells along a face edge of the grid the crust bends on, about 160 km each.
/// Stiff plates spread the rebound over a few of them.
const CRUST_RESOLUTION: usize = 65;
/// Height noise that decides where water runs on featureless ground.
const ROUGHNESS: f32 = 0.004;
/// Levels of the flood queue and the height they cover above the sea.
const FLOOD_LEVELS: usize = 1 << 14;

/// Share of the ground around a place that lies under a lake at its shore.
const LAKE_SHORE: f32 = 0.4;

/// Largest squared distance to the water of a river that the river map holds,
/// in cells, and the range that its channel spans, see [`Reaches::cover`]. The
/// same as in `water_edges.wgsl`.
const RIVER_REACH: f32 = 1.8;
const RIVER_SPAN: f32 = 2.0;

/// Share of the ground below sea level around a place that has to belong to the
/// sea. Less is a hollow that slipped between the points of the network.
const LEAST_SEA: f32 = 0.02;

/// Runoff cells a river gathers before it shows, about 500 m³/s on Earth, and
/// those of the largest ones, near the Congo.
const VISIBLE_FLOW: f32 = 100.0;
const GREAT_FLOW: f32 = 8000.0;
/// The same for glaciers, in cells that gather a metre of ice a year.
const VISIBLE_ICE: f32 = 1.5;
const GREAT_ICE: f32 = 40.0;

/// How far a point's height change spreads, in spacings of the network. Wide
/// enough to round the slopes between neighbours, as soil creep does.
const REACH: f32 = 1.75;
/// The same for glaciers, whose troughs and fjords have steep walls.
const ICE_REACH: f32 = 1.25;

/// Shares of the work that are done when the rivers start to flow and when they
/// have cut their valleys, then when the terrain gets them and the map is drawn.
/// Measured on EARTH with four cores.
const TRACED: std::ops::Range<f32> = 0.3..0.85;
const CARVING: f32 = 0.9;
const DRAWING: f32 = 0.95;

const NONE: u32 = u32::MAX;

/// Cells of a cube grid with equal angles between its rows. Cells on face edges
/// exist on two or three faces; they are one cell here, which is what carries
/// rivers across the edges.
struct Grid {
    size: usize,
    /// Cell of every place on the faces, face by face, row by row.
    cell_of: Vec<u32>,
    /// One such place for every cell.
    place_of: Vec<u32>,
    directions: Vec<[f32; 3]>,
    /// Up to eight cells around each cell on a face edge, padded with [`NONE`].
    /// The others find theirs on their own face.
    across_edges: HashMap<u32, [u32; 8]>,
}

impl Grid {
    fn new(size: usize) -> Self {
        let mut cell_of = vec![NONE; 6 * size * size];
        let mut directions = Vec::new();
        let mut place_of = Vec::new();
        let mut on_edges = HashMap::new();
        for (texel, cell) in cell_of.iter_mut().enumerate() {
            let (face, x, y) = (texel / (size * size), texel % size, texel / size % size);
            let place = |index: usize| {
                let angle = index as f32 / (size - 1) as f32 - 0.5;
                0.5 + 0.5 * (angle * std::f32::consts::FRAC_PI_2).tan()
            };
            let mut add = || {
                place_of.push(texel as u32);
                directions.push(cube_to_sphere(face as u32, place(x), place(y)));
                (directions.len() - 1) as u32
            };
            let edge = x == 0 || y == 0 || x == size - 1 || y == size - 1;
            *cell = if edge {
                *on_edges
                    .entry(cube_point(face, x, y, size))
                    .or_insert_with(add)
            } else {
                add()
            };
        }
        let mut across_edges = HashMap::new();
        for (texel, &cell) in cell_of.iter().enumerate() {
            let (face, x, y) = (texel / (size * size), texel % size, texel / size % size);
            if (1..size - 1).contains(&x) && (1..size - 1).contains(&y) {
                continue;
            }
            let around: &mut [u32; 8] = across_edges.entry(cell).or_insert([NONE; 8]);
            for ny in y.saturating_sub(1)..=(y + 1).min(size - 1) {
                for nx in x.saturating_sub(1)..=(x + 1).min(size - 1) {
                    let neighbor = cell_of[(face * size + ny) * size + nx];
                    if neighbor == cell || around.contains(&neighbor) {
                        continue;
                    }
                    if let Some(free) = around.iter_mut().find(|slot| **slot == NONE) {
                        *free = neighbor;
                    }
                }
            }
        }
        Self {
            size,
            cell_of,
            place_of,
            directions,
            across_edges,
        }
    }

    /// Mean distance between cells, in radians.
    fn spacing(&self) -> f32 {
        std::f32::consts::FRAC_PI_2 / (self.size - 1) as f32
    }

    /// Where a point of a cube face lies among the cells, counted along the
    /// axes of the face. `u` and `v` run from 0 to 1.
    fn locate(&self, u: f32, v: f32) -> (f32, f32) {
        let last = (self.size - 1) as f32;
        let row = |u: f32| {
            let angle = (2.0 * u - 1.0).atan() / std::f32::consts::FRAC_PI_2 + 0.5;
            (angle * last).clamp(0.0, last)
        };
        (row(u), row(v))
    }

    fn nearest(&self, face: usize, u: f32, v: f32) -> usize {
        let (x, y) = self.locate(u, v);
        let place = (face * self.size + y.round() as usize) * self.size + x.round() as usize;
        self.cell_of[place] as usize
    }

    /// The cells within two rows and columns of `cell`, itself among them.
    fn block(&self, cell: usize, block: &mut Vec<u32>) {
        block.clear();
        let place = self.place_of[cell] as usize;
        let (x, y) = (place % self.size, place / self.size % self.size);
        let inside = 2..self.size - 2;
        if inside.contains(&x) && inside.contains(&y) {
            for row in 0..5 {
                let first = place + row * self.size - 2 * self.size - 2;
                block.extend_from_slice(&self.cell_of[first..first + 5]);
            }
            return;
        }
        block.push(cell as u32);
        for neighbor in self.around(cell) {
            for near in std::iter::once(neighbor).chain(self.around(neighbor)) {
                if !block.contains(&(near as u32)) {
                    block.push(near as u32);
                }
            }
        }
    }

    fn around(&self, cell: usize) -> impl Iterator<Item = usize> + use<> {
        let place = self.place_of[cell] as usize;
        let (x, y) = (place % self.size, place / self.size % self.size);
        let inside = 1..self.size - 1;
        let neighbors = if inside.contains(&x) && inside.contains(&y) {
            let (above, below) = (place - self.size, place + self.size);
            [
                above - 1,
                above,
                above + 1,
                place - 1,
                place + 1,
                below - 1,
                below,
                below + 1,
            ]
            .map(|place| self.cell_of[place])
        } else {
            self.across_edges[&(cell as u32)]
        };
        neighbors
            .into_iter()
            .take_while(|&neighbor| neighbor != NONE)
            .map(|neighbor| neighbor as usize)
    }

    /// The four cells around a place on a face, with bilinear weights.
    fn corners(&self, face: usize, x: f32, y: f32) -> [(usize, f32); 4] {
        let (left, top) = (
            (x as usize).min(self.size - 2),
            (y as usize).min(self.size - 2),
        );
        let (across, down) = (x - left as f32, y - top as f32);
        let cell =
            |x: usize, y: usize| self.cell_of[(face * self.size + y) * self.size + x] as usize;
        [
            (cell(left, top), (1.0 - across) * (1.0 - down)),
            (cell(left + 1, top), across * (1.0 - down)),
            (cell(left, top + 1), (1.0 - across) * down),
            (cell(left + 1, top + 1), across * down),
        ]
    }
}

fn normalized(vector: [f32; 3]) -> [f32; 3] {
    let length = vector.iter().map(|x| x * x).sum::<f32>().sqrt();
    vector.map(|x| x / length)
}

/// Texel position on the surface of an integer cube, equal on every face that
/// shares it. Same orientation as `cube_to_sphere`.
fn cube_point(face: usize, x: usize, y: usize, size: usize) -> [i32; 3] {
    let far = size as i32 - 1;
    let (s, t) = (2 * x as i32 - far, 2 * y as i32 - far);
    match face {
        0 => [far, -t, -s],
        1 => [-far, -t, s],
        2 => [s, far, t],
        3 => [s, -far, -t],
        4 => [s, -t, far],
        _ => [-s, -t, -far],
    }
}

/// Where every land cell drains to.
struct Drainage {
    /// Cells from the sea upstream: a cell always comes after its receiver.
    order: Vec<u32>,
    /// Next cell on the way to the sea; where water stops, a cell drains to itself.
    receiver: Vec<u32>,
    /// Height of the ground, or of the lake above it.
    surface: Vec<f32>,
}

/// The value of every cell of the network, worked out on all CPU cores.
async fn for_cells<T: Send>(
    mesh: &Mesh,
    pacer: &mut Pacer,
    value: impl Fn(usize) -> T + Sync,
) -> Vec<T> {
    /// Cells that one thread works on at a time.
    const PART: usize = 1 << 12;
    let work = |first: usize| {
        let cells = first..(first + PART).min(mesh.len());
        cells.map(&value).collect::<Vec<T>>()
    };
    let parts = for_all((0..mesh.len()).step_by(PART).collect(), pacer, work).await;
    parts.into_iter().flatten().collect()
}

/// A queue of cells for every level of the flood. Every cell waits only once.
struct Levels {
    /// First and last cell of every queue.
    ends: Vec<[u32; 2]>,
    /// Cell that waits behind each one.
    behind: Vec<u32>,
}

impl Levels {
    fn new(cells: usize) -> Self {
        Self {
            ends: vec![[NONE; 2]; FLOOD_LEVELS],
            behind: vec![NONE; cells],
        }
    }

    fn push(&mut self, level: usize, cell: u32) {
        let [first, last] = &mut self.ends[level];
        if *first == NONE {
            *first = cell;
        } else {
            self.behind[*last as usize] = cell;
        }
        *last = cell;
    }

    fn pop(&mut self, level: usize) -> Option<u32> {
        let first = &mut self.ends[level][0];
        let cell = (*first != NONE).then_some(*first)?;
        *first = self.behind[cell as usize];
        Some(cell)
    }
}

/// Floods the land from the sea upward. A cell drains to its steepest
/// neighbour that the flood reached earlier, or across a lake to its outlet.
/// Water stops where `ends` is true: in the sea, and in lakes without an outlet.
async fn route(
    mesh: &Mesh,
    heights: &[f32],
    sea_level: f32,
    ends: &[bool],
    pacer: &mut Pacer,
) -> Drainage {
    /// Cells between two looks at the clock.
    const PART: usize = 1 << 13;
    // A flood that spreads evenly would draw straight lines on level ground.
    const LONGEST_DELAY: u32 = 4;
    let highest = heights.iter().copied().fold(sea_level, f32::max);
    let per_unit = (FLOOD_LEVELS - 1) as f32 / (highest - sea_level).max(1.0e-6);
    let level_of = |height: f32| ((height - sea_level).max(0.0) * per_unit) as usize;

    let mut levels = Levels::new(heights.len());
    let mut receiver = vec![NONE; heights.len()];
    let mut rank = vec![NONE; heights.len()];
    let mut order = Vec::with_capacity(heights.len());
    for (cell, &height) in heights.iter().enumerate() {
        if ends[cell] {
            receiver[cell] = cell as u32;
            levels.push(level_of(height), cell as u32);
        }
    }
    // Height of the water surface once the cell's lake has filled.
    let mut surface: Vec<f32> = heights.iter().map(|height| height.max(sea_level)).collect();
    for level in 0..FLOOD_LEVELS {
        while let Some(cell) = levels.pop(level) {
            let at = cell as usize;
            rank[at] = order.len() as u32;
            order.push(cell);
            if order.len().is_multiple_of(PART) {
                pacer.pause_if_due().await;
            }
            for neighbor in mesh.around(at) {
                if receiver[neighbor] == NONE {
                    receiver[neighbor] = cell;
                    surface[neighbor] = heights[neighbor].max(surface[at]);
                    let is_lake = heights[neighbor] <= surface[at];
                    let delay = if is_lake && !ends[at] {
                        ((unit_noise(0, neighbor as u32) + 1.0) * 0.5 * LONGEST_DELAY as f32)
                            as usize
                    } else {
                        0
                    };
                    let level = level_of(surface[neighbor]).max(level) + delay;
                    levels.push(level.min(FLOOD_LEVELS - 1), neighbor as u32);
                }
            }
        }
    }
    // Water runs down the steepest slope that leads back the way the flood came.
    let steepest = |at: usize| {
        if ends[at] {
            return receiver[at];
        }
        mesh.links(at)
            .filter(|&(n, _)| rank[n] < rank[at] && surface[n] < surface[at])
            .map(|(n, closeness)| (n, (surface[at] - surface[n]) * closeness))
            .max_by(|a, b| a.1.total_cmp(&b.1))
            .map_or(receiver[at], |(lower, _)| lower as u32)
    };
    let receiver = for_cells(mesh, pacer, steepest).await;
    Drainage {
        order,
        receiver,
        surface,
    }
}

/// Water leaving every cell, in cells of full runoff. Lakes have a negative
/// `runoff` where more evaporates than falls, and so may the flow through them;
/// past their outlet it is zero then.
fn accumulate(drainage: &Drainage, runoff: &[f32]) -> Vec<f32> {
    let mut flow = runoff.to_vec();
    for &cell in drainage.order.iter().rev() {
        let receiver = drainage.receiver[cell as usize];
        if receiver != cell {
            let (cell, receiver) = (cell as usize, receiver as usize);
            let same_lake = drainage.surface[receiver] >= drainage.surface[cell];
            flow[receiver] += if same_lake {
                flow[cell]
            } else {
                flow[cell].max(0.0)
            };
        }
    }
    flow
}

/// Mean climate of a place on land.
struct Climate {
    /// Radians from the equator.
    latitude: f32,
    /// Annual mean in °C.
    temperature: f32,
    /// Millimetres a year.
    rain: f32,
}

/// Rain follows the belts of `climate.wgsl` without their regional noise.
/// `wetness` is the share that the winds bring, see [`rain::wetness`].
fn climate(
    direction: [f32; 3],
    height: f32,
    sea_level: f32,
    wetness: f32,
    rivers: &Rivers,
) -> Climate {
    let pole =
        direction[1] * rivers.axial_tilt_rad.cos() + direction[2] * rivers.axial_tilt_rad.sin();
    let latitude = pole.clamp(-1.0, 1.0).asin().abs();
    let degrees = latitude.to_degrees();
    let belt = |centre: f32, width: f32| (-(degrees - centre).powi(2) / width).exp();
    let dry = hadley_edge_deg(
        rivers.rotation_rate,
        rivers.base_temp_c,
        rivers.surface_pressure_bar,
    );
    let polar = subpolar_low_deg(rivers.rotation_rate, rivers.surface_pressure_bar);
    let belts = (200.0 * belt(0.0, 200.0) - 80.0 * belt(dry, 60.0)
        + 90.0 * belt((dry + polar) * 0.5, 200.0)
        + 90.0
        - 60.0 * smoothstep(polar + 5.0, polar + 25.0, degrees))
    .max(10.0);
    let supply = (0.25 + 0.75 * rivers.ocean_fraction) * (0.5 + rivers.ocean_fraction);
    let temperature = rivers.base_temp_c + 15.0
        - thermal_drop(latitude, rivers)
        - 32.5 * (height - sea_level).max(0.0);
    Climate {
        latitude,
        temperature,
        rain: 7.0 * wetness * belts * supply * water_cycle(rivers.surface_pressure_bar),
    }
}

/// How much colder it is than below the sun of an airy Earth, at an angle from
/// it. Heavy air evens this out around its mean over the sphere, 12.95 °C.
fn thermal_drop(angle: f32, rivers: &Rivers) -> f32 {
    let across = (angle / std::f32::consts::FRAC_PI_2).min(1.0);
    let drop = 50.0 * (0.4 * across + 0.6 * across * across);
    drop + (1.0 - temperature_contrast(rivers.surface_pressure_bar)) * (12.95 - drop)
}

/// Water that open ground can lose to the air, in millimetres a year.
fn evaporation(temperature: f32) -> f32 {
    (50.0 * (temperature + 5.0)).max(50.0)
}

/// Annual runoff in units of 400 mm, a little over Earth's mean. What warmth
/// evaporates (Turc-Pike) never reaches a river, so deserts have few of their
/// own. Frozen ground sheds none.
fn annual_runoff(
    direction: [f32; 3],
    height: f32,
    sea_level: f32,
    wetness: f32,
    rivers: &Rivers,
) -> f32 {
    let Climate {
        temperature, rain, ..
    } = climate(direction, height, sea_level, wetness, rivers);
    let evaporation = evaporation(temperature);
    let evaporated = rain / (1.0 + (rain / evaporation).powi(2)).sqrt();
    (rain - evaporated) / 400.0 * smoothstep(-12.0, 4.0, temperature)
}

/// What the rivers did to the land, and where they flow.
struct Carved {
    /// Height change of every cell: valleys sink, and the crust under them
    /// rises as it sheds weight.
    change: Vec<f32>,
    receiver: Vec<u32>,
    flow: Vec<f32>,
}

async fn carve(
    mesh: &Mesh,
    inland: &mut Inland,
    sea_level: f32,
    rivers: &Rivers,
    pacer: &mut Pacer,
) -> Carved {
    /// Most rounds until all lakes have settled.
    const SETTLING: u32 = 6;
    let still: Vec<bool> = (0..mesh.len())
        .map(|cell| inland.ends[cell] || inland.filled[cell])
        .collect();
    let mut carved: Vec<f32> = inland
        .heights
        .iter()
        .enumerate()
        .map(|(cell, &height)| {
            if still[cell] {
                return height;
            }
            height + ROUGHNESS * unit_noise(rivers.seed, cell as u32)
        })
        .collect();
    let start = carved.clone();
    let crust = Crust::new(mesh);
    let mut raised = vec![0.0; carved.len()];
    // Settling usually takes about half of its rounds.
    let reached = |rounds: u32| {
        let share = rounds as f32 / (ROUNDS + SETTLING / 2) as f32;
        TRACED.start + share.min(1.0) * (TRACED.end - TRACED.start)
    };
    for round in 0..ROUNDS {
        pacer.reached(reached(round));
        pacer.pause_if_due().await;
        let drainage = route(mesh, &carved, sea_level, &inland.ends, pacer).await;
        pacer.pause_if_due().await;
        let flow = accumulate(&drainage, &inland.runoff);
        for &cell in &drainage.order {
            let at = cell as usize;
            let receiver = drainage.receiver[at] as usize;
            // The receiver already has its new height, so any step is stable.
            let base = carved[receiver].max(sea_level);
            if !still[at] && carved[at] > base {
                let cut = INCISION
                    * rivers.strength
                    * flow[at].max(0.0).sqrt()
                    * mesh.closeness(at, receiver);
                carved[at] = (carved[at] + cut * base) / (1.0 + cut);
            }
        }
        // Soil creeps down the slopes between streams, which joins furrows that
        // lie side by side into fewer, wider valleys.
        let before = carved;
        let (ends, runoff) = (&inland.ends, &inland.runoff);
        carved = for_cells(mesh, pacer, |point| {
            let height = before[point];
            let (sum, count) = mesh
                .around(point)
                .filter(|&n| !ends[n])
                .fold((0.0, 0.0), |(sum, count), n| (sum + before[n], count + 1.0));
            if still[point] || count == 0.0 {
                return height;
            }
            // Nothing creeps where no water ever runs.
            let wet = (10.0 * runoff[point]).min(1.0);
            let creep = CREEP * rivers.strength * wet / (1.0 + flow[point].max(0.0) / CREEP_FLOW);
            height + creep.min(1.0) * (sum / count - height)
        })
        .await;
        let removed: Vec<f32> = (0..carved.len())
            .map(|cell| start[cell] + raised[cell] - carved[cell])
            .collect();
        for (cell, rise) in crust.spread(&removed).into_iter().enumerate() {
            if still[cell] {
                continue;
            }
            // The rise fades out toward the shore, which stays in place.
            let inland = smoothstep(0.0, 0.1, start[cell] - sea_level);
            let rise = REBOUND * rise * inland;
            carved[cell] += rise - raised[cell];
            raised[cell] = rise;
        }
        pacer.pause_if_due().await;
        inland.fit(mesh, &flow);
        inland.settle(mesh, &drainage, &flow);
    }
    // The lakes have to agree with the rivers that reach them in the end.
    let mut settled = 0;
    let (drainage, flow) = loop {
        pacer.reached(reached(ROUNDS + settled));
        pacer.pause_if_due().await;
        let drainage = route(mesh, &carved, sea_level, &inland.ends, pacer).await;
        pacer.pause_if_due().await;
        let flow = accumulate(&drainage, &inland.runoff);
        settled += 1;
        if settled == SETTLING || !inland.settle(mesh, &drainage, &flow) {
            break (drainage, flow);
        }
    };
    Carved {
        change: carved
            .iter()
            .zip(&start)
            .map(|(end, start)| end - start)
            .collect(),
        receiver: drainage.receiver,
        flow,
    }
}

/// Coarse grid on which the crust carries its load.
struct Crust {
    grid: Grid,
    /// Coarse cells around every fine cell, with their weights.
    support: Vec<[(u32, f32); 4]>,
}

impl Crust {
    fn new(mesh: &Mesh) -> Self {
        let grid = Grid::new(CRUST_RESOLUTION);
        let support = mesh
            .points
            .iter()
            .map(|&[x, y, z]| {
                let (face, u, v) = direction_to_face_uv(x, y, z);
                let (x, y) = grid.locate(u, v);
                grid.corners(face, x, y)
                    .map(|(cell, weight)| (cell as u32, weight))
            })
            .collect();
        Self { grid, support }
    }

    /// Averages a load over the width that the crust bends across.
    fn spread(&self, load: &[f32]) -> Vec<f32> {
        const PASSES: usize = 3;
        let mut sums = vec![(0.0, 0.0); self.grid.directions.len()];
        for (load, support) in load.iter().zip(&self.support) {
            for &(cell, weight) in support {
                sums[cell as usize].0 += load * weight;
                sums[cell as usize].1 += weight;
            }
        }
        let mut coarse: Vec<f32> = sums.iter().map(|(sum, weight)| sum / weight).collect();
        for _ in 0..PASSES {
            coarse = (0..coarse.len())
                .map(|cell| {
                    let (sum, count) = self
                        .grid
                        .around(cell)
                        .fold((coarse[cell], 1.0), |(sum, count), n| {
                            (sum + coarse[n], count + 1.0)
                        });
                    sum / count
                })
                .collect();
        }
        self.support
            .iter()
            .map(|support| {
                support
                    .iter()
                    .map(|&(cell, weight)| coarse[cell as usize] * weight)
                    .sum()
            })
            .collect()
    }
}

/// The rivers and glaciers of a planet, ready to be carved into its terrain.
pub struct RiverNetwork {
    places: Places,
    carved: Carved,
    /// Hollows below sea level that are land, see [`Inland`].
    filled: Vec<bool>,
    /// Rivers fill them; without rivers they stay as they are.
    fills: bool,
    /// Water surface of the lakes, and minus infinity elsewhere.
    lakes: Vec<f32>,
    glaciers: Option<Glaciers>,
    land: Vec<bool>,
    sea_level: f32,
}

impl RiverNetwork {
    /// Points along a face edge of the relief that rivers are traced on.
    pub const RELIEF_RESOLUTION: u32 = 768;

    /// Lets water and ice run over `relief`, the planet's untouched terrain at
    /// [`Self::RELIEF_RESOLUTION`]. Without `winds` every place gets the rain of
    /// its latitude. `None` on worlds without liquid water. `meshes` spares the
    /// next planet with the same seed a good part of the work.
    pub async fn trace(
        meshes: &MeshCache,
        relief: &TectonicTerrain,
        sea_level: f32,
        rivers: &Rivers,
        winds: Option<&Winds>,
        pacer: &mut Pacer,
    ) -> Option<Self> {
        Self::trace_on_grid(meshes, RESOLUTION, relief, sea_level, rivers, winds, pacer).await
    }

    async fn trace_on_grid(
        meshes: &MeshCache,
        size: usize,
        relief: &TectonicTerrain,
        sea_level: f32,
        rivers: &Rivers,
        winds: Option<&Winds>,
        pacer: &mut Pacer,
    ) -> Option<Self> {
        if !rivers.flow() {
            return None;
        }
        let (grid, mesh) = meshes.scattered(size, rivers.seed, pacer).await;
        pacer.reached(TRACED.start);
        let height = |cell: usize| relief.height_at(mesh.points[cell]);
        let heights = for_cells(&mesh, pacer, height).await;
        let wetness = match winds {
            Some(winds) => rain::wetness(&mesh, relief, sea_level, winds, pacer).await,
            None => vec![1.0; heights.len()],
        };
        pacer.pause_if_due().await;
        let mut inland = Inland::new(&mesh, &heights, sea_level, &wetness, rivers, pacer).await;
        pacer.pause_if_due().await;
        let carved = carve(&mesh, &mut inland, sea_level, rivers, pacer).await;
        pacer.pause_if_due().await;
        let valleys: Vec<f32> = inland
            .heights
            .iter()
            .zip(&carved.change)
            .map(|(height, change)| height + change)
            .collect();
        pacer.reached(TRACED.end);
        let drainage = route(&mesh, &valleys, sea_level, &inland.ends, pacer).await;
        let glaciers = Glaciers::new(
            &mesh, &valleys, &drainage, sea_level, &wetness, rivers, pacer,
        )
        .await;
        pacer.pause_if_due().await;
        let mut lakes = inland.lakes(&mesh, &valleys, &drainage.surface);
        if let Some(glaciers) = &glaciers {
            for (cell, lake) in lakes.iter_mut().enumerate() {
                if glaciers.sea[cell] {
                    *lake = f32::NEG_INFINITY;
                } else if !lake.is_finite() {
                    *lake = glaciers.lakes[cell];
                }
            }
        }
        let land = match &glaciers {
            Some(glaciers) => glaciers.sea.iter().map(|sea| !sea).collect(),
            None => valleys.iter().map(|&height| height > sea_level).collect(),
        };
        let points = smooth_courses(&mesh, &carved, pacer).await;
        Some(Self {
            places: Places { grid, points },
            carved,
            filled: inland.filled,
            fills: rivers.strength > 0.0,
            lakes,
            glaciers,
            land,
            sea_level,
        })
    }

    /// Carves the valleys into the planet's terrain at any resolution, then the
    /// troughs and fjords of the glaciers, and fills the lakes.
    pub async fn carve(&self, terrain: &mut TectonicTerrain, pacer: &mut Pacer) {
        pacer.reached(CARVING);
        let sea_level = self.sea_level;
        let resolution = terrain.resolution as usize;
        let place = |index: usize| index as f32 / (resolution - 1) as f32;
        let near_land = self.places.near(&self.land);
        let carve_row = |(face, row, heights): (usize, usize, &mut [f32])| {
            let mut finder = self.places.finder(REACH);
            let mut near_finder = self.places.finder(ICE_REACH);
            for (column, height) in heights.iter_mut().enumerate() {
                let (u, v) = (place(column), place(row));
                if *height <= sea_level {
                    if !self.fills || !near_land[self.places.grid.nearest(face, u, v)] {
                        continue;
                    }
                    let shares = near_finder.shares(face, u, v);
                    let hollow = mean(shares, |point| f32::from(self.filled[point]));
                    let sea = mean(shares, |point| {
                        f32::from(!self.land[point] && !self.filled[point])
                    });
                    if hollow.max(LEAST_SEA) <= sea {
                        continue;
                    }
                    *height = sea_level + inland::FLOOR;
                }
                let cut = mean(finder.shares(face, u, v), |point| self.carved.change[point]);
                // Land stays land: rivers end at the sea.
                let lowest = sea_level + 1.0e-4 * (*height - sea_level).min(1.0);
                *height = (*height + cut).max(lowest);
                let shares = near_finder.shares(face, u, v);
                if let Some(glaciers) = &self.glaciers {
                    *height -= mean(shares, |point| glaciers.cut[point]);
                    // Only a fjord lets the sea in.
                    if mean(shares, |point| f32::from(glaciers.sea[point])) < 0.35 {
                        *height = height.max(lowest);
                    }
                }
                if let Some((surface, cover)) = lake(&self.lakes, shares) {
                    *height += (surface - *height) * cover;
                }
            }
        };
        let faces = terrain.faces.iter_mut().enumerate();
        let rows = faces.flat_map(|(face, heights)| {
            let rows = heights.chunks_mut(resolution).enumerate();
            rows.map(move |(row, heights)| (face, row, heights))
        });
        for_all(rows.collect(), pacer, carve_row).await;
    }

    pub async fn map(&self, pacer: &mut Pacer) -> RiverMap {
        pacer.reached(DRAWING);
        RiverMap::draw(
            &self.places,
            &self.carved,
            &self.lakes,
            self.glaciers.as_ref(),
            &self.land,
            pacer,
        )
        .await
    }
}

/// Water surface of the lake among these points, and how much of the place it
/// covers.
fn lake(lakes: &[f32], shares: &[(usize, f32)]) -> Option<(f32, f32)> {
    let (surface, share) = lake_share(lakes, shares)?;
    Some((
        surface,
        smoothstep(LAKE_SHORE - 0.1, LAKE_SHORE + 0.1, share),
    ))
}

/// Water surface of the lake among these points, and how many of them it covers.
fn lake_share(lakes: &[f32], shares: &[(usize, f32)]) -> Option<(f32, f32)> {
    let (mut surface, mut share) = (0.0, 0.0);
    for &(point, weight) in shares {
        if lakes[point].is_finite() {
            surface += lakes[point] * weight;
            share += weight;
        }
    }
    (share > 0.0).then_some((surface / share, share))
}

/// Places of the points once those along rivers have moved onto smooth lines,
/// which rounds the corners between one and the next. The banks move along.
async fn smooth_courses(mesh: &Mesh, carved: &Carved, pacer: &mut Pacer) -> Vec<[f32; 3]> {
    /// Smaller streams stay where they are.
    const SMOOTH_FLOW: f32 = VISIBLE_FLOW / 8.0;
    const ROUNDS: usize = 6;
    /// Farthest that a point moves, in spacings of the mesh.
    const FARTHEST: f32 = 0.8;
    // Main tributary of every point.
    let mut upstream = vec![NONE; mesh.len()];
    for (point, &receiver) in carved.receiver.iter().enumerate() {
        let main = &mut upstream[receiver as usize];
        let flow = |point: u32| carved.flow[point as usize];
        if receiver as usize != point && (*main == NONE || flow(*main) < flow(point as u32)) {
            *main = point as u32;
        }
    }
    let mut shifts = vec![[0.0; 3]; mesh.len()];
    for _ in 0..ROUNDS {
        let before = shifts;
        shifts = for_cells(mesh, pacer, |point| {
            let aim = if carved.flow[point] >= SMOOTH_FLOW {
                let next = carved.receiver[point] as usize;
                // The ends of a river have nothing to line up with.
                if upstream[point] == NONE || next == point {
                    return before[point];
                }
                let place = |n: usize| -> [f32; 3] {
                    std::array::from_fn(|i| mesh.points[n][i] + before[n][i])
                };
                minus(
                    mix(place(upstream[point] as usize), place(next), 0.5),
                    mesh.points[point],
                )
            } else {
                let (sum, count) = mesh.around(point).fold(([0.0; 3], 0.0), |(sum, count), n| {
                    (std::array::from_fn(|i| sum[i] + before[n][i]), count + 1.0)
                });
                sum.map(|sum: f32| sum / count)
            };
            let aim = mix(before[point], aim, 0.5);
            let length = dot(aim, aim).sqrt();
            let within = (FARTHEST * mesh.spacing / length.max(1.0e-12)).min(1.0);
            aim.map(|aim| aim * within)
        })
        .await;
    }
    mesh.points
        .iter()
        .zip(shifts)
        .map(|(&point, shift)| normalized(std::array::from_fn(|i| point[i] + shift[i])))
        .collect()
}

/// Finds the points near a place on the sphere.
struct Places {
    /// Its cell `i` lies near point `i`.
    grid: Arc<Grid>,
    points: Vec<[f32; 3]>,
}

impl Places {
    /// Cells of the grid that have a marked point close by.
    fn near(&self, marked: &[bool]) -> Vec<bool> {
        let mut near = vec![false; marked.len()];
        let mut block = Vec::new();
        for cell in (0..marked.len()).filter(|&cell| marked[cell]) {
            self.grid.block(cell, &mut block);
            for &around in &block {
                near[around as usize] = true;
            }
        }
        near
    }

    /// Points within `reach` have a say, in spacings of the network.
    fn finder(&self, reach: f32) -> Finder<'_> {
        Finder {
            places: self,
            scale: (reach * self.grid.spacing()).powi(-2),
            cell: NONE as usize,
            block: Vec::new(),
            shares: Vec::new(),
        }
    }
}

/// Looks up one place after another, fastest when they are close together.
struct Finder<'a> {
    places: &'a Places,
    /// One over the square of the reach.
    scale: f32,
    cell: usize,
    /// Points around `cell`.
    block: Vec<u32>,
    shares: Vec<(usize, f32)>,
}

impl Finder<'_> {
    /// The points around a place with their weights, which add up to one. The
    /// weights fall off smoothly and alike in every direction.
    fn shares(&mut self, face: usize, u: f32, v: f32) -> &[(usize, f32)] {
        let cell = self.places.grid.nearest(face, u, v);
        if cell != self.cell {
            self.cell = cell;
            self.places.grid.block(cell, &mut self.block);
        }
        let place = cube_to_sphere(face as u32, u, v);
        self.shares.clear();
        let mut sum = 0.0;
        for &point in &self.block {
            let point = point as usize;
            let left = 1.0 - squared_distance(place, self.places.points[point]) * self.scale;
            if left > 0.0 {
                self.shares.push((point, left * left));
                sum += left * left;
            }
        }
        if self.shares.is_empty() {
            self.shares.push((cell, 1.0));
            sum = 1.0;
        }
        for (_, share) in &mut self.shares {
            *share /= sum;
        }
        &self.shares
    }
}

fn mean(shares: &[(usize, f32)], of: impl Fn(usize) -> f32) -> f32 {
    shares.iter().map(|&(point, share)| of(point) * share).sum()
}

/// Weights of the four texels around a place `f` of the way from the second to
/// the third, as `water_weights` in `water_edges.wgsl`.
fn water_weights(f: f32) -> [f32; 4] {
    let near = |f: f32| (4.0 + f * f * (3.0 * f - 6.0)) / 6.0;
    let far = |f: f32| f * f * f / 6.0;
    [far(1.0 - f), near(f), near(1.0 - f), far(f)]
}

/// Half of the width of a river's water up close, in cells of the network; the
/// same as in `water_edges.wgsl`. The map holds no narrower rivers.
fn half_width(size: f32) -> f32 {
    (0.04 + 0.21 * size * size).max(0.08)
}

/// Cube map of the rivers for the surface colour, about 10 km per texel on
/// Earth. Texel centres follow the GPU's cube maps.
#[derive(Debug, Clone)]
pub struct RiverMap {
    /// Per texel, from 0 to 255: the size of the river around, how near it is,
    /// glacier ice, and how much of the ground around lies under a lake. The
    /// edges of rivers and lakes are found after filtering, in
    /// `water_edges.wgsl`, or they would show the texels as stairs.
    pub faces: [Vec<[u8; 4]>; 6],
}

impl RiverMap {
    pub const RESOLUTION: usize = 1024;

    /// How much of a place on a face a lake covers, for a map of this many
    /// pixels along a face; the same as `lake_cover` in `water_edges.wgsl`.
    pub fn lake_at(&self, face: usize, u: f32, v: f32, face_resolution: u32) -> f32 {
        let share = self.filtered(3, face, u, v);
        let pixel = std::f32::consts::FRAC_PI_2 / face_resolution as f32;
        let half_width = (100.0 * pixel).clamp(0.02, 0.1);
        smoothstep(LAKE_SHORE - half_width, LAKE_SHORE + half_width, share)
    }

    /// A channel at a place on a face, from 0 to 1, filtered as in the shaders.
    fn filtered(&self, channel: usize, face: usize, u: f32, v: f32) -> f32 {
        let place = |u: f32| u * Self::RESOLUTION as f32 - 0.5;
        let (x, y) = (place(u), place(v));
        let (columns, rows) = (water_weights(x - x.floor()), water_weights(y - y.floor()));
        let mut sum = 0.0;
        for (j, row) in rows.iter().enumerate() {
            for (i, column) in columns.iter().enumerate() {
                let texel = |start: f32, step: usize| start.floor() as i32 + step as i32 - 1;
                sum += column * row * self.texel(channel, face, texel(x, i), texel(y, j));
            }
        }
        sum
    }

    /// Channel of a texel; past the edge of a face, of the one on the next.
    fn texel(&self, channel: usize, face: usize, column: i32, row: i32) -> f32 {
        let size = Self::RESOLUTION;
        let inside = |index: i32| usize::try_from(index).ok().filter(|&index| index < size);
        let (face, column, row) = match (inside(column), inside(row)) {
            (Some(column), Some(row)) => (face, column, row),
            _ => {
                let place = |index: i32| (index as f32 + 0.5) / size as f32;
                let [x, y, z] = cube_to_sphere(face as u32, place(column), place(row));
                let (face, u, v) = direction_to_face_uv(x, y, z);
                let texel = |u: f32| ((u * size as f32) as usize).min(size - 1);
                (face, texel(u), texel(v))
            }
        };
        f32::from(self.faces[face][row * size + column][channel]) / 255.0
    }

    /// Draws every river and glacier as a smooth line that widens with its
    /// flow, and the lakes.
    async fn draw(
        places: &Places,
        carved: &Carved,
        lakes: &[f32],
        glaciers: Option<&Glaciers>,
        land: &[bool],
        pacer: &mut Pacer,
    ) -> Self {
        let size = Self::RESOLUTION;
        let grid = &places.grid;
        let rivers = Reaches::new(
            places,
            &carved.receiver,
            &carved.flow,
            land,
            VISIBLE_FLOW..GREAT_FLOW,
        );
        let ice = glaciers.map(|glaciers| {
            let (receiver, flow) = (&glaciers.receiver, &glaciers.flow);

            Reaches::new(places, receiver, flow, land, VISIBLE_ICE..GREAT_ICE)
        });
        let is_lake: Vec<bool> = lakes.iter().map(|lake| lake.is_finite()).collect();
        let near_lake = places.near(&is_lake);
        let draw_row = |(face, row): (usize, usize)| {
            let mut finder = places.finder(ICE_REACH);
            let mut block = Block::default();
            let mut texels = vec![[0; 4]; size];
            for (column, texel) in texels.iter_mut().enumerate() {
                let place = |index: usize| (index as f32 + 0.5) / size as f32;
                let (u, v) = (place(column), place(row));
                let point = || cube_to_sphere(face as u32, u, v);
                let cell = grid.nearest(face, u, v);
                let mut cover = [0.0_f32; 4];
                if rivers.near[cell] {
                    let (point, step) = (point(), 1.0 / size as f32);
                    let steps = [(step, 0.0), (0.0, step)]
                        .map(|(du, dv)| minus(cube_to_sphere(face as u32, u + du, v + dv), point));
                    cover[..2].copy_from_slice(&rivers.cover(
                        grid,
                        block.around(grid, cell),
                        point,
                        steps,
                    ));
                }
                if near_lake[cell]
                    && let Some((_, share)) = lake_share(lakes, finder.shares(face, u, v))
                {
                    cover[3] = share;
                }
                if let Some(ice) = &ice
                    && ice.near[cell]
                {
                    cover[2] = ice.ice_cover(grid, cell, point());
                    cover[3] *= 1.0 - cover[2];
                }
                *texel = cover.map(|cover| (cover * 255.0).round() as u8);
            }
            texels
        };
        pacer.pause_if_due().await;
        let rows = (0..6).flat_map(|face| (0..size).map(move |row| (face, row)));
        let rows = for_all(rows.collect(), pacer, draw_row).await;
        Self {
            faces: std::array::from_fn(|face| rows[face * size..][..size].concat()),
        }
    }
}

/// The cells around the last one asked for, see [`Grid::block`].
#[derive(Default)]
struct Block {
    cell: Option<usize>,
    cells: Vec<u32>,
}

impl Block {
    fn around(&mut self, grid: &Grid, cell: usize) -> &[u32] {
        if self.cell != Some(cell) {
            self.cell = Some(cell);
            grid.block(cell, &mut self.cells);
        }
        &self.cells
    }
}

/// A short straight piece of a river or glacier between two points on the unit sphere.
struct Reach {
    from: [f32; 3],
    to: [f32; 3],
    /// 0 for the smallest one shown, 1 for the largest.
    size: f32,
}

/// The visible rivers or glaciers, sorted by the grid cell they pass.
struct Reaches {
    pieces: Vec<Reach>,
    /// Pieces of cell `c` are `starts[c]..starts[c + 1]`.
    starts: Vec<u32>,
    /// Cells within two rows and columns of one that has some.
    near: Vec<bool>,
}

impl Reaches {
    /// Shows what flows over land at the start of the `visible` range or more.
    fn new(
        places: &Places,
        receiver: &[u32],
        flow: &[f32],
        land: &[bool],
        visible: std::ops::Range<f32>,
    ) -> Self {
        const PIECES: usize = 6;
        let (grid, points) = (&places.grid, &places.points);
        let shown = |point: usize| land[point] && flow[point] >= visible.start;
        let middle = |a: usize, b: usize| mix(points[a], points[b], 0.5);

        // Where the shown rivers that end in a point come from.
        let mut has_donor = vec![false; points.len()];
        for point in (0..points.len()).filter(|&point| shown(point)) {
            has_donor[receiver[point] as usize] = true;
        }
        let mut placed: Vec<(u32, Reach)> = Vec::new();
        let mut near = vec![false; points.len()];
        let mut block = Block::default();
        // Every river runs from the middle between two points through the next
        // one to the middle beyond, bent smoothly at the point.
        let mut bend = |from: [f32; 3], point: usize| {
            let size = (flow[point] / visible.start).ln() / (visible.end / visible.start).ln();
            let next = receiver[point] as usize;
            let mouth = if land[next] {
                middle(point, next)
            } else {
                points[next]
            };
            let at = |t: f32| {
                let bow = points[point];
                wind(
                    mix(mix(from, bow, t), mix(bow, mouth, t), t),
                    grid.spacing(),
                )
            };
            for piece in 0..PIECES {
                let reach = Reach {
                    from: at(piece as f32 / PIECES as f32),
                    to: at((piece + 1) as f32 / PIECES as f32),
                    size: size.min(1.0),
                };
                let [x, y, z] = mix(reach.from, reach.to, 0.5);
                let (face, u, v) = direction_to_face_uv(x, y, z);
                let cell = grid.nearest(face, u, v);
                for &around in block.around(grid, cell) {
                    near[around as usize] = true;
                }
                placed.push((cell as u32, reach));
            }
        };
        for point in (0..points.len()).filter(|&point| shown(point)) {
            let next = receiver[point] as usize;
            if !has_donor[point] {
                bend(points[point], point);
            }
            if next != point && shown(next) {
                bend(middle(point, next), next);
            }
        }
        placed.sort_by_key(|&(cell, _)| cell);
        let mut starts = vec![0; points.len() + 1];
        for &(cell, _) in &placed {
            starts[cell as usize + 1] += 1;
        }
        for cell in 0..points.len() {
            starts[cell + 1] += starts[cell];
        }
        Self {
            pieces: placed.into_iter().map(|(_, reach)| reach).collect(),
            starts,
            near,
        }
    }

    /// Size of the river in the `block` of cells whose water comes nearest to
    /// `point`, and how near that is. Zero is no river.
    ///
    /// Nearness falls with the squared distance to the middle of the river less
    /// that to its bank, which stays smooth across a river and where two meet.
    /// Filtering the map blurs it, and that raises a squared distance by a third
    /// of the squared spacing of the texels across the river; this is taken off
    /// here. `steps` lead from `point` to the next texels.
    fn cover(&self, grid: &Grid, block: &[u32], point: [f32; 3], steps: [[f32; 3]; 2]) -> [f32; 2] {
        let cell_width = grid.spacing();
        let pieces = block.iter().flat_map(|&cell| {
            let cell = cell as usize;
            &self.pieces[self.starts[cell] as usize..self.starts[cell + 1] as usize]
        });
        let from_water = |reach: &Reach| {
            let distance = distance_to(point, reach.from, reach.to) / cell_width;
            distance * distance - half_width(reach.size).powi(2)
        };
        let nearest = pieces
            .map(|reach| (from_water(reach), reach))
            .min_by(|a, b| a.0.total_cmp(&b.0));
        let Some((from_water, reach)) = nearest.filter(|nearest| nearest.0 < RIVER_REACH) else {
            return [0.0; 2];
        };
        let across = normalized(rain::cross(point, minus(reach.to, reach.from)));
        let blur: f32 = steps
            .map(|step| (dot(step, across) / cell_width).powi(2) / 3.0)
            .iter()
            .sum();
        [
            0.2 + 0.8 * reach.size,
            ((RIVER_REACH - from_water + blur) / RIVER_SPAN).min(1.0),
        ]
    }

    /// Ice that the glaciers around `cell` put on `point`.
    fn ice_cover(&self, grid: &Grid, cell: usize, point: [f32; 3]) -> f32 {
        let cell_width = grid.spacing();
        let mut cover = 0.0_f32;
        for cell in std::iter::once(cell).chain(grid.around(cell)) {
            let pieces = self.starts[cell] as usize..self.starts[cell + 1] as usize;
            for reach in &self.pieces[pieces] {
                let distance = distance_to(point, reach.from, reach.to) / cell_width;
                let half_width = 0.22 + 0.4 * reach.size;
                cover = cover.max(1.0 - smoothstep(half_width - 0.2, half_width + 0.2, distance));
            }
        }
        cover
    }
}

/// Shifts a place on a river a little, so that it winds between the points of
/// the network. The shift depends on the place alone, which keeps reaches joined.
fn wind(place: [f32; 3], spacing: f32) -> [f32; 3] {
    /// Length and width of the bends, in spacings of the network.
    const BENDS: [(f32, f32); 2] = [(2.2, 0.42), (0.9, 0.16)];
    let mut shifted = place;
    for (wave, (length, width)) in BENDS.into_iter().enumerate() {
        let scaled = place.map(|x| x / (length * spacing));
        for (axis, x) in shifted.iter_mut().enumerate() {
            *x += width * spacing * smooth_noise(30 + (3 * wave + axis) as u32, scaled);
        }
    }
    normalized(shifted)
}

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn minus(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    std::array::from_fn(|i| a[i] - b[i])
}

fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
    a.iter().zip(b).map(|(a, b)| a * b).sum()
}

fn squared_distance(a: [f32; 3], b: [f32; 3]) -> f32 {
    let between = minus(a, b);
    dot(between, between)
}

fn distance_to(point: [f32; 3], from: [f32; 3], to: [f32; 3]) -> f32 {
    let (along, away) = (minus(to, from), minus(point, from));
    let t = (dot(away, along) / dot(along, along).max(1.0e-12)).clamp(0.0, 1.0);
    squared_distance(point, mix(from, to, t)).sqrt()
}

/// Noise from -1 to 1 that changes smoothly over a distance of one.
fn smooth_noise(seed: u32, place: [f32; 3]) -> f32 {
    let low = place.map(f32::floor);
    let part: [f32; 3] = std::array::from_fn(|i| smoothstep(0.0, 1.0, place[i] - low[i]));
    let mut sum = 0.0;
    for corner in 0..8 {
        let mut weight = 1.0;
        let mut cell = 0_u32;
        for axis in 0..3 {
            let far = corner >> axis & 1;
            weight *= if far == 1 {
                part[axis]
            } else {
                1.0 - part[axis]
            };
            cell = cell
                .wrapping_mul(0x01F1_F1F1)
                .wrapping_add((low[axis] as i32 + far) as u32);
        }
        sum += weight * unit_noise(seed, cell);
    }
    sum
}

/// Repeatable noise from -1 to 1.
fn unit_noise(seed: u32, cell: u32) -> f32 {
    let mut hash = cell.wrapping_mul(0x9E37_79B1) ^ seed.wrapping_mul(0x85EB_CA77);
    hash = (hash ^ (hash >> 15)).wrapping_mul(0x2C1B_3C6D);
    hash = (hash ^ (hash >> 12)).wrapping_mul(0x297A_2D39);
    ((hash ^ (hash >> 15)) & 0xFFFF) as f32 / 32767.5 - 1.0
}

fn smoothstep(edge0: f32, edge1: f32, x: f32) -> f32 {
    let t = ((x - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashSet;

    pub(super) const EARTH: Rivers = Rivers {
        strength: 1.0,
        glaciers: 0.0,
        seed: 42,
        base_temp_c: 15.0,
        axial_tilt_rad: 0.41,
        ocean_fraction: 0.7,
        surface_pressure_bar: 1.0,
        rotation_rate: 1.0,
    };

    /// A lumpy continent around +X that spreads over five cube faces, with
    /// the sea at height 0.
    pub(super) fn continent(direction: [f32; 3]) -> f32 {
        let [x, y, z] = direction;
        let lumps = (9.0 * y + 2.0 * z).sin() * (11.0 * z).cos() + (23.0 * (y - z)).sin() * 0.3;
        0.6 * x + 0.12 * lumps
    }

    pub(super) fn terrain(resolution: u32) -> TectonicTerrain {
        let place = |index: u32| index as f32 / (resolution - 1) as f32;
        let faces = std::array::from_fn(|face| {
            (0..resolution * resolution)
                .map(|index| {
                    let (x, y) = (place(index % resolution), place(index / resolution));
                    continent(cube_to_sphere(face as u32, x, y))
                })
                .collect()
        });
        TectonicTerrain { faces, resolution }
    }

    pub(super) fn carve_on_grid(terrain: &mut TectonicTerrain, rivers: &Rivers) {
        let meshes = MeshCache::default();
        let mut pacer = Pacer::default();
        let network =
            RiverNetwork::trace_on_grid(&meshes, 65, terrain, 0.0, rivers, None, &mut pacer);
        if let Some(network) = pollster::block_on(network) {
            pollster::block_on(network.carve(terrain, &mut Pacer::default()));
        }
    }

    pub(super) fn mesh(size: usize) -> (Grid, Mesh) {
        let grid = Grid::new(size);
        let mesh = pollster::block_on(Mesh::scatter(&grid, 1, &mut Pacer::default()));
        (grid, mesh)
    }

    fn drained(mesh: &Mesh, heights: &[f32]) -> Drainage {
        let mut pacer = Pacer::default();
        pollster::block_on(route(mesh, heights, 0.0, &sea_of(heights), &mut pacer))
    }

    pub(super) fn sea_of(heights: &[f32]) -> Vec<bool> {
        heights.iter().map(|&height| height <= 0.0).collect()
    }

    pub(super) fn heights(mesh: &Mesh) -> Vec<f32> {
        mesh.points.iter().map(|&point| continent(point)).collect()
    }

    #[test]
    fn cells_meet_across_every_cube_edge() {
        let size = 17;
        let grid = Grid::new(size);
        // Faces share their edges, and three faces share each corner.
        assert_eq!(grid.directions.len(), 6 * size * size - 12 * size + 8);
        for cell in 0..grid.directions.len() {
            for neighbor in grid.around(cell) {
                assert!(grid.around(neighbor).any(|back| back == cell));
                let apart = squared_distance(grid.directions[cell], grid.directions[neighbor]);
                assert!(apart.sqrt() < 2.0 * grid.spacing(), "{cell} to {neighbor}");
            }
            let neighbors: Vec<usize> = grid.around(cell).collect();
            assert!(neighbors.len() >= 6, "cell {cell} has {neighbors:?}");
        }
    }

    #[test]
    fn blocks_reach_across_cube_edges() {
        let grid = Grid::new(17);
        let mut block = Vec::new();
        for (cell, &direction) in grid.directions.iter().enumerate() {
            grid.block(cell, &mut block);
            let [x, y, z] = direction;
            let (face, u, v) = direction_to_face_uv(x, y, z);
            assert_eq!(grid.nearest(face, u, v), cell);
            for (other, &there) in grid.directions.iter().enumerate() {
                let near = squared_distance(direction, there).sqrt() < 1.6 * grid.spacing();
                assert!(
                    !near || block.contains(&(other as u32)),
                    "{cell} to {other}"
                );
            }
        }
    }

    #[test]
    fn all_land_drains_to_the_sea_and_rivers_grow_downstream() {
        let (_, mesh) = mesh(65);
        let heights = heights(&mesh);
        let drainage = drained(&mesh, &heights);
        assert_eq!(drainage.order.len(), heights.len());

        let mut rank = vec![0; heights.len()];
        for (index, &cell) in drainage.order.iter().enumerate() {
            rank[cell as usize] = index;
        }
        let flow = accumulate(&drainage, &vec![1.0; heights.len()]);
        for (cell, &receiver) in drainage.receiver.iter().enumerate() {
            let receiver = receiver as usize;
            if heights[cell] <= 0.0 {
                assert_eq!(receiver, cell, "the sea is where water stops");
                continue;
            }
            assert!(rank[receiver] < rank[cell], "a loop at {cell}");
            let linked = |a: usize, b: usize| mesh.around(a).any(|n| n == b);
            assert!(linked(cell, receiver) || linked(receiver, cell));
            assert!(flow[receiver] > flow[cell]);
        }
        let reaching_sea: f32 = (0..heights.len())
            .filter(|&cell| heights[cell] <= 0.0)
            .map(|cell| flow[cell])
            .sum();
        assert_eq!(reaching_sea, heights.len() as f32, "no water is lost");
    }

    #[test]
    fn runoff_is_rich_in_the_tropics_and_scarce_in_deserts() {
        let at = |latitude: f32, rivers: &Rivers| {
            let latitude = latitude.to_radians();
            annual_runoff(
                [latitude.cos(), latitude.sin(), 0.0],
                0.05,
                0.0,
                1.0,
                rivers,
            )
        };
        let earth = Rivers {
            axial_tilt_rad: 0.0,
            ..EARTH
        };
        // Congo basin about 400 mm, Amazon 1000 mm, Sahara below 10 mm.
        assert!((1.0..2.5).contains(&at(0.0, &earth)), "{}", at(0.0, &earth));
        assert!(
            (0.5..1.5).contains(&at(45.0, &earth)),
            "{}",
            at(45.0, &earth)
        );
        assert!(at(28.0, &earth) < 0.1, "{}", at(28.0, &earth));
        // Thin air rains more. Heavy air rains less and its dry belt lies closer
        // to the equator.
        let under = |surface_pressure_bar: f32| Rivers {
            surface_pressure_bar,
            ..earth
        };
        assert!(at(0.0, &under(0.25)) > 1.5 * at(0.0, &earth));
        assert!(at(0.0, &under(4.0)) < 0.5 * at(0.0, &earth));
        assert!(at(20.0, &under(4.0)) < 0.1 * at(20.0, &earth));
        let desert = Rivers {
            ocean_fraction: 0.2,
            base_temp_c: 31.0,
            ..earth
        };
        assert!(
            at(0.0, &desert) < 0.2 * at(0.0, &earth),
            "{}",
            at(0.0, &desert)
        );
    }

    #[test]
    fn rivers_cut_valleys_while_land_keeps_its_shape() {
        let before = terrain(96);
        let mut after = before.clone();
        carve_on_grid(&mut after, &EARTH);

        let (mut deepest, mut sum, mut land) = (0.0_f32, 0.0, 0);
        for (old, new) in before
            .faces
            .iter()
            .flatten()
            .zip(after.faces.iter().flatten())
        {
            if *old <= 0.0 {
                assert_eq!(old, new, "the sea floor stays");
                continue;
            }
            assert!(*new > 0.0, "land at {old} went under the sea");
            deepest = deepest.min(new - old);
            sum += new - old;
            land += 1;
        }
        assert!(deepest < -0.05, "deepest cut {deepest}");
        assert!(
            (sum / land as f32).abs() < 0.06,
            "mean change {}",
            sum / land as f32
        );
    }

    #[test]
    fn height_changes_spread_smoothly_across_cube_edges() {
        let (grid, mesh) = mesh(33);
        let places = Places {
            grid: Arc::new(grid),
            points: mesh.points,
        };
        let mut finder = places.finder(REACH);
        let mut last: Option<f32> = None;
        // Along the edge between +X and +Y, then over it.
        for step in 0..=400 {
            let angle = (step as f32 / 400.0) * std::f32::consts::FRAC_PI_2;
            let (face, u, v) = direction_to_face_uv(angle.cos(), angle.sin(), 0.3);
            let shares = finder.shares(face, u, v);
            let total: f32 = shares.iter().map(|&(_, share)| share).sum();
            assert!((total - 1.0).abs() < 1.0e-4);
            assert!(
                shares.len() >= 4,
                "{} points near step {step}",
                shares.len()
            );
            let height = shares
                .iter()
                .map(|&(point, share)| share * unit_noise(3, point as u32))
                .sum::<f32>();
            if let Some(last) = last {
                assert!((height - last).abs() < 0.2, "a cliff at step {step}");
            }
            last = Some(height);
        }
    }

    #[test]
    fn valleys_do_not_depend_on_the_resolution() {
        let (mut coarse, mut fine) = (terrain(129), terrain(257));
        let (coarse_before, fine_before) = (coarse.clone(), fine.clone());
        let meshes = MeshCache::default();
        let mut pacer = Pacer::default();
        let network =
            RiverNetwork::trace_on_grid(&meshes, 65, &coarse, 0.0, &EARTH, None, &mut pacer);
        let network = pollster::block_on(network).expect("a world with rivers");
        for terrain in [&mut coarse, &mut fine] {
            pollster::block_on(network.carve(terrain, &mut Pacer::default()));
        }
        let (mut difference, mut change) = (0.0, 0.0);
        for face in 0..6 {
            for index in 0..129 * 129 {
                let twin = index / 129 * 2 * 257 + index % 129 * 2;
                let cut = coarse.faces[face][index] - coarse_before.faces[face][index];
                let twin_cut = fine.faces[face][twin] - fine_before.faces[face][twin];
                difference += (cut - twin_cut).abs();
                change += cut.abs();
            }
        }
        assert!(difference < 0.01 * change, "{difference} of {change}");
    }

    #[test]
    fn progress_only_grows_while_rivers_carve() {
        let progress = crate::task::Progress::default();
        let mut pacer = Pacer::reporting_to(progress.clone());
        let meshes = MeshCache::default();
        let mut terrain = terrain(65);
        let relief = terrain.clone();
        let work = async {
            let network =
                RiverNetwork::trace_on_grid(&meshes, 65, &relief, 0.0, &EARTH, None, &mut pacer)
                    .await
                    .expect("a world with rivers");
            network.carve(&mut terrain, &mut pacer).await;
            network.map(&mut pacer).await
        };
        let mut work = std::pin::pin!(work);
        let mut shares = vec![0.0];
        let watch = std::future::poll_fn(|context| {
            let step = work.as_mut().poll(context).map(drop);
            shares.push(progress.share());
            step
        });
        pollster::block_on(watch);
        assert!(shares.is_sorted(), "{shares:?}");
        shares.dedup();
        assert!(shares.len() > 8, "{shares:?}");
        assert_eq!(shares.last(), Some(&DRAWING));
    }

    #[test]
    fn worlds_without_running_water_keep_their_relief() {
        let before = terrain(33);
        for rivers in [
            Rivers {
                strength: 0.0,
                ..EARTH
            },
            Rivers {
                ocean_fraction: 0.0,
                ..EARTH
            },
            Rivers {
                base_temp_c: -60.0,
                ..EARTH
            },
        ] {
            let mut after = before.clone();
            carve_on_grid(&mut after, &rivers);
            for (old, new) in before
                .faces
                .iter()
                .flatten()
                .zip(after.faces.iter().flatten())
            {
                assert!((old - new).abs() < 1.0e-5, "{rivers:?}: {old} became {new}");
            }
        }
    }

    #[test]
    fn the_river_map_follows_rivers_across_faces_and_ends_at_the_sea() {
        let size = 65;
        let (grid, mesh) = mesh(size);
        let heights = heights(&mesh);
        let land: Vec<bool> = heights.iter().map(|&height| height > 0.0).collect();
        let drainage = drained(&mesh, &heights);
        let flow = accumulate(&drainage, &vec![8.0; heights.len()]);
        let carved = Carved {
            change: Vec::new(),
            receiver: drainage.receiver,
            flow,
        };
        let places = Places {
            grid: Arc::new(grid),
            points: pollster::block_on(smooth_courses(&mesh, &carved, &mut Pacer::default())),
        };
        let map = pollster::block_on(RiverMap::draw(
            &places,
            &carved,
            &vec![f32::NEG_INFINITY; land.len()],
            None,
            &land,
            &mut Pacer::default(),
        ));
        let centres = &places.points;
        let texel = |direction: [f32; 3]| {
            let (face, u, v) =
                crate::export::direction_to_face_uv(direction[0], direction[1], direction[2]);
            let place = |u: f32| ((u * 1024.0) as usize).min(1023);
            map.faces[face][place(v) * 1024 + place(u)]
        };
        let mut rivers = 0;
        for (cell, &centre) in centres.iter().enumerate() {
            let receiver = carved.receiver[cell] as usize;
            if land[cell] && land[receiver] && carved.flow[cell] >= VISIBLE_FLOW {
                let [size, near, ..] =
                    texel(wind(mix(centre, centres[receiver], 0.5), mesh.spacing));
                rivers += 1;
                assert!(size > 50 && near > 215, "cell {cell}: {size}, {near}");
            } else if mesh
                .around(cell)
                .chain([cell])
                .all(|n| !land[n] && mesh.around(n).all(|n| !land[n]))
            {
                let [_, near, ice, _] = texel(centre);
                assert!(near < 128 && ice == 0, "river in the open sea");
            }
        }
        assert!(rivers > 50, "only {rivers} river cells");
    }

    #[test]
    fn a_shore_on_the_coarse_river_map_is_smooth_across_faces() {
        // Everything on one side of a slanted great circle is a lake.
        let size = RiverMap::RESOLUTION;
        let pole = normalized([0.3, 0.8, 0.52]);
        let place = |index: usize| (index as f32 + 0.5) / size as f32;
        let map = RiverMap {
            faces: std::array::from_fn(|face| {
                let texel = |index: usize| {
                    let point =
                        cube_to_sphere(face as u32, place(index % size), place(index / size));
                    let share = LAKE_SHORE + 200.0 * dot(point, pole);
                    [0, 0, 0, (share.clamp(0.0, 1.0) * 255.0).round() as u8]
                };
                (0..size * size).map(texel).collect()
            }),
        };
        let texel = std::f32::consts::FRAC_PI_2 / size as f32;
        let east = normalized([pole[2], 0.0, -pole[0]]);
        let north = rain::cross(pole, east);
        for step in 0..5000 {
            let (sin, cos) = (step as f32 * 0.001_257).sin_cos();
            let shore: [f32; 3] = std::array::from_fn(|i| cos * east[i] + sin * north[i]);
            for (side, water) in [(0.2, 1.0), (-0.2, 0.0)] {
                let [x, y, z] = std::array::from_fn(|i| shore[i] + side * texel * pole[i]);
                let (face, u, v) = direction_to_face_uv(x, y, z);
                let cover = map.lake_at(face, u, v, 16_384);
                assert_eq!(cover, water, "step {step}, side {side}");
            }
        }
    }

    #[test]
    fn thin_rivers_have_no_gaps_on_the_coarse_map() {
        let (grid, mesh) = mesh(RESOLUTION);
        let heights = heights(&mesh);
        let land: Vec<bool> = heights.iter().map(|&height| height > 0.0).collect();
        let drainage = drained(&mesh, &heights);
        let carved = Carved {
            change: Vec::new(),
            flow: accumulate(&drainage, &vec![1.0; heights.len()]),
            receiver: drainage.receiver,
        };
        let places = Places {
            grid: Arc::new(grid),
            points: pollster::block_on(smooth_courses(&mesh, &carved, &mut Pacer::default())),
        };
        let map = pollster::block_on(RiverMap::draw(
            &places,
            &carved,
            &vec![f32::NEG_INFINITY; land.len()],
            None,
            &land,
            &mut Pacer::default(),
        ));
        let shown = VISIBLE_FLOW..GREAT_FLOW;
        let rivers = Reaches::new(&places, &carved.receiver, &carved.flow, &land, shown);
        let place = |point: [f32; 3]| point.map(f32::to_bits);
        // Rivers begin and end a little within their first and last piece.
        let (mut begins, mut ends) = (HashSet::new(), HashSet::new());
        for reach in &rivers.pieces {
            begins.insert(place(reach.from));
            ends.insert(place(reach.to));
        }
        let spacing = places.grid.spacing();
        let tips: Vec<[f32; 3]> = rivers
            .pieces
            .iter()
            .flat_map(|reach| {
                let begin = (!ends.contains(&place(reach.from))).then_some(reach.from);
                let end = (!begins.contains(&place(reach.to))).then_some(reach.to);
                begin.into_iter().chain(end)
            })
            .collect();
        let (mut dry, mut checked) = (0, 0);
        for reach in rivers.pieces.iter().step_by(101) {
            let middle = mix(reach.from, reach.to, 0.5);
            let near_tip = |tip: &[f32; 3]| squared_distance(*tip, middle) < spacing * spacing;
            if tips.iter().any(near_tip) {
                continue;
            }
            let [x, y, z] = middle;
            let (face, u, v) = direction_to_face_uv(x, y, z);
            checked += 1;
            dry += usize::from(RIVER_REACH > map.filtered(1, face, u, v) * RIVER_SPAN);
        }
        assert!(checked > 1000, "only {checked} places");
        assert!(dry * 500 < checked, "{dry} of {checked} are dry");
    }

    #[test]
    fn hollows_that_slip_between_the_points_of_the_network_are_filled() {
        let relief = terrain(65);
        let meshes = MeshCache::default();
        let mut pacer = Pacer::default();
        let network =
            RiverNetwork::trace_on_grid(&meshes, 65, &relief, 0.0, &EARTH, None, &mut pacer);
        let network = pollster::block_on(network).expect("a world with rivers");
        let resolution = 513;
        let place = |index: usize| (index % resolution, index / resolution);
        let mut ground = terrain(resolution as u32);
        // A pit in the middle of the continent, half as wide as the network's meshes.
        let in_pit = |index: usize| {
            let (x, y) = place(index);
            (254..258).contains(&x) && (254..258).contains(&y)
        };
        for (index, height) in ground.faces[0].iter_mut().enumerate() {
            if in_pit(index) {
                assert!(*height > 0.0);
                *height = -0.05;
            }
        }
        let sea = |terrain: &TectonicTerrain| {
            let heights = terrain.faces.iter().flatten();
            heights.filter(|&&height| height <= 0.0).count()
        };
        let before = sea(&ground);
        pollster::block_on(network.carve(&mut ground, &mut Pacer::default()));
        let filled = |(index, &height): (usize, &f32)| !in_pit(index) || height > 0.0;
        assert!(ground.faces[0].iter().enumerate().all(filled));
        // The sea and its bays stay.
        assert!(
            sea(&ground) > before * 98 / 100,
            "{} of {before}",
            sea(&ground)
        );
    }
}
