//! Hollows below sea level that no sea reaches.
//!
//! The terrain has hundreds of them, and drawn as sea they would swallow
//! whole rivers. Water that gathers there rises to the lowest point of the
//! rim, spills over and cuts its way down to the sea. Only where more
//! evaporates than arrives does a river end inland, in a lake of the size that
//! its water can feed.

use std::cmp::Ordering;
use std::collections::{BinaryHeap, HashMap, HashSet};

use super::{Drainage, Mesh, Rivers, annual_runoff, climate, evaporation, for_cells};
use crate::task::Pacer;

/// Share of the planet that a water body covers to count as a sea of its own,
/// the size of the Mediterranean on Earth. Smaller ones rise and spill over.
const SMALLEST_SEA: f32 = 0.005;
/// Cells of the smallest lakes. Rivers have filled smaller hollows with silt.
const SMALLEST_LAKE: usize = 8;
/// How far the silt in the hollows stands above the sea: 50 m. Beaches and the
/// finest relief stay below that.
pub(super) const FLOOR: f32 = 0.01;
/// Least that a lake loses in a year, in units of [`super::annual_runoff`].
const LEAST_LOSS: f32 = 0.1;
/// Runoff per cell of a lake below which it stays empty: frozen or bare ground.
const DRIEST: f32 = 0.02;
/// Share of a lake's height above the silt that its outlet has cut down since
/// the rivers took their courses.
const DRAINED: f32 = 0.5;

/// A hollow with a lake in it.
struct Hollow {
    cells: Vec<usize>,
    /// What each cell of the lake loses to the air, in units of
    /// [`super::annual_runoff`].
    loss: f32,
    /// Without an outlet it would draw in more water than it can lose, from a
    /// river that passes by.
    brims: bool,
}

/// The hollows below sea level, and the lakes in them.
pub(super) struct Inland {
    /// The land with the hollows filled up to just above the sea.
    pub heights: Vec<f32>,
    /// Cells of the hollows.
    pub filled: Vec<bool>,
    /// Where water stops: the sea and the lakes without an outlet.
    pub ends: Vec<bool>,
    /// Runoff of every cell, negative in lakes that spill over.
    pub runoff: Vec<f32>,
    /// The hollows large enough for a lake.
    hollows: Vec<Hollow>,
    /// Those whose lakes spill over.
    open: Vec<usize>,
    /// The others, with the lake that their water can feed.
    closed: Vec<(usize, Vec<usize>)>,
    /// Bottom of the hollows before they were filled, see [`smooth_bottom`].
    bottom: Vec<f32>,
    sea_level: f32,
}

impl Inland {
    pub async fn new(
        mesh: &Mesh,
        heights: &[f32],
        sea_level: f32,
        wetness: &[f32],
        rivers: &Rivers,
        pacer: &mut Pacer,
    ) -> Self {
        let mut filled = vec![false; heights.len()];
        let mut raised = heights.to_vec();
        let mut hollows = basins(mesh, |cell| heights[cell] <= sea_level);
        // Without running water nothing fills the hollows.
        if rivers.strength > 0.0 {
            let largest = hollows.iter().map(Vec::len).max().unwrap_or(0);
            let sea = largest.min((SMALLEST_SEA * heights.len() as f32) as usize);
            hollows.retain(|hollow| hollow.len() < sea);
        } else {
            hollows.clear();
        }
        for &cell in hollows.iter().flatten() {
            filled[cell] = true;
            raised[cell] = sea_level + FLOOR;
        }
        let loss_at = |cell: usize| {
            let here = climate(
                mesh.points[cell],
                raised[cell],
                sea_level,
                wetness[cell],
                rivers,
            );
            ((evaporation(here.temperature) - here.rain) / 400.0).max(LEAST_LOSS)
        };
        let hollows: Vec<Hollow> = hollows
            .into_iter()
            .filter(|cells| cells.len() >= SMALLEST_LAKE)
            .map(|cells| Hollow {
                loss: cells.iter().map(|&cell| loss_at(cell)).sum::<f32>() / cells.len() as f32,
                cells,
                brims: false,
            })
            .collect();
        let runoff = |cell: usize| {
            // Without rivers nothing runs off.
            if rivers.strength <= 0.0 {
                return 0.0;
            }
            annual_runoff(
                mesh.points[cell],
                raised[cell],
                sea_level,
                wetness[cell],
                rivers,
            )
        };
        let mut runoff = for_cells(mesh, pacer, runoff).await;
        for hollow in &hollows {
            for &cell in &hollow.cells {
                // What the lake loses is missing further down.
                runoff[cell] = -hollow.loss;
            }
        }
        let bottom = smooth_bottom(mesh, heights, &hollows);
        Self {
            ends: raised.iter().map(|&height| height <= sea_level).collect(),
            runoff,
            heights: raised,
            filled,
            open: (0..hollows.len()).collect(),
            hollows,
            closed: Vec::new(),
            bottom,
            sea_level,
        }
    }

