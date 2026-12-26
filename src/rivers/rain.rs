//! Where the winds of the weather simulation carry rain.
//!
//! Air takes up vapor over the sea and drifts with the prevailing wind. Over
//! land it rains out bit by bit, and faster where mountains lift it, so coasts
//! and windward slopes are wet while the land behind mountains and far from the
//! sea stays dry. The latitude belts in [`super::climate`] say how much it rains
//! in each climate zone; this says how a place compares with its zone.

use std::sync::Arc;

use super::{Finder, Grid, Mesh, Places, mean};
use crate::export::direction_to_face_uv;
use crate::task::{Pacer, for_all};
use crate::terrain_compute::TectonicTerrain;

/// Cells along a face edge of the grid the vapor drifts on, about 100 km each.
const RESOLUTION: usize = 97;
/// How far the strongest wind carries air in one step, in cells.
const STRIDE: f32 = 2.0;
/// Steps until the vapor has settled, enough to cross the widest continent.
const STEPS: u32 = 160;
/// How far a cell's vapor spreads in a step, in cells. Storms mix it about.
const MIXING: f32 = 1.25;
/// Share of its vapor that air loses in a step, two thirds in about 5000 km.
const RAIN_OUT: f32 = 0.03;
/// Vapor that plants and soil give back in a step, which is why it rains in the
/// middle of continents at all.
const RECYCLED: f32 = 0.005;
/// Share of the missing vapor that the sea gives back in a step.
const EVAPORATION: f32 = 0.35;
/// Height in kilometres over which the vapor that air can hold falls to a third.
const VAPOR_HEIGHT: f32 = 2.5;
/// Rain on a slope that wrings out all vapor of sea air in one step, on top of
/// the rain on a wet plain, which is 1.
const UPSLOPE: f32 = 4.0;
/// Brings the runoff of the EARTH preset to what its latitudes alone gave.
const EARTH_MEAN: f32 = 0.47;
const KM_PER_UNIT: f32 = 5.0;

/// Prevailing winds of the weather simulation at both solstices, whose mean
/// stands for the year.
#[derive(Debug, Clone)]
pub struct Winds {
    /// Points along a face edge.
    pub resolution: u32,
    /// Vectors along the ground, face by face and row by row. A strong wind
    /// has length 1.
    pub seasons: [Vec<[f32; 3]>; 2],
}

impl Winds {
    /// Points along a face edge that the simulation needs here.
    pub const RESOLUTION: u32 = 96;

    fn at(&self, season: usize, direction: [f32; 3]) -> [f32; 3] {
        let [x, y, z] = direction;
        let (face, u, v) = direction_to_face_uv(x, y, z);
        let size = self.resolution as usize;
        let row = |u: f32| (u * (size - 1) as f32).round() as usize;
        self.seasons[season][(face * size + row(v)) * size + row(u)]
    }
}

/// Ground of the coarse grid.
struct Ground {
    /// Mean height above the sea in kilometres.
    height: Vec<f32>,
    /// Share of the cell that is sea.
    sea: Vec<f32>,
}

impl Ground {
    fn new(grid: &Grid, relief: &TectonicTerrain, sea_level: f32) -> Self {
        /// Samples along each side of a cell.
        const SIDE: usize = 4;
        let (mut height, mut sea) = (Vec::new(), Vec::new());
        for &direction in &grid.directions {
            let [x, y, z] = direction;
            // Any two axes across the direction do.
            let first = if x.abs() < 0.7 {
                super::normalized([0.0, z, -y])
            } else {
                super::normalized([z, 0.0, -x])
            };
            let second = cross(direction, first);
            let (mut above, mut water) = (0.0, 0.0);
            for sample in 0..SIDE * SIDE {
                let offset =
                    |step: usize| ((step as f32 + 0.5) / SIDE as f32 - 0.5) * grid.spacing();
                let (a, b) = (offset(sample % SIDE), offset(sample / SIDE));
                let place = std::array::from_fn(|i| direction[i] + first[i] * a + second[i] * b);
                let level = relief.height_at(super::normalized(place)) - sea_level;
                above += level.max(0.0);
                water += f32::from(level <= 0.0);
            }
            let share = 1.0 / (SIDE * SIDE) as f32;
            height.push(above * share * KM_PER_UNIT);
            sea.push(water * share);
        }
        Self { height, sea }
    }
}

