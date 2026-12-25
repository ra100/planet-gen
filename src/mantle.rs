//! Mantle convection seen from above (Plans.md 9c).
//!
//! The mantle turns over as a pattern of hot plumes between linked sheets of
//! sinking cold rock. A full 3-D solution is out of reach for a slider, but near
//! the onset of convection the pattern obeys the Swift-Hohenberg equation
//! (Swift & Hohenberg 1977), a reduced form of Rayleigh-Bénard convection:
//!
//! `∂T/∂t = εT − (∇² + k²)² T + g T² − T³`
//!
//! It is solved here in spherical harmonics, so the pattern has neither seams
//! nor poles. The quadratic term makes hot spots round and cold sheets long, as
//! in a mantle that is heated from within.
//!
//! Rock at the surface flows from hot to cold regions. Plates are the regions
//! that this flow turns as rigid caps with the least misfit, so their edges fall
//! where the flow opens (ridges) or closes (trenches).

use crate::plates::{PlateGenParams, hash_f32};

type Vec3 = [f32; 3];

/// Highest harmonic degree kept; the pattern lives near degree 3 to 6.
const DEGREES: usize = 16;
const COEFFICIENTS: usize = (DEGREES + 1) * (DEGREES + 1);
/// Points on which products of the field are taken.
const POINTS: usize = 1200;
const GROWTH: f32 = 0.35;
/// How strongly the pattern prefers round plumes and long cold sheets.
const ASYMMETRY: f32 = 0.9;
const STEP: f32 = 0.4;
const SETTLING_STEPS: usize = 160;
/// Solver steps per Myr of plate history: the pattern turns over in ~150 Myr.
const STEPS_PER_MYR: f32 = 0.06;
/// Heat that builds up below a continent, which insulates the mantle.
const INSULATION: f32 = 0.12;

/// Convection below the plates: temperature anomaly as harmonic coefficients.
#[derive(Clone, Debug)]
pub struct Mantle {
    coefficients: Vec<f32>,
    wavelength_degree: f32,
    owed_steps: f32,
}

/// Values of every harmonic at a set of points, one row per point.
struct Basis {
    rows: Vec<f32>,
}

impl Basis {
    fn at(points: &[Vec3]) -> Self {
        let mut rows = Vec::with_capacity(points.len() * COEFFICIENTS);
        for point in points {
            rows.extend_from_slice(&harmonics(*point));
        }
        Self { rows }
    }

    fn evaluate(&self, coefficients: &[f32]) -> Vec<f32> {
        self.rows
            .chunks_exact(COEFFICIENTS)
            .map(|row| row.iter().zip(coefficients).map(|(y, c)| y * c).sum())
            .collect()
    }

    /// Projects values at evenly spread points onto the harmonics.
    fn project(&self, values: &[f32]) -> Vec<f32> {
        let weight = 4.0 * std::f32::consts::PI / values.len() as f32;
        let mut coefficients = vec![0.0; COEFFICIENTS];
        for (row, value) in self.rows.chunks_exact(COEFFICIENTS).zip(values) {
            for (coefficient, y) in coefficients.iter_mut().zip(row) {
                *coefficient += y * value * weight;
            }
        }
        coefficients
    }
}

/// Orthonormal real spherical harmonics up to `DEGREES`, ordered by degree and
/// then order from -l to l. The pole is the y axis.
fn harmonics(p: Vec3) -> [f32; COEFFICIENTS] {
    let mut out = [0.0; COEFFICIENTS];
    let z = p[1];
    // sin^m(θ)·cos(mφ) and sin^m(θ)·sin(mφ), free of a singularity at the poles.
    let (mut re, mut im) = (1.0_f32, 0.0_f32);
    let mut sectoral = (1.0 / (4.0 * std::f32::consts::PI)).sqrt();
    for m in 0..=DEGREES {
        let mf = m as f32;
        let mut before = 0.0;
        let mut current = sectoral;
        for l in m..=DEGREES {
            let scale = if m == 0 {
                1.0
            } else {
                std::f32::consts::SQRT_2
            };
            let center = l * l + l;
            out[center + m] = scale * current * re;
            if m > 0 {
                out[center - m] = scale * current * im;
            }
            let next = (l + 1) as f32;
            let a = ((4.0 * next * next - 1.0) / (next * next - mf * mf)).sqrt();
            let b = (((next - 1.0) * (next - 1.0) - mf * mf)
                / (4.0 * (next - 1.0) * (next - 1.0) - 1.0))
                .max(0.0)
                .sqrt();
            let after = a * (z * current - b * before);
            before = current;
            current = after;
        }
        (re, im) = (re * p[0] - im * p[2], re * p[2] + im * p[0]);
        sectoral *= ((2.0 * mf + 3.0) / (2.0 * mf + 2.0)).sqrt();
    }
    out
}