    /// Tells the lakes that spill over from those that dry up before, by the
    /// water that runs over the land. Returns whether any changed, which sends
    /// water another way.
    pub fn settle(&mut self, mesh: &Mesh, drainage: &Drainage, flow: &[f32]) -> bool {
        let mut changed = false;
        let (hollows, ends, runoff) = (&mut self.hollows, &mut self.ends, &mut self.runoff);
        let open = &mut self.open;
        self.closed.retain(|(index, lake)| {
            let hollow = &mut hollows[*index];
            let arriving: f32 = lake.iter().map(|&cell| flow[cell]).sum();
            hollow.brims = arriving > hollow.loss * hollow.cells.len() as f32;
            if hollow.brims {
                for &cell in &hollow.cells {
                    ends[cell] = false;
                    runoff[cell] = -hollow.loss;
                }
                open.push(*index);
                changed = true;
            }
            !hollow.brims
        });
        // Where the water of every cell leaves its lake, or itself on a slope.
        let mut exit: Vec<usize> = (0..mesh.len()).collect();
        for &cell in &drainage.order {
            let (cell, next) = (cell as usize, drainage.receiver[cell as usize] as usize);
            if next != cell && drainage.surface[next] >= drainage.surface[cell] {
                exit[cell] = exit[next];
            }
        }
        // Hollows that fill up to the same rim share one lake.
        let mut lost: HashMap<usize, f32> = HashMap::new();
        for hollow in self.open.iter().map(|&index| &self.hollows[index]) {
            for &cell in &hollow.cells {
                *lost.entry(exit[cell]).or_default() += hollow.loss;
            }
        }
        self.open.retain(|&index| {
            let hollow = &self.hollows[index];
            let mut exits: Vec<usize> = hollow.cells.iter().map(|&cell| exit[cell]).collect();
            exits.sort_unstable();
            exits.dedup();
            let sum = |of: &dyn Fn(usize) -> f32| exits.iter().map(|&exit| of(exit)).sum::<f32>();
            // Water left over leaves through the outlet.
            let left = sum(&|exit| flow[exit]);
            if hollow.brims || left > 0.0 {
                return true;
            }
            let share = 1.0 + left / sum(&|exit| lost[&exit]);
            let size = (share * hollow.cells.len() as f32) as usize;
            let lake = deepest_part(mesh, &self.bottom, &hollow.cells, size.max(1));
            for &cell in &hollow.cells {
                self.runoff[cell] = 0.0;
            }
            for &cell in &lake {
                self.ends[cell] = true;
            }
            self.closed.push((index, lake));
            changed = true;
            false
        });
        changed
    }

    /// Fits the lakes without an outlet to the water that arrives, which changes
    /// as the rivers cut.
    pub fn fit(&mut self, mesh: &Mesh, flow: &[f32]) {
        for (index, lake) in &mut self.closed {
            let hollow = &self.hollows[*index];
            let arriving: f32 = lake.iter().map(|&cell| flow[cell]).sum();
            let size = ((arriving / hollow.loss) as usize).clamp(1, hollow.cells.len());
            if size == lake.len() {
                continue;
            }
            for &cell in lake.iter() {
                self.ends[cell] = false;
            }
            *lake = deepest_part(mesh, &self.bottom, &hollow.cells, size);
            for &cell in lake.iter() {
                self.ends[cell] = true;
            }
        }
    }

