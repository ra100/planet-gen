//! The preview's camera, as `look` in preview_cubemap.wgsl aims it.
//!
//! From far away every ray runs along the view, and the planet shows half of
//! its ground. Close to the planet it shows a cap, and the sun can stand right
//! at its edge. The planet's edge keeps its place in the picture at every
//! distance: coming closer widens the angle of view.

/// Heights over the ground in planet radii to choose from; the highest stands
/// for a camera infinitely far away.
pub const LOWEST: f32 = 0.05;
pub const FAR: f32 = 10.0;

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Camera {
    /// Distance from the planet's centre in its radii; 0 is far away.
    pub distance: f32,
    pub zoom: f32,
    pub pan: [f32; 2],
}

/// Distance from the planet's centre for a height, 0 for a far camera. The
/// camera stays above the air.
pub fn distance(height: f32, air_height: f32) -> f32 {
    if height >= FAR {
        0.0
    } else {
        1.0 + height.max(LOWEST).max(air_height)
    }
}

/// Axes of the smallest turn that takes the z axis to `toward`.
fn turned_axes([x, y, z]: [f32; 3]) -> [[f32; 3]; 3] {
    let share = 1.0 / (1.0 + z).max(1.0e-6);
    [
        [1.0 - x * x * share, -x * y * share, -x],
        [-x * y * share, 1.0 - y * y * share, -y],
        [x, y, z],
    ]
}

fn normalize(v: [f32; 3]) -> [f32; 3] {
    let length = v.iter().map(|c| c * c).sum::<f32>().sqrt();
    v.map(|c| c / length)
}

impl Camera {
    /// Tangent of half the planet's apparent size.
    fn edge_tangent(&self) -> f32 {
        1.0 / (self.distance * self.distance - 1.0).max(1.0e-6).sqrt()
    }

    /// The point in the middle of the picture, in planet radii at its edge.
    fn aim(&self) -> [f32; 2] {
        self.pan.map(|pan| -pan / self.zoom)
    }

    /// Angle that one unit of the picture spans at its middle.
    fn scale(&self) -> f32 {
        let tangent = self.edge_tangent();
        let [x, y] = self.aim();
        tangent / (1.0 + tangent * tangent * (x * x + y * y)).sqrt()
    }

    /// The ground seen at a place in the picture, given from 0 to 1, and how
    /// far it is from the camera in units that make a picture's unit one
    /// planet radius from far away.
    pub fn ground_at(&self, place: [f32; 2]) -> Option<([f32; 3], f32)> {
        let on_plane: [f32; 2] =
            std::array::from_fn(|i| ((place[i] - 0.5) * 2.0 / 0.85 - self.pan[i]) / self.zoom);
        if self.distance <= 0.0 {
            let [x, y] = on_plane;
            let rest = 1.0 - x * x - y * y;
            return (rest > 0.0).then(|| ([x, y, rest.sqrt()], 1.0));
        }
        let tangent = self.edge_tangent();
        let [aim_x, aim_y] = self.aim();
        let back = normalize([-aim_x * tangent, -aim_y * tangent, 1.0]);
        let [right, up, _] = turned_axes(back);
        let scale = self.scale();
        let (u, v) = ((on_plane[0] - aim_x) * scale, (on_plane[1] - aim_y) * scale);
        let ray = normalize(std::array::from_fn(|i| right[i] * u + up[i] * v - back[i]));
        let along = -self.distance * ray[2];
        let closest_squared = self.distance * self.distance * (ray[0] * ray[0] + ray[1] * ray[1]);
        if along <= 0.0 || closest_squared >= 1.0 {
            return None;
        }
        let length = along - (1.0 - closest_squared).sqrt();
        let ground = [
            ray[0] * length,
            ray[1] * length,
            self.distance + ray[2] * length,
        ];
        Some((ground, length * scale))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera(distance: f32, zoom: f32, pan: [f32; 2]) -> Camera {
        Camera {
            distance,
            zoom,
            pan,
        }
    }

    #[test]
    fn the_planets_edge_keeps_its_place() {
        for distance in [0.0, 1.1, 2.0, 9.0] {
            let camera = camera(distance, 1.0, [0.0; 2]);
            assert!(camera.ground_at([0.5 + 0.424, 0.5]).is_some());
            assert!(camera.ground_at([0.5 + 0.426, 0.5]).is_none());
        }
    }

    #[test]
    fn a_distant_camera_sees_what_a_far_one_does() {
        let (far, near) = (
            camera(0.0, 3.0, [0.4, -0.8]),
            camera(3000.0, 3.0, [0.4, -0.8]),
        );
        for place in [[0.2, 0.3], [0.5, 0.5], [0.9, 0.4]] {
            let (a, _) = far.ground_at(place).expect("ground");
            let (b, scale) = near.ground_at(place).expect("ground");
            for i in 0..3 {
                assert!((a[i] - b[i]).abs() < 2.0e-3, "{a:?} {b:?}");
            }
            assert!((scale - 1.0).abs() < 2.0e-3, "{scale}");
        }
    }

    #[test]
    fn a_low_camera_sees_a_small_cap() {
        let camera = camera(1.1, 1.0, [0.0; 2]);
        let (ground, _) = camera.ground_at([0.5 + 0.4245, 0.5]).expect("ground");
        // The horizon lies where the ground's height along the view is 1/D.
        assert!((ground[2] - 1.0 / 1.1).abs() < 0.02, "{ground:?}");
        let length = ground.iter().map(|c| c * c).sum::<f32>();
        assert!((length - 1.0).abs() < 1.0e-4);
    }
}
