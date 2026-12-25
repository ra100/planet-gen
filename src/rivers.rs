//! River valleys carved by a drainage network that spans the whole planet.
//!
//! The erosion shader moves water one texel per pass and inside one cube face,
//! so it can only roughen slopes. Here every land cell drains to the sea along
//! a single path: lakes are filled to their outlet (Barnes et al. 2014) and
//! the rivers cut down by the stream power law, solved implicitly from the
//! mouths upstream (Braun & Willett 2013). That stays stable for any step, so
//! a handful of rounds shapes a continent.
//!
//! The network has a fixed resolution. Preview and export carve the same
//! valleys and only sample them more or less finely.

mod glaciers;

use glaciers::Glaciers;

use crate::cube_sphere::cube_to_sphere;
use crate::export::direction_to_face_uv;
use crate::task::Pacer;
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
}

impl Rivers {
    /// False on worlds where no valley can form.
    pub fn flow(&self) -> bool {
        (self.strength > 0.0 || self.glaciers > 0.0) && self.ocean_fraction > 0.0
    }
}

/// Cells along a cube face edge, about 20 km each on Earth.
const RESOLUTION: usize = 512;
/// Rounds of routing and cutting. Valleys capture their neighbours in between.
const ROUNDS: u32 = 6;
/// Incision per round for a cell that drains one cell of full runoff.
const INCISION: f32 = 0.5;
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

/// Runoff cells a river gathers before it shows, about 500 m³/s on Earth, and
/// those of the largest ones, near the Congo.
const VISIBLE_FLOW: f32 = 100.0;
const GREAT_FLOW: f32 = 8000.0;
/// The same for glaciers, in cells that gather a metre of ice a year.
const VISIBLE_ICE: f32 = 1.5;
const GREAT_ICE: f32 = 40.0;

const NONE: u32 = u32::MAX;

/// Cells of the cube grid. Texels on face edges exist on two or three faces;
/// they are one cell here, which is what carries rivers across the edges.
struct Grid {
    size: usize,
    /// Bends the rows of cells, so that rivers do not run straight along them.
    bend: Option<Bend>,
    /// Shift from every cell's place on the straight grid to its look-up
    /// point: `Bend::at`, kept for interpolation.
    bends: Vec<[f32; 3]>,
    /// Cell of every texel, face by face.
    cell_of: Vec<u32>,
    directions: Vec<[f32; 3]>,
    /// Up to eight cells around each cell, padded with [`NONE`].
    neighbors: Vec<[u32; 8]>,
}

