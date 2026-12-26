//! Undo and redo over complete planet settings.
//!
//! A step is a whole [`PlanetFile`], so every control takes part without
//! registering itself. The viewport (view mode, rotation, zoom, pan) is not a
//! step: undoing a slider must not turn the planet back.

use crate::planet_file::PlanetFile;
use crate::scene;
use crate::weather::transport_resolution;

/// Steps kept; one is under a kilobyte.
const MAX_STEPS: usize = 200;

/// The pipeline work needed to show changed settings.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Rebuild {
    /// Redraw with new uniforms.
    View,
    /// Solve the weather again on the same terrain.
    Weather,
    Terrain,
}

/// The least work that brings the preview from `before` to `after`. Settings
/// not named here count as terrain, so a new one is never shown stale.
pub fn rebuild_between(before: &PlanetFile, after: &PlanetFile) -> Rebuild {
    let mut view = PlanetFile {
        light_azimuth: after.light_azimuth,
        light_elevation: after.light_elevation,
        exposure: after.exposure,
        lens_glare: after.lens_glare,
        height_scale: after.height_scale,
        show_atmosphere: after.show_atmosphere,
        show_ao: after.show_ao,
        show_water: after.show_water,
        show_ice: after.show_ice,
        show_biomes: after.show_biomes,
        show_clouds: after.show_clouds,
        show_cloud_shadows: after.show_cloud_shadows,
        show_cities: after.show_cities,
        cloud_opacity: after.cloud_opacity,
        cloud_detail: after.cloud_detail,
        cloud_thin_lift: after.cloud_thin_lift,
        storm_intensity: after.storm_intensity,
        lava_glow: after.lava_glow,
        ring_inner: after.ring_inner,
        ring_outer: after.ring_outer,
        ring_tilt: after.ring_tilt,
        ring_opacity: after.ring_opacity,
        aurora: after.aurora,
        high_layers: after.high_layers,
        night_lights: after.night_lights,
        haze: after.haze,
        haze_tint: after.haze_tint,
        city_light_hue: after.city_light_hue,
        planet_name: after.planet_name.clone(),
        ..before.clone()
    };
    // Structure only needs new weather where the solver changes its grid.
    if transport_resolution(before.cloud_synthesis) == transport_resolution(after.cloud_synthesis) {
        view.cloud_synthesis = after.cloud_synthesis;
    }
    // Another star that gives the same light only looks different.
    let [light_before, light_after] =
        [before, after].map(|file| scene::planet_params(file).sunlike_distance_au());
    if (light_before / light_after - 1.0).abs() < 1.0e-4 {
        view.star_temperature_k = after.star_temperature_k;
        view.star_radius = after.star_radius;
        view.star_distance_au = after.star_distance_au;
    }
    copy_viewport(after, &mut view);
    if view == *after {
        return Rebuild::View;
    }
    let weather = PlanetFile {
        cloud_coverage: after.cloud_coverage,
        cloud_seed: after.cloud_seed,
        wind_scale: after.wind_scale,
        show_wind_effects: after.show_wind_effects,
        storm_count: after.storm_count,
        storm_size: after.storm_size,
        cloud_synthesis: after.cloud_synthesis,
        ..view
    };
    if weather == *after {
        Rebuild::Weather
    } else {
        Rebuild::Terrain
    }
}

fn copy_viewport(from: &PlanetFile, to: &mut PlanetFile) {
    to.view_mode = from.view_mode;
    to.rot = from.rot;
    to.zoom = from.zoom;
    to.pan = from.pan;
    to.camera_height = from.camera_height;
}

/// True when `a` and `b` describe the same planet, whatever the viewport.
pub fn same_planet(a: &PlanetFile, b: &PlanetFile) -> bool {
    let mut a = a.clone();
    copy_viewport(b, &mut a);
    a == *b
}

/// Settings before and after the present ones.
#[derive(Debug)]
pub struct History {
    past: Vec<PlanetFile>,
    present: PlanetFile,
    future: Vec<PlanetFile>,
}

impl History {
    pub fn new(present: PlanetFile) -> Self {
        Self {
            past: Vec::new(),
            present,
            future: Vec::new(),
        }
    }

    /// Makes `now` a step of its own if the planet changed since the last
    /// one. Call it when no edit is in progress, so a slider drag is one step.
    pub fn record(&mut self, now: &PlanetFile) {
        if same_planet(&self.present, now) {
            return;
        }
        if self.past.len() == MAX_STEPS {
            self.past.remove(0);
        }
        self.past
            .push(std::mem::replace(&mut self.present, now.clone()));
        self.future.clear();
    }

    pub fn can_undo(&self) -> bool {
        !self.past.is_empty()
    }

    pub fn can_redo(&self) -> bool {
        !self.future.is_empty()
    }