fn degrees() -> impl Iterator<Item = f32> {
    (0..=DEGREES).flat_map(|l| std::iter::repeat_n(l as f32, 2 * l + 1))
}

impl Mantle {
    /// A settled pattern for `plates` plates: the more plates, the smaller the
    /// cells below them.
    pub fn new(seed: u32, plates: usize) -> Self {
        let mut mantle = Self {
            coefficients: (0..COEFFICIENTS)
                .map(|i| 0.1 * hash_f32(seed.wrapping_add(4400), i as u32, 0))
                .collect(),
            wavelength_degree: (plates as f32).sqrt().clamp(2.0, 6.0),
            owed_steps: 0.0,
        };
        mantle.run(SETTLING_STEPS, |_| 0.0);
        mantle
    }

    /// Lets the pattern drift for `myr`; `cover` is 1 below continents.
    pub fn evolve(&mut self, myr: f32, cover: impl Fn(Vec3) -> f32) {
        self.owed_steps += myr * STEPS_PER_MYR;
        let steps = self.owed_steps.floor();
        self.owed_steps -= steps;
        if steps >= 1.0 {
            self.run(steps as usize, cover);
        }
    }

    fn run(&mut self, steps: usize, cover: impl Fn(Vec3) -> f32) {
        let points = sphere_points(POINTS);
        let basis = Basis::at(&points);
        let insulation: Vec<f32> = points.iter().map(|p| INSULATION * cover(*p)).collect();
        let target = self.wavelength_degree * (self.wavelength_degree + 1.0);
        let decay: Vec<f32> = degrees()
            .map(|l| {
                let detuning = l * (l + 1.0) / target - 1.0;
                1.0 / (1.0 - STEP * (GROWTH - 2.0 * detuning * detuning))
            })
            .collect();
        for _ in 0..steps {
            let mut field = basis.evaluate(&self.coefficients);
            for (value, heat) in field.iter_mut().zip(&insulation) {
                let t = value.clamp(-2.0, 2.0);
                *value = ASYMMETRY * t * t - t * t * t + heat;
            }
            let forcing = basis.project(&field);
            for ((c, f), d) in self.coefficients.iter_mut().zip(forcing).zip(&decay) {
                *c = (*c + STEP * f) * d;
            }
            // Anomalies only: the mean temperature drives no flow.
            self.coefficients[0] = 0.0;
        }
    }

    pub fn temperature(&self, p: Vec3) -> f32 {
        harmonics(p)
            .iter()
            .zip(&self.coefficients)
            .map(|(y, c)| y * c)
            .sum()
    }

    /// Flow of the surface: away from hot regions, with a divergence that is
    /// proportional to temperature.
    pub fn flow(&self, p: Vec3) -> Vec3 {
        let potential = |q: Vec3| -> f32 {
            harmonics(q)
                .iter()
                .zip(&self.coefficients)
                .zip(degrees())
                .skip(1)
                .map(|((y, c), l)| -y * c / (l * (l + 1.0)))
                .sum()
        };
        let (east, north) = tangents(p);
        let delta = 0.01;
        let slope = |t: Vec3| {
            (potential(normalize(add(p, scale(t, delta))))
                - potential(normalize(add(p, scale(t, -delta)))))
                / (2.0 * delta)
        };
        add(scale(east, slope(east)), scale(north, slope(north)))
    }

    /// Centres of the hottest upwellings, strongest first, with their strength
    /// relative to the strongest.
    pub fn plumes(&self, most: usize) -> Vec<(Vec3, f32)> {
        let points = sphere_points(POINTS);
        let heat = Basis::at(&points).evaluate(&self.coefficients);
        let mut order: Vec<usize> = (0..points.len()).collect();
        order.sort_by(|a, b| heat[*b].total_cmp(&heat[*a]));
        let hottest = heat[order[0]].max(1.0e-6);
        let apart = (1.6 / self.wavelength_degree).cos();
        let mut plumes: Vec<(Vec3, f32)> = Vec::new();
        for index in order {
            let strength = heat[index] / hottest;
            if plumes.len() >= most || strength < 0.35 {
                break;
            }
            if plumes.iter().all(|(p, _)| dot(*p, points[index]) < apart) {
                plumes.push((points[index], strength));
            }
        }
        plumes
    }
}