/// Rain at every point of the mesh, relative to what its latitude would get on
/// average on Earth.
pub async fn wetness(
    mesh: &Mesh,
    relief: &TectonicTerrain,
    sea_level: f32,
    winds: &Winds,
    pacer: &mut Pacer,
) -> Vec<f32> {
    let grid = Grid::new(RESOLUTION);
    let ground = Ground::new(&grid, relief, sea_level);
    let places = Places {
        points: grid.directions.clone(),
        grid: Arc::new(grid),
    };
    let mut rain = vec![0.0; places.points.len()];
    for season in 0..winds.seasons.len() {
        pacer.pause_if_due().await;
        let year_share = 1.0 / winds.seasons.len() as f32;
        let settled = drift(&places, &ground, winds, season, pacer).await;
        for (rain, settled) in rain.iter_mut().zip(settled) {
            *rain += settled * year_share / EARTH_MEAN;
        }
    }
    let parts = mesh.points.chunks(1 << 12).collect();
    let parts = for_all(parts, pacer, |points| {
        let mut finder = places.finder(super::REACH);
        let rain = |&point| mean(shares_at(&mut finder, point), |cell| rain[cell]);
        points.iter().map(rain).collect::<Vec<f32>>()
    });
    parts.await.concat()
}

/// Lets vapor drift with one season's winds until it settles, and returns the
/// rain in every cell.
async fn drift(
    places: &Places,
    ground: &Ground,
    winds: &Winds,
    season: usize,
    pacer: &mut Pacer,
) -> Vec<f32> {
    // Where the air of each cell was a step earlier. Cell `c` draws on
    // `sources[starts[c]..starts[c + 1]]`.
    let mut finder = places.finder(MIXING);
    let mut sources: Vec<(u32, f32)> = Vec::new();
    let mut starts = vec![0];
    for &point in &places.points {
        let wind = winds.at(season, point);
        let step = STRIDE * places.grid.spacing();
        let origin = super::normalized(std::array::from_fn(|i| point[i] - wind[i] * step));
        let shares = shares_at(&mut finder, origin);
        sources.extend(shares.iter().map(|&(cell, share)| (cell as u32, share)));
        starts.push(sources.len());
    }
    let incoming = |vapor: &[f32], cell: usize| -> f32 {
        sources[starts[cell]..starts[cell + 1]]
            .iter()
            .map(|&(source, share)| vapor[source as usize] * share)
            .sum()
    };
    // Air that has to climb drops what it cannot hold up there.
    let holds: Vec<f32> = ground
        .height
        .iter()
        .map(|height| (-height / VAPOR_HEIGHT).exp())
        .collect();
    let mut vapor = ground.sea.clone();
    for _ in 0..STEPS {
        pacer.pause_if_due().await;
        vapor = (0..vapor.len())
            .map(|cell| {
                let kept = incoming(&vapor, cell).min(holds[cell]) * (1.0 - RAIN_OUT);
                let sea = ground.sea[cell];
                kept + sea * EVAPORATION * (1.0 - kept) + (1.0 - sea) * RECYCLED
            })
            .collect();
    }
    (0..vapor.len())
        .map(|cell| {
            let arriving = incoming(&vapor, cell);
            let kept = arriving.min(holds[cell]);
            kept + UPSLOPE * (arriving - kept)
        })
        .collect()
}

fn shares_at<'a>(finder: &'a mut Finder<'_>, direction: [f32; 3]) -> &'a [(usize, f32)] {
    let [x, y, z] = direction;
    let (face, u, v) = direction_to_face_uv(x, y, z);
    finder.shares(face, u, v)
}

pub(super) fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

#[cfg(test)]
mod tests {
    use super::super::tests::{heights, mesh};
    use super::*;
    use crate::cube_sphere::cube_to_sphere;