    /// The settings one step back, seen through `now`'s viewport. An edit
    /// not recorded yet becomes a step first, so redo brings it back.
    pub fn undo(&mut self, now: &PlanetFile) -> Option<PlanetFile> {
        self.record(now);
        let previous = self.past.pop()?;
        self.future
            .push(std::mem::replace(&mut self.present, previous));
        Some(self.present_in_viewport_of(now))
    }

    /// The settings one step forward, seen through `now`'s viewport.
    pub fn redo(&mut self, now: &PlanetFile) -> Option<PlanetFile> {
        self.record(now);
        let next = self.future.pop()?;
        self.past.push(std::mem::replace(&mut self.present, next));
        Some(self.present_in_viewport_of(now))
    }

    fn present_in_viewport_of(&self, now: &PlanetFile) -> PlanetFile {
        let mut file = self.present.clone();
        copy_viewport(now, &mut file);
        file
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn with_seed(seed: u32) -> PlanetFile {
        PlanetFile {
            seed,
            ..Default::default()
        }
    }

    #[test]
    fn undo_and_redo_walk_the_recorded_steps() {
        let mut history = History::new(with_seed(1));
        history.record(&with_seed(2));
        history.record(&with_seed(3));

        assert_eq!(history.undo(&with_seed(3)), Some(with_seed(2)));
        assert_eq!(history.undo(&with_seed(2)), Some(with_seed(1)));
        assert_eq!(history.undo(&with_seed(1)), None);
        assert_eq!(history.redo(&with_seed(1)), Some(with_seed(2)));
        assert_eq!(history.redo(&with_seed(2)), Some(with_seed(3)));
        assert_eq!(history.redo(&with_seed(3)), None);
    }

    #[test]
    fn another_star_with_the_same_light_only_redraws_the_planet() {
        let sun = with_seed(1);
        let dwarf = crate::star::Star {
            temperature_k: 3000.0,
            radius: None,
        };
        let moved = PlanetFile {
            star_temperature_k: dwarf.temperature_k,
            star_distance_au: dwarf.distance_with_light_of(Default::default(), 1.0),
            ..with_seed(1)
        };
        assert_eq!(rebuild_between(&sun, &moved), Rebuild::View);
        let colder = PlanetFile {
            star_temperature_k: dwarf.temperature_k,
            ..with_seed(1)
        };
        assert_eq!(rebuild_between(&sun, &colder), Rebuild::Terrain);
    }

    #[test]
    fn a_new_edit_after_undo_drops_the_redo_steps() {
        let mut history = History::new(with_seed(1));
        history.record(&with_seed(2));
        history.undo(&with_seed(2));
        history.record(&with_seed(9));

        assert!(!history.can_redo());
        assert_eq!(history.undo(&with_seed(9)), Some(with_seed(1)));
    }

    #[test]
    fn an_unrecorded_edit_survives_undo_as_a_redo_step() {
        let mut history = History::new(with_seed(1));
        assert_eq!(history.undo(&with_seed(2)), Some(with_seed(1)));
        assert_eq!(history.redo(&with_seed(1)), Some(with_seed(2)));
    }

    #[test]
    fn turning_the_planet_is_no_step_and_undo_keeps_the_view() {
        let mut history = History::new(with_seed(1));
        let turned = PlanetFile {
            zoom: 4.0,
            view_mode: 6,
            ..with_seed(1)
        };
        history.record(&turned);
        assert!(!history.can_undo());

        let edited = PlanetFile { seed: 2, ..turned };
        history.record(&edited);
        let undone = history.undo(&edited).expect("one step recorded");
        assert_eq!((undone.seed, undone.zoom, undone.view_mode), (1, 4.0, 6));
    }

    #[test]
    fn history_is_bounded() {
        let mut history = History::new(with_seed(0));
        for seed in 1..=(MAX_STEPS as u32 + 50) {
            history.record(&with_seed(seed));
        }
        assert_eq!(history.past.len(), MAX_STEPS);
    }

    #[test]
    fn rebuild_is_the_least_work_that_shows_the_change() {
        let base = PlanetFile::default();
        let light = PlanetFile {
            light_azimuth: 1.0,
            ..base.clone()
        };
        let cover = PlanetFile {
            cloud_coverage: 0.9,
            ..light.clone()
        };
        let water = PlanetFile {
            water_loss: 0.1,
            ..cover.clone()
        };
        let structure = |cloud_synthesis| PlanetFile {
            cloud_synthesis,
            ..base.clone()
        };
        assert_eq!(rebuild_between(&base, &light), Rebuild::View);
        assert_eq!(
            rebuild_between(&structure(0.2), &structure(0.3)),
            Rebuild::View
        );
        assert_eq!(
            rebuild_between(&structure(0.2), &structure(1.0)),
            Rebuild::Weather
        );
        assert_eq!(rebuild_between(&base, &cover), Rebuild::Weather);
        assert_eq!(rebuild_between(&base, &water), Rebuild::Terrain);
    }
}
