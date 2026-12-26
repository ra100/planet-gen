//! The points that water runs between, scattered evenly over the planet.
//!
//! On a square grid water has eight ways to go, so rivers follow its rows and
//! diagonals. Here every cell of the grid holds one point at a random place.
//! The points drift apart until they are evenly spaced (one round of Lloyd's
//! method), and those whose Voronoi cells touch are neighbours. That leaves no
//! direction that water prefers.

use std::sync::{Arc, Mutex};

use super::{Grid, NONE, TRACED, dot, minus, normalized, squared_distance, unit_noise};
use crate::task::{Pacer, for_all};

/// Scattered points and which of them are neighbours. Point `i` belongs to
/// cell `i` of the [`Grid`], which only serves to find it.
pub(super) struct Mesh {
    /// On the unit sphere.
    pub points: Vec<[f32; 3]>,
    /// Neighbours of point `i` are `links[starts[i]..starts[i + 1]]`.
    starts: Vec<u32>,
    links: Vec<u32>,
    /// Mean spacing of points over the length of each link.
    closeness: Vec<f32>,
    /// Mean distance between grid cells, in radians.
    pub spacing: f32,
}

/// The points of the last planet. They depend on its seed alone, so a change to
/// anything else only sends water over them again. Clones share the points.
#[derive(Clone, Default)]
pub struct MeshCache(Arc<Mutex<Option<Scattered>>>);

#[derive(Clone)]
struct Scattered {
    size: usize,
    seed: u32,
    grid: Arc<Grid>,
    mesh: Arc<Mesh>,
}

impl MeshCache {
    /// The points for `seed` on a grid with `size` cells along a face edge.
    pub(super) async fn scattered(
        &self,
        size: usize,
        seed: u32,
        pacer: &mut Pacer,
    ) -> (Arc<Grid>, Arc<Mesh>) {
        let kept = self.slot().clone();
        if let Some(kept) = kept.filter(|kept| kept.size == size && kept.seed == seed) {
            return (kept.grid, kept.mesh);
        }
        let grid = Arc::new(Grid::new(size));
        pacer.pause_if_due().await;
        let mesh = Arc::new(Mesh::scatter(&grid, seed, pacer).await);
        *self.slot() = Some(Scattered {
            size,
            seed,
            grid: Arc::clone(&grid),
            mesh: Arc::clone(&mesh),
        });
        (grid, mesh)
    }

    fn slot(&self) -> std::sync::MutexGuard<'_, Option<Scattered>> {
        self.0.lock().expect("copying the points does not panic")
    }
}

impl Mesh {
    pub async fn scatter(grid: &Grid, seed: u32, pacer: &mut Pacer) -> Self {
        /// Farthest a point starts from its cell's centre, in cells.
        const SCATTER: f32 = 0.6;
        let spacing = grid.spacing();
        let scattered: Vec<[f32; 3]> = (0..grid.directions.len())
            .map(|cell| {
                let shift = std::array::from_fn::<f32, 3, _>(|axis| {
                    SCATTER * spacing * unit_noise(seed.wrapping_add(20 + axis as u32), cell as u32)
                });
                normalized(std::array::from_fn(|i| grid.directions[cell][i] + shift[i]))
            })
            .collect();
        let points = trace_all(grid, &scattered, pacer, |outline, point, points| {
            points.push(outline.centroid(point));
        })
        .await
        .concat();

        // This was the first half of the way to flowing rivers.
        pacer.reached(0.5 * TRACED.start);
        // The links of every point, and how many there are.
        let traced = trace_all(grid, &points, pacer, |outline, _, links| {
            let first = links.len();
            links.push(0);
            links.extend(outline.neighbors());
            links[first] = (links.len() - first - 1) as u32;
        })
        .await;
        let mut starts = vec![0];
        let mut links = Vec::with_capacity(6 * points.len());
        for part in &traced {
            let mut rest = part.as_slice();
            while let Some((&count, after)) = rest.split_first() {
                let (own, after) = after.split_at(count as usize);
                links.extend_from_slice(own);
                starts.push(links.len() as u32);
                rest = after;
            }
        }
        let mut mesh = Self {
            points,
            starts,
            links,
            closeness: Vec::new(),
            spacing,
        };
        pacer.pause_if_due().await;
        mesh.closeness = (0..mesh.len())
            .flat_map(|point| mesh.around(point).map(move |n| (point, n)))
            .map(|(point, n)| mesh.closeness(point, n))
            .collect();
        mesh
    }