    /// Water surface of the lakes once the rivers have cut the outlets down, and
    /// minus infinity elsewhere. `surface` is that of all hollows filled to the rim.
    pub fn lakes(&self, mesh: &Mesh, heights: &[f32], surface: &[f32]) -> Vec<f32> {
        /// Water shallower than this (20 m) is a marsh, or silts up.
        const SHALLOW: f32 = 0.004;
        let mut lakes = vec![f32::NEG_INFINITY; heights.len()];
        for (index, lake) in &self.closed {
            let hollow = &self.hollows[*index];
            let feeds = lake.len() as f32 * hollow.loss / hollow.cells.len() as f32;
            if lake.len() >= SMALLEST_LAKE && feeds > DRIEST {
                for &cell in lake {
                    lakes[cell] = heights[cell];
                }
            }
        }
        for hollow in self.open.iter().map(|&index| &self.hollows[index].cells) {
            let rim = hollow
                .iter()
                .fold(f32::NEG_INFINITY, |rim, &cell| rim.max(surface[cell]));
            let floor = self.sea_level + FLOOR;
            let level = floor + (1.0 - DRAINED) * (rim - floor).max(0.0);
            let mut shore = hollow.clone();
            for &cell in hollow {
                lakes[cell] = level;
            }
            while let Some(cell) = shore.pop() {
                for neighbor in mesh.around(cell) {
                    if !lakes[neighbor].is_finite()
                        && !self.ends[neighbor]
                        && level - heights[neighbor] > SHALLOW
                        && surface[neighbor] > heights[neighbor]
                    {
                        lakes[neighbor] = level;
                        shore.push(neighbor);
                    }
                }
            }
        }
        lakes
    }
}

/// Height of the bottom of the hollows without single pits, and infinity
/// elsewhere.
fn smooth_bottom(mesh: &Mesh, heights: &[f32], hollows: &[Hollow]) -> Vec<f32> {
    const SMOOTHING: usize = 3;
    let cells = || hollows.iter().flat_map(|hollow| &hollow.cells).copied();
    let mut smooth = heights.to_vec();
    for _ in 0..SMOOTHING {
        let around: Vec<f32> = cells()
            .map(|cell| {
                let (sum, count) = mesh
                    .around(cell)
                    .fold((smooth[cell], 1.0), |(sum, count), n| {
                        (sum + smooth[n], count + 1.0)
                    });
                sum / count
            })
            .collect();
        for (cell, height) in cells().zip(around) {
            smooth[cell] = height;
        }
    }
    let mut bottom = vec![f32::INFINITY; heights.len()];
    for cell in cells() {
        bottom[cell] = smooth[cell];
    }
    bottom
}

/// A lake of `size` cells around the deepest place of a hollow, which fills low
/// ground first.
fn deepest_part(mesh: &Mesh, bottom: &[f32], hollow: &[usize], size: usize) -> Vec<usize> {
    /// Places come out of the heap deepest first.
    #[derive(PartialEq)]
    struct Place(f32, usize);
    impl Eq for Place {}
    impl PartialOrd for Place {
        fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
            Some(self.cmp(other))
        }
    }
    impl Ord for Place {
        fn cmp(&self, other: &Self) -> Ordering {
            other.0.total_cmp(&self.0).then(other.1.cmp(&self.1))
        }
    }
    let place = |cell: usize| Place(bottom[cell], cell);
    let mut shore = BinaryHeap::from_iter(hollow.iter().map(|&cell| place(cell)).max());
    let mut seen: HashSet<usize> = shore.iter().map(|place| place.1).collect();
    let mut lake = Vec::new();
    while lake.len() < size
        && let Some(Place(_, cell)) = shore.pop()
    {
        lake.push(cell);
        shore.extend(
            mesh.around(cell)
                .filter(|&n| bottom[n].is_finite() && seen.insert(n))
                .map(place),
        );
    }
    lake
}