/// A patch of lithosphere that moves as one rigid cap.
#[derive(Clone, Debug)]
pub struct MantlePlate {
    pub cells: Vec<Vec3>,
    /// Euler angular velocity that fits the flow below.
    pub omega: Vec3,
    pub continental: bool,
}

/// Sums from which the best rigid rotation of a set of cells follows.
#[derive(Clone, Copy, Default)]
struct Drag {
    /// Σ (1 − r rᵀ), upper triangle: xx, xy, xz, yy, yz, zz.
    resistance: [f32; 6],
    /// Σ r × v.
    torque: Vec3,
    /// Σ v².
    energy: f32,
}

impl Drag {
    fn of(position: Vec3, velocity: Vec3) -> Self {
        let [x, y, z] = position;
        Self {
            resistance: [
                1.0 - x * x,
                -x * y,
                -x * z,
                1.0 - y * y,
                -y * z,
                1.0 - z * z,
            ],
            torque: cross(position, velocity),
            energy: dot(velocity, velocity),
        }
    }

    fn plus(self, other: Self) -> Self {
        Self {
            resistance: std::array::from_fn(|i| self.resistance[i] + other.resistance[i]),
            torque: add(self.torque, other.torque),
            energy: self.energy + other.energy,
        }
    }

    /// Rotation for which the drag of the mantle adds up to no torque.
    fn rotation(&self) -> Vec3 {
        let [mut xx, xy, xz, mut yy, yz, mut zz] = self.resistance;
        // A single cell does not resist turning about itself.
        let floor = 0.02 * (xx + yy + zz) + 1.0e-6;
        xx += floor;
        yy += floor;
        zz += floor;
        let rows = [[xx, xy, xz], [xy, yy, yz], [xz, yz, zz]];
        let columns = [
            cross(rows[1], rows[2]),
            cross(rows[2], rows[0]),
            cross(rows[0], rows[1]),
        ];
        let determinant = dot(rows[0], columns[0]);
        // The matrix is symmetric, so its adjugate's rows are these columns.
        std::array::from_fn(|i| dot(columns[i], self.torque) / determinant)
    }

    fn misfit(&self) -> f32 {
        self.energy - dot(self.rotation(), self.torque)
    }
}

/// Best rigid rotation of `cells` over the flow of `mantle`, unscaled.
pub fn rotation_over(mantle: &Mantle, cells: &[Vec3]) -> Vec3 {
    cells
        .iter()
        .map(|cell| Drag::of(*cell, mantle.flow(*cell)))
        .fold(Drag::default(), Drag::plus)
        .rotation()
}

/// Factor that brings plate rotations to a mean surface speed of `speed`.
pub fn speed_scale<'a>(plates: impl Iterator<Item = (&'a [Vec3], Vec3)>, speed: f32) -> f32 {
    let (mut total, mut cells) = (0.0, 0usize);
    for (patch, omega) in plates {
        for cell in patch {
            total += dot(cross(omega, *cell), cross(omega, *cell));
            cells += 1;
        }
    }
    speed / (total / cells.max(1) as f32).sqrt().max(1.0e-9)
}

/// Splits the lithosphere over `mantle` into `count` plates on a lattice of
/// `cells` cells, of which `continents` carry continents.
pub fn plates_over(
    mantle: &Mantle,
    params: &PlateGenParams,
    count: usize,
    continents: usize,
    cells: usize,
) -> Vec<MantlePlate> {
    let lattice = sphere_points(cells);
    let near = (1.55 * (4.0 * std::f32::consts::PI / cells as f32).sqrt()).cos();
    let mut patches: Vec<(Vec<usize>, Drag)> = lattice
        .iter()
        .enumerate()
        .map(|(i, p)| (vec![i], Drag::of(*p, mantle.flow(*p))))
        .collect();
    let touch = |a: &[usize], b: &[usize]| {
        a.iter()
            .any(|i| b.iter().any(|j| dot(lattice[*i], lattice[*j]) > near))
    };
    while patches.len() > count.max(1) {
        let mut best: Option<(usize, usize, f32)> = None;
        for a in 0..patches.len() {
            for b in a + 1..patches.len() {
                let merged = patches[a].1.plus(patches[b].1);
                let cost = merged.misfit() - patches[a].1.misfit() - patches[b].1.misfit();
                if best.is_none_or(|(_, _, c)| cost < c) && touch(&patches[a].0, &patches[b].0) {
                    best = Some((a, b, cost));
                }
            }
        }
        let Some((a, b, _)) = best else { break };
        let (cells, drag) = patches.swap_remove(b);
        patches[a].0.extend(cells);
        patches[a].1 = patches[a].1.plus(drag);
    }
    let mut plates: Vec<MantlePlate> = patches
        .into_iter()
        .map(|(members, drag)| MantlePlate {
            cells: members.into_iter().map(|i| lattice[i]).collect(),
            omega: drag.rotation(),
            continental: false,
        })
        .collect();
    let pace = speed_scale(
        plates.iter().map(|p| (p.cells.as_slice(), p.omega)),
        plate_speed(params.tectonics_factor),
    );
    for plate in &mut plates {
        plate.omega = scale(plate.omega, pace);
    }
    choose_continents(mantle, params.seed, &mut plates, continents);
    plates
}