    pub fn len(&self) -> usize {
        self.points.len()
    }

    pub fn around(&self, point: usize) -> impl Iterator<Item = usize> + '_ {
        let links = self.starts[point] as usize..self.starts[point + 1] as usize;
        self.links[links].iter().map(|&link| link as usize)
    }

    /// The neighbours of a point and how close they are, see [`Mesh::closeness`].
    pub fn links(&self, point: usize) -> impl Iterator<Item = (usize, f32)> + '_ {
        let links = self.starts[point] as usize..self.starts[point + 1] as usize;
        let closeness = self.closeness[links.clone()].iter().copied();
        self.links[links]
            .iter()
            .map(|&link| link as usize)
            .zip(closeness)
    }

    /// Mean spacing of points over the distance between two of them.
    pub fn closeness(&self, a: usize, b: usize) -> f32 {
        let distance = squared_distance(self.points[a], self.points[b]).sqrt();
        self.spacing / distance.max(1.0e-9)
    }
}

/// Traces the Voronoi cell of every point. `collect` gets each with its point
/// and adds to the results, which come back in order, split into parts.
async fn trace_all<T: Send>(
    grid: &Grid,
    points: &[[f32; 3]],
    pacer: &mut Pacer,
    collect: impl Fn(&Outline, [f32; 3], &mut Vec<T>) + Sync,
) -> Vec<Vec<T>> {
    const PART: usize = 2048;
    let trace = |first: usize| {
        let mut outline = Outline::default();
        let mut results = Vec::with_capacity(PART);
        for cell in first..(first + PART).min(points.len()) {
            outline.trace(grid, points, cell);
            collect(&outline, points[cell], &mut results);
        }
        results
    };
    let firsts = (0..points.len()).step_by(PART).collect();
    for_all(firsts, pacer, trace).await
}

/// A corner of a Voronoi cell on the plane that touches the sphere at its
/// point, and the neighbour across the edge that starts there.
type Corner = ([f32; 2], u32);

/// The Voronoi cell of one point: what remains of a square after every point
/// nearby has cut off the half that is closer to it.
#[derive(Default)]
struct Outline {
    corners: Vec<Corner>,
    cut: Vec<Corner>,
    block: Vec<u32>,
    /// Directions along the plane.
    axes: [[f32; 3]; 2],
}

impl Outline {
    fn trace(&mut self, grid: &Grid, points: &[[f32; 3]], cell: usize) {
        let point = points[cell];
        self.axes = tangents(point);
        let far = 3.0 * grid.spacing();
        self.corners.clear();
        self.corners
            .extend([[-far, -far], [far, -far], [far, far], [-far, far]].map(|at| (at, NONE)));
        grid.block(cell, &mut self.block);
        // Near ones first: they leave little that others could cut off.
        self.block.sort_unstable_by(|&a, &b| {
            let distance = |other: u32| squared_distance(point, points[other as usize]);
            distance(a).total_cmp(&distance(b))
        });
        for &other in &self.block {
            if other as usize == cell {
                continue;
            }
            // Great circles are straight lines on this plane, among them the
            // one halfway to the other point.
            let away = minus(points[other as usize], point);
            let farthest = self
                .corners
                .iter()
                .map(|&([x, y], _)| x * x + y * y)
                .fold(0.0, f32::max);
            if dot(away, away) > 4.0 * farthest {
                break;
            }
            let normal = self.axes.map(|axis| dot(axis, away));
            let halfway = 0.5 * dot(away, away);
            let beyond = |at: [f32; 2]| normal[0] * at[0] + normal[1] * at[1] - halfway;
            if self.corners.iter().all(|&(at, _)| beyond(at) <= 0.0) {
                continue;
            }
            self.cut.clear();
            for (index, &(from, neighbor)) in self.corners.iter().enumerate() {
                let (to, _) = self.corners[(index + 1) % self.corners.len()];
                let (out, next_out) = (beyond(from), beyond(to));
                let crossing = || {
                    let t = out / (out - next_out);
                    std::array::from_fn(|i| from[i] + (to[i] - from[i]) * t)
                };
                if out <= 0.0 {
                    self.cut.push((from, neighbor));
                    if next_out > 0.0 {
                        self.cut.push((crossing(), other));
                    }
                } else if next_out <= 0.0 {
                    self.cut.push((crossing(), neighbor));
                }
            }
            std::mem::swap(&mut self.corners, &mut self.cut);
        }
    }