impl Grid {
    fn new(size: usize) -> Self {
        let mut cell_of = vec![NONE; 6 * size * size];
        let mut directions = Vec::new();
        let mut on_edges = std::collections::HashMap::new();
        for (texel, cell) in cell_of.iter_mut().enumerate() {
            let (face, x, y) = (texel / (size * size), texel % size, texel / size % size);
            let place = |index: usize| index as f32 / (size - 1) as f32;
            let mut add = || {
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
        let mut neighbors = vec![[NONE; 8]; directions.len()];
        for (texel, &cell) in cell_of.iter().enumerate() {
            let (face, x, y) = (texel / (size * size), texel % size, texel / size % size);
            let around = &mut neighbors[cell as usize];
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
            bend: None,
            bends: Vec::new(),
            cell_of,
            directions,
            neighbors,
        }
    }

    /// The same cells along bent rows.
    fn bent(size: usize, seed: u32) -> Self {
        let mut grid = Self::new(size);
        let bend = Bend {
            seed,
            cell_width: std::f32::consts::FRAC_PI_2 / (size - 1) as f32,
        };
        grid.bends = grid
            .directions
            .iter()
            .map(|&place| bend.at(place))
            .collect();
        for direction in &mut grid.directions {
            *direction = bend.undo(*direction);
        }
        grid.bend = Some(bend);
        grid
    }

    /// Where a point of a cube face lies among the cells: face and place in
    /// cells along its axes. `u` and `v` run from 0 to 1.
    fn locate(&self, face: usize, u: f32, v: f32) -> (usize, f32, f32) {
        let last = (self.size - 1) as f32;
        if self.bends.is_empty() {
            return (face, u * last, v * last);
        }
        let mut place = cube_to_sphere(face as u32, u, v);
        for (cell, weight) in self.corners(face, u * last, v * last) {
            for (place, bend) in place.iter_mut().zip(self.bends[cell]) {
                *place += bend * weight;
            }
        }
        let (face, u, v) = direction_to_face_uv(place[0], place[1], place[2]);
        (face, u * last, v * last)
    }

    /// The point on the unit sphere that [`Grid::locate`] finds at a place on
    /// a face.
    fn direction_at(&self, face: usize, x: f32, y: f32) -> [f32; 3] {
        let last = (self.size - 1) as f32;
        let place = cube_to_sphere(face as u32, x / last, y / last);
        self.bend.as_ref().map_or(place, |bend| bend.undo(place))
    }

    fn around(&self, cell: usize) -> impl Iterator<Item = usize> + use<> {
        self.neighbors[cell]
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

    /// Mean spacing of cells over the distance between two of them.
    fn closeness(&self, a: usize, b: usize) -> f32 {
        let (a, b) = (self.directions[a], self.directions[b]);
        let squared: f32 = (0..3).map(|i| (a[i] - b[i]) * (a[i] - b[i])).sum();
        std::f32::consts::FRAC_PI_2 / (self.size - 1) as f32 / squared.sqrt().max(1.0e-9)
    }
}

/// A smooth random shift of the grid by a few cells. Water runs to one of
/// eight neighbours, which draws straight lines and square corners on level
/// ground; on a bent grid the same paths wind.
struct Bend {
    seed: u32,
    /// Radians.
    cell_width: f32,
}

impl Bend {
    /// Size of the bends and how far they shift a cell, both in cells. Steeper
    /// ones would fold the grid over itself.
    const WAVES: [(f32, f32); 2] = [(24.0, 3.6), (8.0, 0.8)];

    fn at(&self, place: [f32; 3]) -> [f32; 3] {
        let mut shift = [0.0; 3];
        for (wave, (length, reach)) in Self::WAVES.into_iter().enumerate() {
            let scaled = place.map(|x| x / (length * self.cell_width));
            for (axis, shift) in shift.iter_mut().enumerate() {
                let seed = self.seed.wrapping_add(10 + (3 * wave + axis) as u32);
                *shift += smooth_noise(seed, scaled) * reach * self.cell_width;
            }
        }
        shift
    }

    /// The point that the bend shifts to `place`.
    fn undo(&self, place: [f32; 3]) -> [f32; 3] {
        const ROUNDS: usize = 10;
        let mut point = place;
        for _ in 0..ROUNDS {
            let shift = self.at(point);
            point = normalized(std::array::from_fn(|i| place[i] - shift[i]));
        }
        point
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
    /// Next cell on the way to the sea; the sea drains to itself.
    receiver: Vec<u32>,
    /// Height of the ground, or of the lake above it.
    surface: Vec<f32>,
}

/// Floods the land from the sea upward. A cell drains to its steepest
/// neighbour that the flood reached earlier, or across a lake to its outlet.
fn route(grid: &Grid, heights: &[f32], sea_level: f32) -> Drainage {
    // Always the steepest of eight ways would draw long straight lines on an
    // even slope, and a flood that spreads evenly does so on level ground.
    const WHIM: f32 = 0.35;
    const LONGEST_DELAY: u32 = 4;
    let highest = heights.iter().copied().fold(sea_level, f32::max);
    let per_unit = (FLOOD_LEVELS - 1) as f32 / (highest - sea_level).max(1.0e-6);
    let level_of = |height: f32| ((height - sea_level).max(0.0) * per_unit) as usize;

    let mut levels: Vec<Vec<u32>> = vec![Vec::new(); FLOOD_LEVELS];
    let mut receiver = vec![NONE; heights.len()];
    let mut rank = vec![NONE; heights.len()];
    let mut order = Vec::with_capacity(heights.len());
    for (cell, &height) in heights.iter().enumerate() {
        if height <= sea_level {
            receiver[cell] = cell as u32;
            levels[0].push(cell as u32);
        }
    }
    // Height of the water surface once the cell's lake has filled.
    let mut surface: Vec<f32> = heights.iter().map(|height| height.max(sea_level)).collect();
    for level in 0..FLOOD_LEVELS {
        let mut next = 0;
        while let Some(&cell) = levels[level].get(next) {
            next += 1;
            let at = cell as usize;
            rank[at] = order.len() as u32;
            order.push(cell);
            if heights[at] > sea_level {
                let steepest = grid
                    .around(at)
                    .filter(|&n| rank[n] != NONE && surface[n] < surface[at])
                    .map(|n| {
                        let whim = 1.0 + WHIM * unit_noise(n as u32, cell);
                        let slope = (surface[at] - surface[n]) * grid.closeness(at, n);
                        (n, slope * whim)
                    })
                    .max_by(|a, b| a.1.total_cmp(&b.1));
                if let Some((lower, _)) = steepest {
                    receiver[at] = lower as u32;
                }
            }
            for neighbor in grid.around(at) {
                if receiver[neighbor] == NONE {
                    receiver[neighbor] = cell;
                    surface[neighbor] = heights[neighbor].max(surface[at]);
                    let is_lake = heights[neighbor] <= surface[at];
                    let delay = if is_lake && heights[at] > sea_level {
                        ((unit_noise(0, neighbor as u32) + 1.0) * 0.5 * LONGEST_DELAY as f32)
                            as usize
                    } else {
                        0
                    };
                    let level = level_of(surface[neighbor]).max(level) + delay;
                    levels[level.min(FLOOD_LEVELS - 1)].push(neighbor as u32);
                }
            }
        }
        levels[level] = Vec::new();
    }
    Drainage {
        order,
        receiver,
        surface,
    }
}

/// Water leaving every cell, in cells of full runoff.
fn accumulate(drainage: &Drainage, runoff: &[f32]) -> Vec<f32> {
    let mut flow = runoff.to_vec();
    for &cell in drainage.order.iter().rev() {
        let receiver = drainage.receiver[cell as usize];
        if receiver != cell {
            flow[receiver as usize] += flow[cell as usize];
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

/// Rain follows the erosion shader's belts without their regional noise.
fn climate(direction: [f32; 3], height: f32, sea_level: f32, rivers: &Rivers) -> Climate {
    let pole =
        direction[1] * rivers.axial_tilt_rad.cos() + direction[2] * rivers.axial_tilt_rad.sin();
    let latitude = pole.clamp(-1.0, 1.0).asin().abs();
    let degrees = latitude.to_degrees();
    let belt = |centre: f32, width: f32| (-(degrees - centre).powi(2) / width).exp();
    let belts =
        (200.0 * belt(0.0, 200.0) - 80.0 * belt(30.0, 60.0) + 90.0 * belt(45.0, 200.0) + 90.0
            - 60.0 * smoothstep(65.0, 85.0, degrees))
        .max(10.0);
    let supply = (0.25 + 0.75 * rivers.ocean_fraction) * (0.5 + rivers.ocean_fraction);
    let temperature =
        rivers.base_temp_c + 15.0 - thermal_drop(latitude) - 32.5 * (height - sea_level).max(0.0);
    Climate {
        latitude,
        temperature,
        rain: 7.0 * belts * supply,
    }
}

/// How much colder it is than below the sun, at an angle from it.
fn thermal_drop(angle: f32) -> f32 {
    let across = (angle / std::f32::consts::FRAC_PI_2).min(1.0);
    50.0 * (0.4 * across + 0.6 * across * across)
}

/// Annual runoff in units of 400 mm, a little over Earth's mean. What warmth
/// evaporates (Turc-Pike) never reaches a river, so deserts have few of their
/// own. Frozen ground sheds none.
fn annual_runoff(direction: [f32; 3], height: f32, sea_level: f32, rivers: &Rivers) -> f32 {
    let Climate {
        temperature, rain, ..
    } = climate(direction, height, sea_level, rivers);
    let evaporation = (50.0 * (temperature + 5.0)).max(50.0);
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
    grid: &Grid,
    heights: &[f32],
    sea_level: f32,
    rivers: &Rivers,
    pacer: &mut Pacer,
) -> Carved {
    let runoff: Vec<f32> = heights
        .iter()
        .zip(&grid.directions)
        .map(|(&height, &direction)| {
            if rivers.strength > 0.0 {
                annual_runoff(direction, height, sea_level, rivers)
            } else {
                0.0
            }
        })
        .collect();
    let mut carved: Vec<f32> = heights
        .iter()
        .enumerate()
        .map(|(cell, &height)| {
            if height <= sea_level {
                return height;
            }
            height + ROUGHNESS * unit_noise(rivers.seed, cell as u32)
        })
        .collect();
    let start = carved.clone();
    let crust = Crust::new(grid);
    let mut raised = vec![0.0; carved.len()];
    let mut streams = (Vec::new(), Vec::new());
    for _ in 0..ROUNDS {
        pacer.pause_if_due().await;
        let drainage = route(grid, &carved, sea_level);
        let flow = accumulate(&drainage, &runoff);
        for &cell in &drainage.order {
            let at = cell as usize;
            let receiver = drainage.receiver[at] as usize;
            // The receiver already has its new height, so any step is stable.
            let base = carved[receiver].max(sea_level);
            if receiver != at && carved[at] > base {
                let cut =
                    INCISION * rivers.strength * flow[at].sqrt() * grid.closeness(at, receiver);
                carved[at] = (carved[at] + cut * base) / (1.0 + cut);
            }
        }
        let removed: Vec<f32> = (0..carved.len())
            .map(|cell| start[cell] + raised[cell] - carved[cell])
            .collect();
        for (cell, rise) in crust.spread(&removed).into_iter().enumerate() {
            // The rise fades out toward the shore, which stays in place.
            let inland = smoothstep(0.0, 0.1, start[cell] - sea_level);
            let rise = REBOUND * rise * inland;
            carved[cell] += rise - raised[cell];
            raised[cell] = rise;
        }
        streams = (drainage.receiver, flow);
    }
    let (receiver, flow) = streams;
    Carved {
        change: carved
            .iter()
            .zip(&start)
            .map(|(end, start)| end - start)
            .collect(),
        receiver,
        flow,
    }
}

/// Rounds the slopes between neighbouring cells, as soil creep does. Water that
/// chooses among eight neighbours cuts combs of parallel valleys one cell apart,
/// which would show as squares.
fn rounded(grid: &Grid, change: &[f32]) -> Vec<f32> {
    (0..change.len())
        .map(|cell| {
            // Weights of 4 for the cell, 2 beside it and 1 across its corners.
            let beside = grid
                .around(cell)
                .map(|n| grid.closeness(cell, n))
                .fold(0.0, f32::max);
            let start = (2.0 * change[cell], 2.0);
            let (sum, weight) = grid.around(cell).fold(start, |(sum, weight), n| {
                let share = (grid.closeness(cell, n) / beside).powi(2);
                (sum + share * change[n], weight + share)
            });
            sum / weight
        })
        .collect()
}

/// Coarse grid on which the crust carries its load.
struct Crust {
    grid: Grid,
    /// Coarse cells around every fine cell, with their weights.
    support: Vec<[(u32, f32); 4]>,
}

impl Crust {
    fn new(fine: &Grid) -> Self {
        let grid = Grid::new(CRUST_RESOLUTION);
        let mut support = vec![[(0, 0.0); 4]; fine.directions.len()];
        for (texel, &cell) in fine.cell_of.iter().enumerate() {
            let size = fine.size;
            let (face, x, y) = (texel / (size * size), texel % size, texel / size % size);
            let place =
                |index: usize| index as f32 / (size - 1) as f32 * (CRUST_RESOLUTION - 1) as f32;
            support[cell as usize] = grid
                .corners(face, place(x), place(y))
                .map(|(cell, weight)| (cell as u32, weight));
        }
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

/// Carves river valleys into `terrain`. Worlds without liquid water keep
/// their relief.
pub async fn carve_valleys(
    terrain: &mut TectonicTerrain,
    sea_level: f32,
    rivers: &Rivers,
) -> Option<RiverMap> {
    carve_on_grid(RESOLUTION, terrain, sea_level, rivers).await
}

async fn carve_on_grid(
    size: usize,
    terrain: &mut TectonicTerrain,
    sea_level: f32,
    rivers: &Rivers,
) -> Option<RiverMap> {
    if !rivers.flow() {
        return None;
    }
    let grid = Grid::bent(size, rivers.seed);
    let heights: Vec<f32> = grid
        .directions
        .iter()
        .map(|&direction| mean_height(terrain, direction, size))
        .collect();
    let mut pacer = Pacer::default();
    pacer.pause_if_due().await;
    let carved = carve(&grid, &heights, sea_level, rivers, &mut pacer).await;
    pacer.pause_if_due().await;
    let course = Course::new(&grid, rivers.seed).follow(&grid, &carved);
    let valleys: Vec<f32> = heights
        .iter()
        .zip(&carved.change)
        .map(|(height, change)| height + change)
        .collect();
    let glaciers = Glaciers::new(&grid, &valleys, sea_level, rivers);
    pacer.pause_if_due().await;
    apply(
        &grid,
        &course,
        &rounded(&grid, &carved.change),
        glaciers.as_ref(),
        terrain,
        sea_level,
    );
    pacer.pause_if_due().await;
    let land: Vec<bool> = match &glaciers {
        Some(glaciers) => glaciers.sea.iter().map(|sea| !sea).collect(),
        None => heights.iter().map(|&height| height > sea_level).collect(),
    };
    Some(RiverMap::draw(
        &grid,
        &course,
        &carved,
        glaciers.as_ref(),
        &land,
    ))
}

/// Terrain height averaged over the area of a cell of a grid with `size`
/// cells along a face.
fn mean_height(terrain: &TectonicTerrain, direction: [f32; 3], size: usize) -> f32 {
    let resolution = terrain.resolution as usize;
    let (face, u, v) = direction_to_face_uv(direction[0], direction[1], direction[2]);
    let place = |along: f32| along * (resolution - 1) as f32;
    let reach = (resolution / size / 2) as i32;
    let read = |x: f32, y: f32| {
        let limit = (resolution - 1) as f32;
        let (x, y) = (x.clamp(0.0, limit), y.clamp(0.0, limit));
        let (left, top) = (x as usize, y as usize);
        let (right, bottom) = (
            (left + 1).min(resolution - 1),
            (top + 1).min(resolution - 1),
        );
        let row = |row: usize| {
            let row = &terrain.faces[face][row * resolution..];
            row[left] + (row[right] - row[left]) * (x - left as f32)
        };
        row(top) + (row(bottom) - row(top)) * (y - top as f32)
    };
    let mut sum = 0.0;
    for dy in -reach..=reach {
        for dx in -reach..=reach {
            sum += read(place(u) + dx as f32, place(v) + dy as f32);
        }
    }
    sum / ((2 * reach + 1) * (2 * reach + 1)) as f32
}

/// Shifts every cell's centre a little, so valleys and rivers wind instead of
/// following the grid.
struct Course {
    /// In cells along the face axes.
    offsets: Vec<[f32; 2]>,
    last: f32,
}

impl Course {
    fn new(grid: &Grid, seed: u32) -> Self {
        const WANDER: f32 = 0.45;
        let offsets = (0..grid.directions.len() as u32)
            .map(|cell| [1, 2].map(|stream| WANDER * unit_noise(seed.wrapping_add(stream), cell)))
            .collect();
        Self {
            offsets,
            last: (grid.size - 1) as f32,
        }
    }

    /// Moves the cells along rivers onto a smooth line, which rounds the
    /// corners between one neighbour and the next, and drags the banks along.
    fn follow(mut self, grid: &Grid, carved: &Carved) -> Self {
        /// Smaller streams keep their random course.
        const SMOOTH_FLOW: f32 = VISIBLE_FLOW / 8.0;
        const ROUNDS: usize = 4;
        const FARTHEST: f32 = 0.8;
        let size = grid.size;
        // Main tributary of every cell.
        let mut upstream = vec![NONE; self.offsets.len()];
        for (cell, &receiver) in carved.receiver.iter().enumerate() {
            let main = &mut upstream[receiver as usize];
            let flow = |cell: u32| carved.flow[cell as usize];
            if receiver as usize != cell && (*main == NONE || flow(*main) < flow(cell as u32)) {
                *main = cell as u32;
            }
        }
        // Cells inside a face. Those on the edges stay in place.
        let inner: Vec<usize> = (0..grid.cell_of.len())
            .filter(|texel| {
                let (x, y) = (texel % size, texel / size % size);
                x.min(y) > 0 && x.max(y) < size - 1
            })
            .collect();
        for _ in 0..ROUNDS {
            let before = self.offsets.clone();
            for &texel in &inner {
                let cell = grid.cell_of[texel] as usize;
                // Offsets of the eight cells around, with the steps to them.
                let around = [-1_i32, 0, 1].into_iter().flat_map(|down| {
                    [-1_i32, 0, 1].into_iter().filter_map(move |across| {
                        let there = texel as i32 + down * size as i32 + across;
                        (down != 0 || across != 0).then_some((there as usize, [across, down]))
                    })
                });
                let (mut sum, mut count) = ([0.0; 2], 0.0);
                let on_river = carved.flow[cell] >= SMOOTH_FLOW;
                for (there, step) in around {
                    let there = grid.cell_of[there];
                    if on_river && there != upstream[cell] && there != carved.receiver[cell] {
                        continue;
                    }
                    for axis in 0..2 {
                        // An offset points from the cell's new place back to
                        // the grid's.
                        let step = if on_river { step[axis] as f32 } else { 0.0 };
                        sum[axis] += before[there as usize][axis] - step;
                    }
                    count += 1.0;
                }
                // The ends of a river have nothing to line up with.
                if on_river && count < 2.0 {
                    continue;
                }
                self.offsets[cell] = std::array::from_fn(|axis| {
                    (0.5 * (before[cell][axis] + sum[axis] / count)).clamp(-FARTHEST, FARTHEST)
                });
            }
        }
        self
    }

    /// Share of the shift at a place on a face. It fades out toward the
    /// edges, where the axes turn.
    fn inside(&self, x: f32, y: f32) -> f32 {
        x.min(y).min(self.last - x).min(self.last - y).min(4.0) / 4.0
    }

    /// Where on the unshifted grid a place on a face lies.
    fn unshifted(&self, grid: &Grid, face: usize, x: f32, y: f32) -> (f32, f32) {
        let inside = self.inside(x, y);
        let mut shift = [0.0; 2];
        for (cell, weight) in grid.corners(face, x, y) {
            shift[0] += self.offsets[cell][0] * weight * inside;
            shift[1] += self.offsets[cell][1] * weight * inside;
        }
        (
            (x + shift[0]).clamp(0.0, self.last),
            (y + shift[1]).clamp(0.0, self.last),
        )
    }

    /// Shifted centre of every cell on the unit sphere.
    fn centres(&self, grid: &Grid) -> Vec<[f32; 3]> {
        let mut centres = grid.directions.clone();
        for (texel, &cell) in grid.cell_of.iter().enumerate() {
            let size = grid.size;
            let (face, x, y) = (texel / (size * size), texel % size, texel / size % size);
            let (x, y) = (x as f32, y as f32);
            let inside = self.inside(x, y);
            if inside > 0.0 {
                let [across, down] = self.offsets[cell as usize];
                centres[cell as usize] =
                    grid.direction_at(face, x - across * inside, y - down * inside);
            }
        }
        centres
    }
}

/// Adds the change of the grid's cells to the terrain, then the troughs, fjords
/// and lakes of the glaciers.
fn apply(
    grid: &Grid,
    course: &Course,
    change: &[f32],
    glaciers: Option<&Glaciers>,
    terrain: &mut TectonicTerrain,
    sea_level: f32,
) {
    let resolution = terrain.resolution as usize;
    let place = |index: usize| index as f32 / (resolution - 1) as f32;
    for (face, heights) in terrain.faces.iter_mut().enumerate() {
        for (index, height) in heights.iter_mut().enumerate() {
            if *height <= sea_level {
                continue;
            }
            let (face, x, y) =
                grid.locate(face, place(index % resolution), place(index / resolution));
            let (x, y) = course.unshifted(grid, face, x, y);
            let corners = grid.corners(face, x, y);
            let cut: f32 = corners
                .into_iter()
                .map(|(cell, weight)| change[cell] * weight)
                .sum();
            // Land stays land: rivers end at the sea.
            let lowest = sea_level + 1.0e-4 * (*height - sea_level).min(1.0);
            *height = (*height + cut).max(lowest);
            let Some(glaciers) = glaciers else {
                continue;
            };
            let share = |holds: &dyn Fn(usize) -> f32| -> f32 {
                corners
                    .into_iter()
                    .map(|(cell, weight)| holds(cell) * weight)
                    .sum()
            };
            *height -= share(&|cell| glaciers.cut[cell]);
            // Only a fjord lets the sea in.
            if share(&|cell| f32::from(glaciers.sea[cell])) < 0.35 {
                *height = height.max(lowest);
            }
            if let Some((surface, cover)) = glaciers.lake(corners) {
                *height += (surface - *height) * cover;
            }
        }
    }
}

/// Cube map of the rivers for the surface colour, about 10 km per texel on
/// Earth. Texel centres follow the GPU's cube maps.
#[derive(Debug, Clone)]
pub struct RiverMap {
    /// Per texel: green banks, open water and glacier ice, from 0 to 255. The
    /// fourth byte is unused.
    pub faces: [Vec<[u8; 4]>; 6],
}

impl RiverMap {
    pub const RESOLUTION: usize = 1024;

    /// Draws every river and glacier as a smooth line that widens with its
    /// flow, and the lakes that glaciers left.
    fn draw(
        grid: &Grid,
        course: &Course,
        carved: &Carved,
        glaciers: Option<&Glaciers>,
        land: &[bool],
    ) -> Self {
        let size = Self::RESOLUTION;
        let centres = course.centres(grid);
        let rivers = Reaches::new(
            grid,
            &centres,
            &carved.receiver,
            &carved.flow,
            land,
            VISIBLE_FLOW..GREAT_FLOW,
        );
        let ice = glaciers.map(|glaciers| {
            let (receiver, flow) = (&glaciers.receiver, &glaciers.flow);
            let reaches =
                Reaches::new(grid, &centres, receiver, flow, land, VISIBLE_ICE..GREAT_ICE);
            let near_lake: Vec<bool> = (0..land.len())
                .map(|cell| {
                    std::iter::once(cell)
                        .chain(grid.around(cell))
                        .any(|cell| glaciers.lakes[cell].is_finite())
                })
                .collect();
            (glaciers, reaches, near_lake)
        });
        let faces = std::array::from_fn(|face| {
            let mut texels = vec![[0; 4]; size * size];
            for (index, texel) in texels.iter_mut().enumerate() {
                let (x, y) = (index % size, index / size);
                let place = |index: usize| (index as f32 + 0.5) / size as f32;
                let (u, v) = (place(x), place(y));
                let point = || cube_to_sphere(face as u32, u, v);
                let (face, x, y) = grid.locate(face, u, v);
                let nearest = (y.round() as usize) * grid.size + x.round() as usize;
                let cell = grid.cell_of[face * grid.size * grid.size + nearest] as usize;
                let mut cover = [0.0_f32; 4];
                if rivers.near[cell] {
                    [cover[0], cover[1]] = rivers.cover(grid, cell, point());
                }
                if let Some((glaciers, ice, near_lake)) = &ice {
                    if near_lake[cell] {
                        let (x, y) = course.unshifted(grid, face, x, y);
                        if let Some((_, lake)) = glaciers.lake(grid.corners(face, x, y)) {
                            cover[1] = cover[1].max(lake);
                        }
                    }
                    if ice.near[cell] {
                        cover[2] = ice.ice_cover(grid, cell, point());
                        cover[1] *= 1.0 - cover[2];
                    }
                }
                *texel = cover.map(|cover| (cover * 255.0).round() as u8);
            }
            texels
        });
        Self { faces }
    }
}

/// A short straight piece of a river or glacier between two points on the unit sphere.
struct Reach {
    from: [f32; 3],
    to: [f32; 3],
    /// 0 for the smallest one shown, 1 for the largest.
    size: f32,
}

/// The visible rivers or glaciers, sorted by the cell they flow through.
struct Reaches {
    pieces: Vec<Reach>,
    /// Pieces of cell `c` are `starts[c]..starts[c + 1]`.
    starts: Vec<u32>,
    /// Cells that have one or touch one that does.
    near: Vec<bool>,
}

impl Reaches {
    /// Shows what flows over land at the start of the `visible` range or more.
    fn new(
        grid: &Grid,
        centres: &[[f32; 3]],
        receiver: &[u32],
        flow: &[f32],
        land: &[bool],
        visible: std::ops::Range<f32>,
    ) -> Self {
        const PIECES: usize = 4;
        let shown = |cell: usize| land[cell] && flow[cell] >= visible.start;
        let middle = |a: usize, b: usize| mix(centres[a], centres[b], 0.5);

        let mut pieces = Vec::new();
        let mut starts = vec![0; centres.len() + 1];
        let mut near = vec![false; centres.len()];
        for cell in 0..centres.len() {
            if shown(cell) {
                near[cell] = true;
                for neighbor in grid.around(cell) {
                    near[neighbor] = true;
                }
                let size = (flow[cell] / visible.start).ln() / (visible.end / visible.start).ln();
                let size = size.min(1.0);
                let next = receiver[cell] as usize;
                let mouth = if land[next] {
                    middle(cell, next)
                } else {
                    centres[next]
                };
                let mut bend = |from: [f32; 3]| {
                    // Through the cell's centre, smoothly from reach to reach.
                    let at = |t: f32| {
                        let bow = centres[cell];
                        mix(mix(from, bow, t), mix(bow, mouth, t), t)
                    };
                    for piece in 0..PIECES {
                        pieces.push(Reach {
                            from: at(piece as f32 / PIECES as f32),
                            to: at((piece + 1) as f32 / PIECES as f32),
                            size,
                        });
                    }
                };
                let mut is_source = true;
                for donor in grid.around(cell) {
                    if shown(donor) && receiver[donor] as usize == cell {
                        is_source = false;
                        bend(middle(donor, cell));
                    }
                }
                if is_source {
                    bend(centres[cell]);
                }
            }
            starts[cell + 1] = pieces.len() as u32;
        }
        Self {
            pieces,
            starts,
            near,
        }
    }

    /// Banks and water that the rivers around `cell` put on `point`.
    fn cover(&self, grid: &Grid, cell: usize, point: [f32; 3]) -> [f32; 2] {
        let cell_width = std::f32::consts::FRAC_PI_2 / (grid.size - 1) as f32;
        // Rivers narrower than a texel tint it by the share they cover.
        const TEXEL: f32 = 0.5;
        let mut cover = [0.0_f32; 2];
        for cell in std::iter::once(cell).chain(grid.around(cell)) {
            let pieces = self.starts[cell] as usize..self.starts[cell + 1] as usize;
            for reach in &self.pieces[pieces] {
                let distance = distance_to(point, reach.from, reach.to) / cell_width;
                let bank = distance / (0.28 + 0.47 * reach.size);
                let width = 0.08 + 0.42 * reach.size * reach.size;
                let water = ((width + TEXEL) * 0.5 - distance) / width.min(TEXEL);
                cover[0] = cover[0].max((0.45 + 0.55 * reach.size) * (-bank * bank).exp());
                cover[1] = cover[1].max(water.clamp(0.0, 1.0) * (width / TEXEL).min(1.0));
            }
        }
        cover
    }

    /// Ice that the glaciers around `cell` put on `point`.
    fn ice_cover(&self, grid: &Grid, cell: usize, point: [f32; 3]) -> f32 {
        let cell_width = std::f32::consts::FRAC_PI_2 / (grid.size - 1) as f32;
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

fn mix(a: [f32; 3], b: [f32; 3], t: f32) -> [f32; 3] {
    std::array::from_fn(|i| a[i] + (b[i] - a[i]) * t)
}

fn distance_to(point: [f32; 3], from: [f32; 3], to: [f32; 3]) -> f32 {
    let minus = |a: [f32; 3], b: [f32; 3]| -> [f32; 3] { std::array::from_fn(|i| a[i] - b[i]) };
    let dot = |a: [f32; 3], b: [f32; 3]| -> f32 { a.iter().zip(b).map(|(a, b)| a * b).sum() };
    let (along, away) = (minus(to, from), minus(point, from));
    let t = (dot(away, along) / dot(along, along).max(1.0e-12)).clamp(0.0, 1.0);
    let off = minus(point, mix(from, to, t));
    dot(off, off).sqrt()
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

    pub(super) const EARTH: Rivers = Rivers {
        strength: 1.0,
        glaciers: 0.0,
        seed: 42,
        base_temp_c: 15.0,
        axial_tilt_rad: 0.41,
        ocean_fraction: 0.7,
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

    fn heights(grid: &Grid) -> Vec<f32> {
        grid.directions.iter().map(|&d| continent(d)).collect()
    }

    #[test]
    fn cells_meet_across_every_cube_edge() {
        let size = 17;
        let grid = Grid::new(size);
        // Faces share their edges, and three faces share each corner.
        assert_eq!(grid.directions.len(), 6 * size * size - 12 * size + 8);
        for (cell, neighbors) in grid.neighbors.iter().enumerate() {
            for neighbor in grid.around(cell) {
                assert!(grid.around(neighbor).any(|back| back == cell));
                assert!(grid.closeness(cell, neighbor) > 0.5, "{cell} to {neighbor}");
            }
            assert!(neighbors[5] != NONE, "cell {cell} has {neighbors:?}");
        }
    }

    #[test]
    fn a_bent_grid_finds_its_own_cells() {
        let (size, straight) = (65, Grid::new(65));
        let grid = Grid::bent(size, 7);
        let mut bend = 0.0_f32;
        for (cell, &direction) in grid.directions.iter().enumerate() {
            let (face, u, v) = direction_to_face_uv(direction[0], direction[1], direction[2]);
            let (face, x, y) = grid.locate(face, u, v);
            let found = straight.direction_at(face, x, y);
            let width = std::f32::consts::FRAC_PI_2 / (size - 1) as f32;
            let miss = distance_to(found, straight.directions[cell], straight.directions[cell]);
            assert!(miss < 0.35 * width, "cell {cell} is {} off", miss / width);
            let shift = distance_to(
                direction,
                straight.directions[cell],
                straight.directions[cell],
            );
            bend = bend.max(shift / width);
        }
        assert!(bend > 2.0, "the largest shift is {bend} cells");
    }

    #[test]
    fn all_land_drains_to_the_sea_and_rivers_grow_downstream() {
        let grid = Grid::new(65);
        let heights = heights(&grid);
        let drainage = route(&grid, &heights, 0.0);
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
            assert!(grid.around(cell).any(|n| n == receiver));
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
            annual_runoff([latitude.cos(), latitude.sin(), 0.0], 0.05, 0.0, rivers)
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
        pollster::block_on(carve_on_grid(65, &mut after, 0.0, &EARTH));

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
    fn rounding_removes_combs_and_keeps_wide_valleys() {
        let grid = Grid::new(17);
        let across = |width: usize| -> Vec<f32> {
            let mut change = vec![0.0; grid.directions.len()];
            for (texel, &cell) in grid.cell_of.iter().enumerate() {
                change[cell as usize] = ((texel % 17) / width % 2) as f32;
            }
            change
        };
        // The middle of the first face, far from its edges.
        let middle = |change: &[f32]| -> Vec<f32> {
            (6..11)
                .map(|x| change[grid.cell_of[8 * 17 + x] as usize])
                .collect()
        };
        for comb in middle(&rounded(&grid, &across(1))) {
            assert!((comb - 0.5).abs() < 0.05, "a comb is left: {comb}");
        }
        let valley = middle(&rounded(&grid, &across(3)));
        let deepest = valley.iter().copied().fold(0.0, f32::max);
        assert!(deepest > 0.95, "the valley lost its depth: {deepest}");
    }

    #[test]
    fn valleys_do_not_depend_on_the_resolution() {
        let (mut coarse, mut fine) = (terrain(129), terrain(257));
        let (coarse_before, fine_before) = (coarse.clone(), fine.clone());
        pollster::block_on(carve_on_grid(65, &mut coarse, 0.0, &EARTH));
        pollster::block_on(carve_on_grid(65, &mut fine, 0.0, &EARTH));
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
        assert!(difference < 0.25 * change, "{difference} of {change}");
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
            pollster::block_on(carve_on_grid(65, &mut after, 0.0, &rivers));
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
        let grid = Grid::bent(size, 1);
        let heights = heights(&grid);
        let land: Vec<bool> = heights.iter().map(|&height| height > 0.0).collect();
        let course = Course::new(&grid, 1);
        let drainage = route(&grid, &heights, 0.0);
        let flow = accumulate(&drainage, &vec![8.0; heights.len()]);
        let carved = Carved {
            change: Vec::new(),
            receiver: drainage.receiver,
            flow,
        };
        let map = RiverMap::draw(&grid, &course, &carved, None, &land);
        let centres = course.centres(&grid);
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
                let [banks, water, ..] = texel(mix(centre, centres[receiver], 0.5));
                rivers += 1;
                assert!(banks > 100 && water > 10, "cell {cell}: {banks}, {water}");
            } else if !land[cell] && grid.around(cell).all(|n| !land[n]) {
                let [banks, water, ice, _] = texel(centre);
                assert!(
                    banks < 40 && water == 0 && ice == 0,
                    "river in the open sea"
                );
            }
        }
        assert!(rivers > 50, "only {rivers} river cells");
    }
}