/// Mean plate speed, as for plates with random Euler poles.
pub fn plate_speed(tectonics_factor: f32) -> f32 {
    tectonics_factor * 0.5 * (2.0_f32 / 3.0).sqrt()
}

/// Continents drift toward sinking rock and stay there, so the coldest plates
/// carry them, as long as they cover their share of the globe.
fn choose_continents(mantle: &Mantle, seed: u32, plates: &mut [MantlePlate], continents: usize) {
    let continents = continents.min(plates.len());
    let total: usize = plates.iter().map(|p| p.cells.len()).sum();
    let share = continents as f32 / plates.len().max(1) as f32;
    let warmth: Vec<f32> = plates
        .iter()
        .enumerate()
        .map(|(i, p)| {
            let mean =
                p.cells.iter().map(|c| mantle.temperature(*c)).sum::<f32>() / p.cells.len() as f32;
            mean + 0.15 * hash_f32(seed.wrapping_add(4500), i as u32, 1)
        })
        .collect();
    let cost = |chosen: &[usize]| {
        let area: usize = chosen.iter().map(|i| plates[*i].cells.len()).sum();
        let excess = area as f32 / total as f32 - share;
        let heat: f32 = chosen.iter().map(|i| warmth[*i]).sum();
        heat / chosen.len().max(1) as f32 + 60.0 * excess * excess
    };
    let mut order: Vec<usize> = (0..plates.len()).collect();
    order.sort_by(|a, b| warmth[*a].total_cmp(&warmth[*b]));
    let mut chosen = order[..continents].to_vec();
    // Swap plates in and out while that improves area and coldness together.
    loop {
        let current = cost(&chosen);
        let mut best: Option<(usize, usize, f32)> = None;
        for slot in 0..chosen.len() {
            for candidate in 0..plates.len() {
                if chosen.contains(&candidate) {
                    continue;
                }
                let mut trial = chosen.clone();
                trial[slot] = candidate;
                let value = cost(&trial);
                if value < current - 1.0e-5 && best.is_none_or(|(_, _, v)| value < v) {
                    best = Some((slot, candidate, value));
                }
            }
        }
        let Some((slot, candidate, _)) = best else {
            break;
        };
        chosen[slot] = candidate;
    }
    for index in chosen {
        plates[index].continental = true;
    }
}

/// Evenly spread points on the sphere (Fibonacci lattice).
fn sphere_points(count: usize) -> Vec<Vec3> {
    let golden = std::f64::consts::PI * (3.0 - 5.0_f64.sqrt());
    (0..count)
        .map(|i| {
            let y = 1.0 - 2.0 * (i as f64 + 0.5) / count as f64;
            let radius = (1.0 - y * y).sqrt();
            let angle = golden * i as f64;
            [
                (radius * angle.cos()) as f32,
                y as f32,
                (radius * angle.sin()) as f32,
            ]
        })
        .collect()
}

fn tangents(p: Vec3) -> (Vec3, Vec3) {
    let axis = if p[1].abs() < 0.9 {
        [0.0, 1.0, 0.0]
    } else {
        [1.0, 0.0, 0.0]
    };
    let east = normalize(cross(axis, p));
    (east, cross(p, east))
}

fn add(a: Vec3, b: Vec3) -> Vec3 {
    std::array::from_fn(|i| a[i] + b[i])
}