/// Groups of neighbouring cells that are all `inside`.
pub(super) fn basins(mesh: &Mesh, inside: impl Fn(usize) -> bool) -> Vec<Vec<usize>> {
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

#[cfg(test)]
mod tests {
    use super::super::tests::{EARTH, mesh};
    use super::super::{Carved, carve};
    use super::*;
    use crate::rivers::route;
    use crate::task::Pacer;

    /// Half a planet of land around +X that rises inland, with a hollow of 14°
    /// at its centre and one of a few cells beside it.
    fn hollow_land(mesh: &Mesh) -> Vec<f32> {
        let small = super::super::normalized([1.0, 1.0, 0.0]);
        mesh.points
            .iter()
            .map(|&point| {
                let [x, ..] = point;
                let beside = super::super::dot(point, small);
                if x > 0.9925 || beside > 0.9995 {
                    -0.1
                } else {
                    0.3 * x
                }
            })
            .collect()
    }

    fn silted(mesh: &Mesh, heights: &[f32], wetness: &[f32], rivers: &Rivers) -> Inland {
        let mut pacer = Pacer::default();
        pollster::block_on(Inland::new(mesh, heights, 0.0, wetness, rivers, &mut pacer))
    }

    fn carved(mesh: &Mesh, heights: &[f32], wetness: f32) -> (Inland, Carved, Vec<f32>) {
        let wetness = vec![wetness; heights.len()];
        let mut inland = silted(mesh, heights, &wetness, &EARTH);
        let mut pacer = Pacer::default();
        let carved = pollster::block_on(carve(mesh, &mut inland, 0.0, &EARTH, &mut pacer));
        let valleys: Vec<f32> = inland
            .heights
            .iter()
            .zip(&carved.change)
            .map(|(height, change)| height + change)
            .collect();
        let drainage = route(mesh, &valleys, 0.0, &inland.ends, &mut pacer);
        let surface = pollster::block_on(drainage).surface;
        let lakes = inland.lakes(mesh, &valleys, &surface);
        (inland, carved, lakes)
    }

    #[test]
    fn a_river_runs_through_its_lake_to_the_sea() {
        let (_, mesh) = mesh(65);
        let heights = hollow_land(&mesh);
        let (inland, carved, lakes) = carved(&mesh, &heights, 1.5);
        assert!(inland.closed.is_empty() && inland.open.len() == 1);
        for start in 0..mesh.len() {
            let mut cell = start;
            while carved.receiver[cell] as usize != cell {
                cell = carved.receiver[cell] as usize;
            }
            assert!(
                inland.heights[cell] <= 0.0,
                "{start} ends on land at {cell}"
            );
        }
        let largest = &basins(&mesh, |cell| lakes[cell].is_finite());
        assert_eq!(largest.len(), 1, "one lake");
        for cell in &inland.hollows[0].cells {
            assert!(lakes[*cell] >= FLOOR, "the hollow is under water");
        }
    }

    #[test]
    fn a_dry_hollow_keeps_a_lake_that_its_water_can_feed() {
        let (_, mesh) = mesh(65);
        let heights = hollow_land(&mesh);
        let (inland, carved, lakes) = carved(&mesh, &heights, 0.5);
        assert!(inland.open.is_empty() && inland.closed.len() == 1);
        let (index, lake) = &inland.closed[0];
        let hollow = &inland.hollows[*index];
        assert!(lake.len() < hollow.cells.len());
        assert!(lake.iter().all(|&cell| lakes[cell].is_finite()));
        let arriving: f32 = lake.iter().map(|&cell| carved.flow[cell]).sum();
        let lost = lake.len() as f32 * hollow.loss;
        assert!(
            (0.3..3.0).contains(&(arriving / lost)),
            "{arriving} of {lost}"
        );
    }

    #[test]
    fn small_hollows_silt_up_and_seas_stay() {
        let (_, mesh) = mesh(65);
        let heights = hollow_land(&mesh);
        let wetness = vec![1.0; heights.len()];
        let inland = silted(&mesh, &heights, &wetness, &EARTH);
        assert_eq!(inland.hollows.len(), 1, "a few cells make no lake");
        for (cell, &height) in heights.iter().enumerate() {
            if mesh.points[cell][0] > 0.2 {
                assert!(inland.heights[cell] > 0.0);
            } else {
                assert_eq!(inland.heights[cell], height);
            }
        }
        let still = Rivers {
            strength: 0.0,
            ..EARTH
        };
        let inland = silted(&mesh, &heights, &wetness, &still);
        assert_eq!(inland.heights, heights, "no river brings silt");
    }
}
