//! A full turn of the planet as numbered PNG frames.
//!
//! The planet spins about its own tilted axis while the light and the camera
//! stay put, so day and night sweep over the ground as they do in space.

use std::path::{Path, PathBuf};

use crate::planet_file::PlanetFile;
use crate::preview::PreviewUniforms;
use crate::storage;
use crate::task::Pending;

/// Playback speed the frame counts are described with.
pub const FRAMES_PER_SECOND: u32 = 24;

/// A running turntable. The view is fixed when it starts; the planet's maps
/// are not copied, so the app stops it when the planet changes.
pub struct Turntable {
    /// The planet being recorded.
    pub planet: PlanetFile,
    pub size: u32,
    pub frames: u32,
    /// Frames written so far, which is also the index of the next one.
    pub written: u32,
    /// Browser: only a path in the in-memory store.
    pub folder: PathBuf,
    pub started: web_time::Instant,
    /// The frame on its way back from the GPU, encoded as PNG.
    pub frame: Option<Pending<Result<Vec<u8>, String>>>,
    uniforms: PreviewUniforms,
}

impl Turntable {
    /// Creates a new folder below `root` for the frames.
    pub fn start(
        root: &Path,
        planet: PlanetFile,
        uniforms: PreviewUniforms,
        frames: u32,
        size: u32,
    ) -> std::io::Result<Self> {
        let folder = free_folder(root, &planet.planet_name, storage::exists);
        storage::create_dir_all(root)?;
        storage::create_dir(&folder)?;
        Ok(Self {
            planet,
            size,
            frames,
            written: 0,
            folder,
            started: web_time::Instant::now(),
            frame: None,
            uniforms,
        })
    }

    /// What to draw for the next frame.
    pub fn next_uniforms(&self) -> PreviewUniforms {
        let angle = std::f32::consts::TAU * self.written as f32 / self.frames as f32;
        let mut uniforms = self.uniforms;
        uniforms.rotation = spun(&uniforms.rotation, uniforms.axial_tilt_rad, angle);
        uniforms
    }

    pub fn write_frame(&mut self, png: &[u8]) -> std::io::Result<()> {
        storage::write(self.folder.join(frame_name(self.written + 1)), png)?;
        self.written += 1;
        Ok(())
    }

    pub fn is_finished(&self) -> bool {
        self.written == self.frames
    }

    pub fn fraction(&self) -> f32 {
        self.written as f32 / self.frames as f32
    }

    /// Removes the frames of an unfinished turn.
    pub fn discard(self) {
        if let Err(error) = storage::remove_dir_all(&self.folder) {
            log::warn!("could not remove {}: {error}", self.folder.display());
        }
    }
}

fn frame_name(number: u32) -> String {
    format!("frame_{number:04}.png")
}

/// `<planet>-turntable`, numbered when it exists: a shorter turn written over
/// a longer one would leave the old frames at its end.
fn free_folder(root: &Path, planet_name: &str, exists: impl Fn(&Path) -> bool) -> PathBuf {
    let file = crate::planet_file::default_filename(planet_name);
    let stem = file.trim_end_matches(".json");
    let first = root.join(format!("{stem}-turntable"));
    if !exists(&first) {
        return first;
    }
    (2u32..)
        .map(|number| root.join(format!("{stem}-turntable-{number}")))
        .find(|folder| !exists(folder))
        .expect("one of four billion names is free")
}

/// The view `rotation` after the planet turned eastward by `angle` radians
/// about its pole, which lies at (0, cos tilt, sin tilt) in the planet's own
/// frame (`climate_latitude` in climate.wgsl).
fn spun(rotation: &[[f32; 4]; 4], tilt: f32, angle: f32) -> [[f32; 4]; 4] {
    let axis = [0.0, tilt.cos(), tilt.sin()];
    let (sin, cos) = angle.sin_cos();
    let mut result = *rotation;
    // Row · R(axis, angle) is the row turned the other way (Rodrigues).
    for (out, row) in result.iter_mut().zip(rotation).take(3) {
        let along = row[0] * axis[0] + row[1] * axis[1] + row[2] * axis[2];
        let cross = [
            row[1] * axis[2] - row[2] * axis[1],
            row[2] * axis[0] - row[0] * axis[2],
            row[0] * axis[1] - row[1] * axis[0],
        ];
        for i in 0..3 {
            out[i] = row[i] * cos + cross[i] * sin + axis[i] * along * (1.0 - cos);
        }
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    const FRONT: [[f32; 4]; 4] = [
        [1.0, 0.0, 0.0, 0.0],
        [0.0, 1.0, 0.0, 0.0],
        [0.0, 0.0, 1.0, 0.0],
        [0.0, 0.0, 0.0, 1.0],
    ];

    /// Where the planet's point `p` appears in the view.
    fn seen(rotation: &[[f32; 4]; 4], p: [f32; 3]) -> [f32; 3] {
        std::array::from_fn(|i| (0..3).map(|j| rotation[i][j] * p[j]).sum())
    }

    fn assert_close(a: [f32; 3], b: [f32; 3]) {
        for (a, b) in a.iter().zip(b) {
            assert!((a - b).abs() < 1e-5, "{a} is not {b}");
        }
    }

    #[test]
    fn planet_turns_eastward_about_its_tilted_pole() {
        // Upright: the point facing the viewer moves right, which is east.
        let quarter = spun(&FRONT, 0.0, std::f32::consts::FRAC_PI_2);
        assert_close(seen(&quarter, [0.0, 0.0, 1.0]), [1.0, 0.0, 0.0]);

        // Tilted and already turned by the user: the pole stays in place.
        let tilt = 0.41f32;
        let pole = [0.0, tilt.cos(), tilt.sin()];
        let turned = spun(&FRONT, 1.1, 0.7);
        for angle in [0.5, 2.0, 5.0] {
            let next = spun(&turned, tilt, angle);
            assert_close(seen(&next, pole), seen(&turned, pole));
        }
    }

    #[test]
    fn last_frame_leads_back_to_the_first() {
        let step = std::f32::consts::TAU / 72.0;
        let last = spun(&FRONT, 0.41, 71.0 * step);
        let after_last = spun(&last, 0.41, step);
        for point in [[1.0, 0.0, 0.0], [0.0, 0.0, 1.0]] {
            assert_close(seen(&after_last, point), point);
            assert!((seen(&last, point)[0] - point[0]).abs() > 1e-4);
        }
    }

    #[test]
    fn a_new_turn_never_reuses_a_folder() {
        let root = Path::new("out");
        let taken = ["out/My_World-turntable", "out/My_World-turntable-2"].map(PathBuf::from);
        let folder = |taken: &[PathBuf]| {
            free_folder(root, "My World", |path| taken.iter().any(|t| t == path))
        };
        assert_eq!(folder(&[]), taken[0]);
        assert_eq!(folder(&taken), root.join("My_World-turntable-3"));
    }
}