fn scale(a: Vec3, s: f32) -> Vec3 {
    a.map(|c| c * s)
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

fn normalize(a: Vec3) -> Vec3 {
    scale(a, 1.0 / dot(a, a).sqrt().max(1.0e-12))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn params(seed: u32) -> PlateGenParams {
        PlateGenParams {
            seed,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 0.85,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 4,
            continent_size_variety: 0.35,
        }
    }

    #[test]
    fn harmonics_are_orthonormal() {
        let points = sphere_points(4000);
        let basis = Basis::at(&points);
        for index in [0, 1, 2, 3, 7, 20, 60, 100] {
            let values: Vec<f32> = basis
                .rows
                .chunks_exact(COEFFICIENTS)
                .map(|row| row[index])
                .collect();
            for (other, value) in basis.project(&values).into_iter().enumerate() {
                let expected = if other == index { 1.0 } else { 0.0 };
                assert!((value - expected).abs() < 0.02, "{index} {other} {value}");
            }
        }
    }

    #[test]
    fn plumes_are_small_and_hot_between_broad_cool_regions() {
        for seed in [1, 42, 137] {
            let mantle = Mantle::new(seed, 14);
            let heat: Vec<f32> = sphere_points(1500)
                .into_iter()
                .map(|p| mantle.temperature(p))
                .collect();
            let hot = heat.iter().copied().fold(f32::MIN, f32::max);
            let cold = heat.iter().copied().fold(f32::MAX, f32::min);
            let above = heat.iter().filter(|t| **t > 0.0).count() as f32 / heat.len() as f32;
            let plumes = mantle.plumes(20).len();
            assert!(hot > 0.4 && hot > -1.2 * cold, "{cold} {hot}");
            assert!((0.2..0.5).contains(&above), "{above}");
            assert!((4..=16).contains(&plumes), "{plumes}");
        }
    }

    #[test]
    fn surface_flows_from_plumes_to_cold_sheets() {
        let mantle = Mantle::new(42, 14);
        for (plume, _) in mantle.plumes(5) {
            let (east, north) = tangents(plume);
            for side in [east, north, scale(east, -1.0), scale(north, -1.0)] {
                let beside = normalize(add(plume, scale(side, 0.15)));
                assert!(dot(mantle.flow(beside), side) > 0.0);
            }
        }
    }

    #[test]
    fn plates_open_over_hot_rock_and_close_over_cold_rock() {
        let (mut open_heat, mut close_heat) = (Vec::new(), Vec::new());
        for seed in [1, 42, 137, 7] {
            let mantle = Mantle::new(seed, 14);
            let plates = plates_over(&mantle, &params(seed), 14, 4, 96);
            assert_eq!(plates.len(), 14);
            assert_eq!(plates.iter().filter(|p| p.continental).count(), 4);
            let area: usize = plates
                .iter()
                .filter(|p| p.continental)
                .map(|p| p.cells.len())
                .sum();
            assert!((20..=36).contains(&area), "{area}");
            for (i, a) in plates.iter().enumerate() {
                for b in &plates[i + 1..] {
                    for p in &a.cells {
                        for q in &b.cells {
                            if dot(*p, *q) < 0.92 {
                                continue;
                            }
                            let middle = normalize(add(*p, *q));
                            let across = normalize(add(*q, scale(*p, -1.0)));
                            let opening = dot(
                                add(cross(b.omega, middle), scale(cross(a.omega, middle), -1.0)),
                                across,
                            );
                            let heat = mantle.temperature(middle);
                            if opening > 0.1 {
                                open_heat.push(heat);
                            } else if opening < -0.1 {
                                close_heat.push(heat);
                            }
                        }
                    }
                }
            }
        }
        let mean = |v: &[f32]| v.iter().sum::<f32>() / v.len() as f32;
        assert!(mean(&open_heat) > mean(&close_heat) + 0.2);
    }

    #[test]
    fn continents_warm_the_mantle_below_them() {
        let mut mantle = Mantle::new(42, 14);
        let mut free = mantle.clone();
        let cap = [0.0, 1.0, 0.0];
        let cover = |p: Vec3| if dot(p, cap) > 0.7 { 1.0 } else { 0.0 };
        mantle.evolve(400.0, cover);
        free.evolve(400.0, |_| 0.0);
        let mean = |m: &Mantle| {
            let below: Vec<f32> = sphere_points(800)
                .into_iter()
                .filter(|p| cover(*p) > 0.0)
                .map(|p| m.temperature(p))
                .collect();
            below.iter().sum::<f32>() / below.len() as f32
        };
        assert!(mean(&mantle) > mean(&free) + 0.05);
    }
}