    fn neighbors(&self) -> impl Iterator<Item = u32> + '_ {
        self.corners
            .iter()
            .map(|&(_, neighbor)| neighbor)
            .filter(|&neighbor| neighbor != NONE)
    }

    /// Centre of the cell's area on the sphere. `point` is where it was traced.
    fn centroid(&self, point: [f32; 3]) -> [f32; 3] {
        let (mut sum, mut area) = ([0.0; 2], 0.0);
        for (index, &(a, _)) in self.corners.iter().enumerate() {
            let (b, _) = self.corners[(index + 1) % self.corners.len()];
            let triangle = a[0] * b[1] - a[1] * b[0];
            area += triangle;
            for axis in 0..2 {
                sum[axis] += triangle * (a[axis] + b[axis]) / 3.0;
            }
        }
        if area <= 0.0 {
            return point;
        }
        let [across, down] = sum.map(|sum| sum / area);
        normalized(std::array::from_fn(|i| {
            point[i] + across * self.axes[0][i] + down * self.axes[1][i]
        }))
    }
}

/// Two directions along the ground, at right angles.
fn tangents(up: [f32; 3]) -> [[f32; 3]; 2] {
    let [x, y, z] = up;
    let across = if y.abs() < 0.9 {
        normalized([z, 0.0, -x])
    } else {
        normalized([0.0, -z, y])
    };
    let down = [
        y * across[2] - z * across[1],
        z * across[0] - x * across[2],
        x * across[1] - y * across[0],
    ];
    [across, down]
}

#[cfg(test)]
mod tests {
    use super::*;

    fn mesh(size: usize) -> (Grid, Mesh) {
        let grid = Grid::new(size);
        let mesh = pollster::block_on(Mesh::scatter(&grid, 7, &mut Pacer::default()));
        (grid, mesh)
    }

    #[test]
    fn neighbors_know_each_other_and_cover_the_sphere() {
        let (_, mesh) = mesh(33);
        let mut one_way = 0;
        for point in 0..mesh.len() {
            assert!(mesh.around(point).count() >= 3, "point {point}");
            one_way += mesh
                .around(point)
                .filter(|&n| !mesh.around(n).any(|back| back == point))
                .count();
        }
        // Rounding decides about cells that barely touch.
        assert!(
            one_way * 200 < mesh.links.len(),
            "{one_way} links lead one way"
        );
        // Euler: triangles that cover a sphere have 6n - 12 link ends.
        let expected = 6 * mesh.len() - 12;
        let off = mesh.links.len().abs_diff(expected);
        assert!(off * 200 < expected, "{} links", mesh.links.len());
    }

    #[test]
    fn a_kept_mesh_serves_its_own_seed_and_size_only() {
        let meshes = MeshCache::default();
        let scattered = |size, seed| {
            let (_, mesh) = pollster::block_on(meshes.scattered(size, seed, &mut Pacer::default()));
            mesh
        };
        let first = scattered(17, 7);
        assert!(Arc::ptr_eq(&first, &scattered(17, 7)));
        assert_ne!(first.points, scattered(17, 8).points);
        assert_ne!(first.len(), scattered(33, 8).len());
        assert_eq!(first.points, scattered(17, 7).points);
    }

    #[test]
    fn points_keep_their_distance() {
        let (_, mesh) = mesh(65);
        let close = (0..mesh.len())
            .flat_map(|point| mesh.around(point).map(move |n| (point, n)))
            .filter(|&(a, b)| mesh.closeness(a, b) > 4.0)
            .count();
        assert!(close * 100 < mesh.links.len(), "{close} links are short");
    }

    #[test]
    fn links_favour_no_direction() {
        let (_, mesh) = mesh(129);
        // Around +X the grid's rows run along Y and Z.
        let mut counts = [0_u32; 6];
        for point in 0..mesh.len() {
            let [x, y, z] = mesh.points[point];
            if x < 0.95 || y.abs().max(z.abs()) > 0.25 {
                continue;
            }
            for neighbor in mesh.around(point) {
                let [_, across, down] = minus(mesh.points[neighbor], mesh.points[point]);
                let turn = across.atan2(down).rem_euclid(std::f32::consts::PI);
                // Sectors centred on the rows: 0, 30, 60, 90 degrees and so on.
                let sector = (turn / std::f32::consts::PI * 6.0).round() as usize % 6;
                counts[sector] += 1;
            }
        }
        let mean = counts.iter().sum::<u32>() as f32 / 6.0;
        for count in counts {
            assert!(
                (count as f32 / mean - 1.0).abs() < 0.12,
                "links by direction: {counts:?}"
            );
        }
    }
}