    /// Wind from the west everywhere, calm at the poles.
    fn westerlies() -> Winds {
        let resolution = 33;
        let place = |index: u32| index as f32 / (resolution - 1) as f32;
        let season: Vec<[f32; 3]> = (0..6)
            .flat_map(|face| (0..resolution * resolution).map(move |index| (face, index)))
            .map(|(face, index)| {
                let [x, _, z] =
                    cube_to_sphere(face, place(index % resolution), place(index / resolution));
                [z, 0.0, -x]
            })
            .collect();
        Winds {
            resolution,
            seasons: [season.clone(), season],
        }
    }

    /// Terrain whose height depends on the degrees east of +Z and the latitude.
    fn terrain(height: impl Fn(f32, f32) -> f32) -> TectonicTerrain {
        let resolution = 257;
        let place = |index: u32| index as f32 / (resolution - 1) as f32;
        let faces = std::array::from_fn(|face| {
            (0..resolution * resolution)
                .map(|index| {
                    let (u, v) = (place(index % resolution), place(index / resolution));
                    let [x, y, z] = cube_to_sphere(face as u32, u, v);
                    height(x.atan2(z).to_degrees(), y.asin().to_degrees())
                })
                .collect()
        });
        TectonicTerrain { faces, resolution }
    }

    /// Wetness along the equator, at these degrees east.
    fn along_equator(relief: &TectonicTerrain, degrees: &[f32]) -> Vec<f32> {
        let (_, mesh) = mesh(65);
        let winds = westerlies();
        let wet = pollster::block_on(wetness(&mesh, relief, 0.0, &winds, &mut Pacer::default()));
        degrees
            .iter()
            .map(|degrees| {
                let east = degrees.to_radians();
                let place = [east.sin(), 0.0, east.cos()];
                let near = |point: usize| super::super::squared_distance(mesh.points[point], place);
                let nearest = (0..mesh.points.len()).min_by(|&a, &b| near(a).total_cmp(&near(b)));
                wet[nearest.expect("a mesh has points")]
            })
            .collect()
    }

    /// A continent from 40 degrees west to 40 degrees east, 200 m high.
    fn plain(east: f32, north: f32) -> f32 {
        if east.abs() < 40.0 && north.abs() < 40.0 {
            0.04
        } else {
            -0.5
        }
    }

    #[test]
    fn rain_fades_with_the_distance_from_the_windward_coast() {
        let wet = along_equator(&terrain(plain), &[-37.0, -15.0, 10.0, 37.0]);
        assert!(wet.windows(2).all(|pair| pair[0] > pair[1]), "{wet:?}");
        assert!(wet[0] > 2.0 * wet[3], "{wet:?}");
        assert!(wet[3] > 0.2, "plants recycle some rain: {wet:?}");
    }

    #[test]
    fn mountains_are_wet_before_the_wind_and_dry_behind_it() {
        // A range 3 km high that starts 20 degrees west.
        let range = |east: f32, north: f32| {
            let ridge = (1.0 - ((east + 16.0) / 4.0).powi(2)).max(0.0);
            plain(east, north)
                + if plain(east, north) > 0.0 {
                    0.6 * ridge
                } else {
                    0.0
                }
        };
        let places = [-19.0, -5.0];
        let flat = along_equator(&terrain(plain), &places);
        let mountains = along_equator(&terrain(range), &places);
        assert!(mountains[0] > 1.3 * flat[0], "{mountains:?} {flat:?}");
        assert!(mountains[1] < 0.75 * flat[1], "{mountains:?} {flat:?}");
    }

    #[test]
    fn vapor_settles_without_growing() {
        let (_, mesh) = mesh(33);
        let relief = super::super::tests::terrain(129);
        let winds = westerlies();
        let wet = pollster::block_on(wetness(&mesh, &relief, 0.0, &winds, &mut Pacer::default()));
        let land = heights(&mesh);
        for (wet, height) in wet.iter().zip(land) {
            assert!((0.1..8.0).contains(wet), "{wet} at {height}");
        }
    }
}
