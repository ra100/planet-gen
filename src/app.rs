use eframe::egui;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};

use crate::camera;
use crate::cloud_synthesis::{
    CloudSynthesisGpu, DEFAULT_STORM_INTENSITY, MAX_TROPICAL_CYCLONES, StormObstacle,
    storm_obstacle, weather_systems_with_storms,
};
use crate::draft_view::{DraftView, Drawing};
use crate::export::{self, ExportConfig, ExportHandle, ExportLayers, ExportProgress};
use crate::gases::{Composition, Gas};
use crate::gpu::{GpuContext, PassTimer, SubmittedWork};
use crate::history::{History, Rebuild, rebuild_between, same_planet};
use crate::planet::{DerivedProperties, PlanetParams, SurfaceOverrides};
use crate::planet_file::{self, PlanetFile};
use crate::presets;
use crate::preview::{Compiled, PreviewRenderer, PreviewUniforms};
use crate::rivers::{MeshCache, RiverMap, RiverNetwork, Rivers, Winds};
use crate::scene::{self, SunView};
use crate::star::{self, Star};
use crate::task::{Pacer, Pending, Progress};
use crate::terrain_compute::{
    DynamicsTextures, ErosionClimate, ErosionPipeline, TectonicTerrain, TerrainComputePipeline,
    TerrainGenerationParams, WindFieldPipeline, earth_relative_rotation_rate,
};
use crate::terrain_detail::{DetailView, TerrainDetail};
use crate::turntable::{self, Turntable};
use crate::weather::{
    DEFAULT_WEATHER_RESOLUTION, WeatherFieldPipeline, WeatherLifecycle, WeatherSnapshot,
    transport_resolution,
};

/// A terrain readback and the inputs needed to finish it.
struct TerrainJob {
    terrain: Result<TectonicTerrain, String>,
    /// What rivers are traced on, unless `terrain` has that resolution.
    relief: Option<TectonicTerrain>,
    /// What carries rain to the rivers.
    winds: Option<Winds>,
    plates: Vec<crate::plates::PlateGpu>,
    terrain_params: TerrainGenerationParams,
    started: web_time::Instant,
}

/// A picture of the viewport on its way to `path` (browser: a download).
struct ImageJob {
    path: std::path::PathBuf,
    png: Pending<Result<Vec<u8>, String>>,
}

/// Name and contents of a file the user picked in the browser.
type PickedFile = (String, Vec<u8>);

/// An erosion batch; the terrain moves through the job and back.
struct ErosionJob {
    terrain: crate::terrain_compute::TectonicTerrain,
    iterations: u32,
    result: Result<(), crate::terrain_compute::ErosionError>,
    started: web_time::Instant,
}

/// Side of a saved viewport picture, unless the viewport itself is larger.
const SAVED_IMAGE_SIZE: u32 = 2048;

/// How often the app looks whether a shader has compiled.
const COMPILE_POLL: std::time::Duration = std::time::Duration::from_millis(50);

/// Range of a gas slider. Below the top so that the other gases keep their
/// proportions while one is dragged.
const SMALLEST_SHARE: f32 = 1.0e-6;
const LARGEST_SHARE: f32 = 0.9999;

/// What the preview shader reads besides the renderer's own buffers.
struct PreviewInputs<'a> {
    uniforms: PreviewUniforms,
    cubemap: &'a wgpu::TextureView,
    clouds: Option<&'a wgpu::TextureView>,
    /// Cloud mass and geometry cubemaps.
    weather: Option<(&'a wgpu::TextureView, &'a wgpu::TextureView)>,
}

pub struct PlanetGenApp {
    gpu: Arc<GpuContext>,
    preview_renderer: PreviewRenderer,
    terrain_compute: TerrainComputePipeline,
    erosion_pipeline: Option<ErosionPipeline>,
    wind_pipeline: WindFieldPipeline,
    dynamics: Option<DynamicsTextures>,
    weather_pipeline: WeatherFieldPipeline,
    weather: Option<WeatherLifecycle>,
    weather_terrain: Option<TectonicTerrain>,
    /// Snapshot and strength of the cloud synthesis last uploaded to the preview.
    cloud_synthesis_key: Option<(WeatherSnapshot, f32, f32)>,
    /// Centres of the tropical cyclones on the planet, and the next one that
    /// SHOW NEXT turns the view to.
    storm_centers: Vec<[f32; 3]>,
    next_storm: usize,
    texture_id: egui::TextureId,
    render_state: eframe::egui_wgpu::RenderState,
    params: PlanetParams,
    derived: DerivedProperties,
    /// View-space accumulated planet orientation (rows of an orthogonal 3×3).
    /// Incremental drag rotations are *pre-multiplied* in screen axes, so
    /// up/down always tilts about the viewer's horizontal — never a yawed-away
    /// planet axis as Euler-angle accumulation would do.
    rot: [[f32; 3]; 3],
    // Visual override parameters
    continental_scale: f32,
    water_loss: f32,
    climate_moisture: f32, // 0=bone dry atmosphere, 1=full moisture from physics
    season: f32,           // 0=winter, 0.5=equinox, 1=summer
    erosion_iterations: u32,
    light_azimuth: f32,   // sun horizontal angle in radians
    light_elevation: f32, // sun vertical angle in radians
    exposure: f32,        // stops
    lens_glare: bool,
    height_scale: f32,     // normal map height exaggeration
    show_atmosphere: bool, // toggle atmosphere rendering
    show_ao: bool,         // toggle ambient occlusion
    // Layer toggles for Normal view
    show_water: bool,
    show_ice: bool,
    show_biomes: bool,
    show_clouds: bool,
    show_cloud_shadows: bool,
    show_wind_effects: bool, // false makes weather transport calm; continentality remains active
    show_cities: bool,
    show_erosion: bool,
    zoom: f32,          // viewport zoom level
    pan: [f32; 2],      // viewport pan in NDC units
    camera_height: f32, // over the ground in planet radii, see camera.rs
    // Advanced terrain tweaks
    mountain_scale: f32,
    boundary_width: f32,
    warp_strength: f32,
    detail_scale: f32,
    age_override: Option<f32>, // None = derived from physics, Some = manual override
    num_plates_override: u32,  // 0 = auto from physics
    num_continents: u32,       // target number of distinct landmasses (1-10)
    continent_size_variety: f32, // 0 = equal sizes, 1 = heavily skewed
    river_valleys: f32,        // depth of river valleys (0 = none)
    glaciers: f32,             // depth of glacier troughs and fjords (0 = none)
    mantle_flow: bool,         // plates and hotspots follow a convecting mantle
    geologic_time_myr: f32,    // simulated plate history (0 = present-day plates only)
    surface: SurfaceOverrides, // atmosphere and surface history (None = physics model)
    cloud_coverage: f32,
    cloud_seed: u32,
    cloud_opacity: f32,
    cloud_detail: f32,
    cloud_thin_lift: f32,
    cloud_synthesis: f32,
    wind_scale: f32,
    lava_glow: f32,    // tectonic emission intensity (0.0-1.0)
    ring_inner: f32,   // ring inner radius (planet radii)
    ring_outer: f32,   // ring outer radius
    ring_tilt: f32,    // ring tilt (degrees)
    ring_opacity: f32, // ring opacity
    storm_count: u32,
    storm_size: f32,
    storm_intensity: f32,
    aurora: f32,
    high_layers: f32,
    night_lights: f32,
    haze: f32,
    haze_tint: f32,
    city_light_hue: f32,
    view_mode: u32,
    // UI shell state
    active_tab: usize,
    show_help: bool,
    advanced_controls: bool, // false leaves out what a first look does not need
    weather_busy: bool,
    preview_resolution: u32,
    viewport_render_size: u32,
    needs_terrain: bool,   // full terrain recompute (plates + compute + erosion)
    terrain_pending: bool, // true = overlay painted, next frame does the work
    terrain_start: Option<web_time::Instant>, // when terrain gen started (for overlay delay)
    needs_render: bool,    // just re-render sphere from cached cubemap
    /// How much of the planet the shader compiler has finished.
    compiled: Compiled,
    draft_view: DraftView, // half-size drawing while the view moves
    cached_cubemap_view: Option<wgpu::TextureView>,
    /// Fine terrain for the part in view.
    terrain_detail: TerrainDetail,
    /// The terrain before rivers and erosion shape it, kept until they are done.
    raw_terrain: Option<TectonicTerrain>,
    // Progressive erosion state
    erosion_terrain: Option<TectonicTerrain>,
    erosion_remaining: u32,
    /// Terrain generation or erosion batch waiting for its GPU readback.
    terrain_job: Option<Pending<TerrainJob>>,
    /// Browser file picker result: file name and contents, `None` if cancelled.
    planet_file_pick: Option<Pending<Option<PickedFile>>>,
    erosion_job: Option<Pending<ErosionJob>>,
    river_relief: Option<TectonicTerrain>, // see `TerrainJob::relief`
    river_winds: Option<Winds>,            // see `TerrainJob::winds`
    rivers_due: bool,                      // valleys still have to be carved into erosion_terrain
    rivers_job: Option<Pending<(TectonicTerrain, Option<RiverMap>)>>,
    rivers_progress: Progress,
    /// Where rivers can run; the same for all planets with one seed.
    river_meshes: MeshCache,
    image_job: Option<ImageJob>,
    turntable: Option<Turntable>,
    turntable_frames: u32,
    turntable_size: u32,
    /// How the last turntable ended: success and what to tell the user.
    turntable_result: Option<(bool, String)>,
    /// Repaints the app when browser-side GPU work finishes.
    egui_ctx: egui::Context,
    /// Browser only: GPU errors reported asynchronously, shown in the banner.
    uncaptured_error: Arc<std::sync::Mutex<Option<String>>>,
    /// Input events held back after a pointer release; see `ui::input`.
    deferred_input: Vec<egui::Event>,
    erosion_ocean_level: f32,
    measured_ocean_coverage: Option<f32>,
    // Export state
    planet_name: String,
    export_resolution: u32,
    // Export layer toggles
    export_albedo: bool,
    export_ao: bool,
    /// Bake the broad AO into albedo.png.
    export_bake_ao: bool,
    export_bake_ao_strength: f32,
    export_roughness: bool,
    export_clouds: bool,
    export_height: bool,
    export_emission: bool,
    export_water_mask: bool,
    export_normals: bool,
    export_cloud_reconstruction: bool,
    export_cloud_drivers: bool,
    export_handle: Option<ExportHandle>,
    export_status: String,
    export_progress: f32,
    /// Step labels from the export's plan, in run order.
    export_steps: Vec<String>,
    /// Index of the running step; steps before it are done.
    export_step: usize,
    export_step_fraction: f32,
    export_started: Option<web_time::Instant>,
    /// Smoothed time remaining and when it was last updated.
    export_eta: Option<(std::time::Duration, web_time::Instant)>,
    export_done_ok: bool,
    export_destination: String,
    export_layers: String,
    /// User-chosen export root; `None` exports to `./output`.
    export_dir: Option<std::path::PathBuf>,
    gpu_error: Option<String>,
    /// Set by the device's uncaptured-error handler on fatal GPU errors
    /// (out-of-memory / device lost). The device is then unusable; the update
    /// loop stops all GPU work and keeps the UI alive.
    gpu_failed: Arc<AtomicBool>,
    /// One-shot cleanup for a lost device already ran (cancel export, clear
    /// pending work, raise the error banner).
    gpu_device_lost: bool,
    /// Transient save/load feedback: (ok, text, expiry). Shown in the top bar.
    file_msg: Option<(bool, String, web_time::Instant)>,
    /// The current file: last written by a save or opened by a load. Its
    /// folder seeds the next save/load dialog; Ctrl+S overwrites it and
    /// Ctrl+Shift+S saves the next version beside it (`abc.001.json` →
    /// `abc.002.json`), which then becomes the current file.
    last_file_path: Option<std::path::PathBuf>,
    /// Settings as last saved to or loaded from `last_file_path`; the
    /// unsaved-changes marker compares against it.
    saved_settings: Option<PlanetFile>,
    /// Undo and redo steps since the current file was opened.
    history: History,
    /// Window title last sent to the viewport, so it is only resent on change.
    window_title: String,
    /// Canvas rect captured during the current frame's CentralPanel layout;
    /// HUD chips anchor inside it, not inside the whole window.
    hud_rect: egui::Rect,
}

impl PlanetGenApp {
    pub fn new(cc: &eframe::CreationContext<'_>) -> Result<Self, String> {
        crate::ui::apply_theme(&cc.egui_ctx);
        let render_state = cc
            .wgpu_render_state
            .as_ref()
            .ok_or_else(|| "eframe did not provide the required wgpu render state".to_owned())?;
        let gpu = Arc::new(GpuContext::from_eframe(render_state));
        // Fatal GPU errors (e.g. VRAM out-of-memory) invalidate the shared
        // device. Record them so the update loop can stop GPU work and keep
        // the UI alive instead of panicking on the next device call.
        let gpu_failed = Arc::new(AtomicBool::new(false));
        let uncaptured_error = Arc::new(std::sync::Mutex::new(None));
        {
            let failed = Arc::clone(&gpu_failed);
            #[cfg(target_arch = "wasm32")]
            let report = Arc::clone(&uncaptured_error);
            gpu.device
                .on_uncaptured_error(Arc::new(move |error: wgpu::Error| {
                    log::error!("uncaptured GPU error: {error:?}");
                    #[cfg(target_arch = "wasm32")]
                    if let Ok(mut slot) = report.lock() {
                        slot.get_or_insert_with(|| error.to_string());
                    }
                    // OutOfMemory invalidates the whole device; later calls panic.
                    if matches!(error, wgpu::Error::OutOfMemory { .. }) {
                        failed.store(true, Ordering::Relaxed);
                    }
                }));
        }
        #[cfg(target_arch = "wasm32")]
        crate::web::report_device_loss(&gpu.device);
        let started = web_time::Instant::now();
        let preview_renderer = PreviewRenderer::new(&gpu);
        let texture_id = render_state.renderer.write().register_native_texture(
            &gpu.device,
            preview_renderer.target_view(),
            wgpu::FilterMode::Linear,
        );
        let terrain_compute = TerrainComputePipeline::new(&gpu);
        let erosion_pipeline = Some(ErosionPipeline::new(&gpu));
        let wind_pipeline = WindFieldPipeline::new(&gpu)?;
        let weather_pipeline = WeatherFieldPipeline::new(&gpu)?;
        log::info!(
            "GPU pipelines ready: {:.0}ms",
            started.elapsed().as_secs_f64() * 1000.0
        );
        let params = PlanetParams::default();
        let derived = DerivedProperties::from_params(&params);
        let terrain_detail = TerrainDetail::new(&gpu, terrain_compute.clone());
        let default_cloud_seed = params.seed.wrapping_add(1000);
        Ok(Self {
            gpu,
            preview_renderer,
            terrain_compute,
            erosion_pipeline,
            wind_pipeline,
            dynamics: None,
            weather_pipeline,
            weather: None,
            weather_terrain: None,
            texture_id,
            render_state: render_state.clone(),
            cloud_synthesis_key: None,
            storm_centers: Vec::new(),
            next_storm: 0,
            params,
            derived,
            rot: IDENTITY3,
            continental_scale: 1.0,
            water_loss: 0.5,
            climate_moisture: 1.0,
            season: 0.5,
            erosion_iterations: 25,
            light_azimuth: planet_file::DEFAULT_LIGHT_AZIMUTH,
            light_elevation: planet_file::DEFAULT_LIGHT_ELEVATION,
            exposure: 0.0,
            lens_glare: false,
            height_scale: 3.0,
            show_atmosphere: true,
            show_ao: true,
            show_water: true,
            show_ice: true,
            show_biomes: true,
            show_clouds: true,
            show_cloud_shadows: true,
            show_wind_effects: true,
            show_cities: true,
            show_erosion: false,
            zoom: 1.0,
            pan: [0.0, 0.0],
            camera_height: camera::FAR,
            mountain_scale: 1.0,
            boundary_width: 0.10,
            warp_strength: 1.0,
            detail_scale: 1.0,
            age_override: None,
            num_plates_override: 0,
            num_continents: 4,
            continent_size_variety: 0.35,
            mantle_flow: false,
            geologic_time_myr: 0.0,
            river_valleys: 1.0,
            glaciers: 1.0,
            surface: SurfaceOverrides::default(),
            cloud_coverage: 0.5,
            cloud_seed: default_cloud_seed,
            cloud_opacity: 1.0,
            cloud_detail: 1.0,
            cloud_thin_lift: 0.0,
            cloud_synthesis: 1.0,
            wind_scale: 1.0,
            lava_glow: 0.0,
            ring_inner: 0.0,
            ring_outer: 0.0,
            ring_tilt: 15.0,
            ring_opacity: 0.7,
            storm_count: 2,
            storm_size: 1.0,
            storm_intensity: DEFAULT_STORM_INTENSITY,
            aurora: 0.0,
            high_layers: 0.0,
            night_lights: 0.0,
            haze: 0.0,
            haze_tint: 0.0,
            city_light_hue: 0.0,
            view_mode: 0,
            active_tab: 0,
            show_help: false,
            advanced_controls: cc
                .storage
                .and_then(|storage| storage.get_string(ADVANCED_CONTROLS_KEY))
                .is_some_and(|value| value == "true"),
            weather_busy: false,
            preview_resolution: initial_preview_resolution(),
            viewport_render_size: crate::preview::DEFAULT_PREVIEW_SIZE,
            needs_terrain: true,
            terrain_pending: false,
            terrain_start: None,
            needs_render: true,
            compiled: Compiled::Nothing,
            draft_view: DraftView::default(),
            cached_cubemap_view: None,
            terrain_detail,
            raw_terrain: None,
            erosion_terrain: None,
            erosion_remaining: 0,
            terrain_job: None,
            planet_file_pick: None,
            erosion_job: None,
            river_relief: None,
            river_winds: None,
            rivers_due: false,
            rivers_job: None,
            rivers_progress: Progress::default(),
            river_meshes: MeshCache::default(),
            image_job: None,
            turntable: None,
            turntable_frames: 120,
            turntable_size: 1024,
            turntable_result: None,
            egui_ctx: cc.egui_ctx.clone(),
            uncaptured_error,
            deferred_input: Vec::new(),
            erosion_ocean_level: 0.0,
            measured_ocean_coverage: None,
            planet_name: format!("planet_{}", PlanetParams::default().seed),
            export_resolution: if cfg!(target_arch = "wasm32") {
                2048
            } else {
                export::DEFAULT_EXPORT_RESOLUTION
            },
            export_albedo: true,
            export_ao: true,
            export_bake_ao: false,
            export_bake_ao_strength: 0.6,
            export_roughness: true,
            export_clouds: true,
            export_height: true,
            export_emission: true,
            export_water_mask: false,
            export_normals: false,
            export_cloud_reconstruction: false,
            export_cloud_drivers: false,
            export_handle: None,
            export_status: String::new(),
            export_progress: 0.0,
            export_steps: Vec::new(),
            export_step: 0,
            export_step_fraction: 0.0,
            export_started: None,
            export_eta: None,
            export_done_ok: false,
            export_destination: String::new(),
            export_layers: String::new(),
            export_dir: cc
                .storage
                .and_then(|storage| storage.get_string(EXPORT_DIR_KEY))
                .map(std::path::PathBuf::from)
                .filter(|dir| dir.is_dir()),
            gpu_error: None,
            gpu_failed,
            gpu_device_lost: false,
            file_msg: None,
            saved_settings: None,
            history: History::new(PlanetFile::default()),
            window_title: String::new(),
            last_file_path: None,
            hud_rect: egui::Rect::NOTHING,
        })
    }

    fn build_uniforms(&self) -> PreviewUniforms {
        let weather_snapshot = self
            .weather
            .as_ref()
            .and_then(WeatherLifecycle::front_snapshot);
        scene::preview_uniforms(&self.collect_settings(), &self.derived, weather_snapshot)
    }

    fn terrain_params(&self) -> TerrainGenerationParams {
        scene::terrain_params(&self.collect_settings(), &self.derived)
    }

    fn regenerate_terrain(&mut self) {
        self.run_gpu_work(Self::regenerate_terrain_inner);
    }

    fn regenerate_terrain_inner(&mut self) {
        let t0 = web_time::Instant::now();

        let settings = self.collect_settings();
        let plates = crate::tectonic_history::planet_records(
            &scene::plate_params(&settings, &self.derived),
            self.mantle_flow,
            self.geologic_time_myr,
        );

        let terrain_params = self.terrain_params();
        let pipeline = self.terrain_compute.clone();
        let gpu = Arc::clone(&self.gpu);
        let resolution = self.preview_resolution;
        self.rivers_due = false;
        self.rivers_job = None;
        let rivers = self.rivers();
        let sea_level = scene::terrain_sea_level(&self.derived, self.water_loss);
        let wind_pipeline = self.wind_pipeline.clone();
        let needs_relief = rivers.flow() && resolution != RiverNetwork::RELIEF_RESOLUTION;
        self.terrain_job = Some(Pending::spawn(&self.egui_ctx, async move {
            let generate = |resolution| {
                pipeline.generate_params_async(&gpu, &plates, resolution, &terrain_params)
            };
            let terrain = generate(resolution).await;
            let relief = if needs_relief {
                generate(RiverNetwork::RELIEF_RESOLUTION).await.ok()
            } else {
                None
            };
            let winds = match relief.as_ref().or(terrain.as_ref().ok()) {
                Some(relief) if rivers.flow() => wind_pipeline
                    .prevailing_winds(&gpu, relief, sea_level, &rivers)
                    .await
                    .inspect_err(|error| log::warn!("rivers get no winds: {error}"))
                    .ok(),
                _ => None,
            };
            TerrainJob {
                terrain,
                relief,
                winds,
                plates,
                terrain_params,
                started: t0,
            }
        }));
        self.poll_terrain_job();
    }

    /// Finishes a terrain generation once its readback has arrived (at once
    /// natively, a few frames later in the browser).
    fn poll_terrain_job(&mut self) {
        let Some(job) = self.terrain_job.as_ref().and_then(Pending::take) else {
            return;
        };
        self.terrain_job = None;
        let TerrainJob {
            terrain,
            relief,
            winds,
            plates,
            terrain_params,
            started: t0,
        } = job;
        let terrain = match terrain {
            Ok(terrain) => terrain,
            Err(error) => {
                self.gpu_error = Some(error);
                self.needs_render = true;
                return;
            }
        };

        let ocean_level = scene::terrain_sea_level(&self.derived, self.water_loss);

        self.terrain_detail.set_terrain(
            &self.gpu,
            &plates,
            terrain_params,
            terrain.resolution,
            ocean_level,
        );
        self.preview_renderer.upload_plates(
            &self.gpu,
            &plates,
            terrain_params.seed,
            terrain_params.warp_strength,
        );

        // Show un-eroded terrain immediately
        self.preview_renderer.upload_rivers(&self.gpu, None);
        self.cached_cubemap_view = Some(self.preview_renderer.upload_terrain(&self.gpu, &terrain));

        // Allocate dynamics now; dispatch matching wind with the weather snapshot.
        {
            let cloud_res = (self.preview_resolution / 2).max(192);

            if self.dynamics.as_ref().map(|textures| textures.resolution) != Some(cloud_res) {
                self.dynamics = Some(self.wind_pipeline.create_textures(
                    &self.gpu,
                    cloud_res,
                    &terrain,
                    ocean_level,
                ));
            }
        }

        self.measured_ocean_coverage = Some(terrain.solid_angle_ocean_coverage(ocean_level));

        // Rivers and then progressive erosion follow on later frames.
        self.erosion_ocean_level = ocean_level;
        self.river_relief = relief;
        self.river_winds = winds;
        self.rivers_due = self.rivers().flow();
        self.erosion_remaining = if self.show_erosion {
            scene::preview_erosion_iterations(self.preview_resolution, self.erosion_iterations)
        } else {
            0
        };
        self.raw_terrain = self.terrain_is_eroding().then(|| terrain.clone());
        self.erosion_terrain = Some(terrain);
        self.finish_terrain_step();

        let real_plates = &plates[..crate::tectonic_history::plate_count(&plates)];
        log::info!(
            "[terrain {}px] plates+compute: {:.0}ms, {} plates ({}c/{}o), history {} Myr, continents={}, variety={:.2}, scheduling {} erosion iters",
            self.preview_resolution,
            t0.elapsed().as_secs_f64() * 1000.0,
            real_plates.len(),
            real_plates.iter().filter(|p| p.plate_type > 0.5).count(),
            real_plates.iter().filter(|p| p.plate_type <= 0.5).count(),
            self.geologic_time_myr,
            self.num_continents,
            self.continent_size_variety,
            self.erosion_remaining,
        );

        self.needs_terrain = false;
        self.needs_render = true;
    }

    fn rivers(&self) -> Rivers {
        scene::rivers(
            &self.params,
            &self.derived,
            self.river_valleys,
            self.glaciers,
        )
    }

    /// Starts carving river valleys into the fresh terrain, off the UI thread.
    fn start_rivers(&mut self) {
        self.rivers_due = false;
        let Some(mut terrain) = self.erosion_terrain.take() else {
            return;
        };
        let sea_level = self.erosion_ocean_level;
        let rivers = self.rivers();
        let relief = self.river_relief.take();
        let winds = self.river_winds.take();
        let meshes = self.river_meshes.clone();
        let progress = Progress::default();
        self.rivers_progress = progress.clone();
        self.rivers_job = Some(Pending::compute(&self.egui_ctx, async move {
            let mut pacer = Pacer::reporting_to(progress);
            let relief = relief.as_ref().unwrap_or(&terrain);
            let network = RiverNetwork::trace(
                &meshes,
                relief,
                sea_level,
                &rivers,
                winds.as_ref(),
                &mut pacer,
            )
            .await;
            let Some(network) = network else {
                return (terrain, None);
            };
            network.carve(&mut terrain, &mut pacer).await;
            let map = network.map(&mut pacer).await;
            (terrain, Some(map))
        }));
    }

    /// Shows the terrain with its valleys once they are carved.
    fn poll_rivers_job(&mut self) {
        // An export has the preview's GPU memory; the result waits for it.
        if self.export_handle.is_some() {
            return;
        }
        let Some((terrain, map)) = self.rivers_job.as_ref().and_then(Pending::take) else {
            return;
        };
        self.rivers_job = None;
        self.preview_renderer.upload_rivers(&self.gpu, map.as_ref());
        self.cached_cubemap_view = Some(self.preview_renderer.upload_terrain(&self.gpu, &terrain));
        self.erosion_terrain = Some(terrain);
        self.finish_terrain_step();
    }

    /// True while rivers or erosion still have to shape the shown terrain.
    fn terrain_is_eroding(&self) -> bool {
        self.rivers_due || self.rivers_job.is_some() || self.erosion_remaining > 0
    }

    /// The terrain is on its way, and no export holds it up.
    fn terrain_is_coming(&self) -> bool {
        (self.terrain_pending || self.terrain_job.is_some() || self.terrain_is_eroding())
            && self.export_handle.is_none()
    }

    /// Quick edits never flash the notice.
    fn terrain_notice_is_due(&self) -> bool {
        const PATIENCE: std::time::Duration = std::time::Duration::from_secs(1);
        self.terrain_is_coming()
            && self
                .terrain_start
                .is_some_and(|start| start.elapsed() > PATIENCE)
    }

    /// What the terrain is waiting for, and how much of that is done if it can
    /// be told, for the notice over the planet.
    fn terrain_notice(&self) -> (&'static str, Option<f32>) {
        if self.rivers_due || self.rivers_job.is_some() {
            let detail = match (self.river_valleys > 0.0, self.glaciers > 0.0) {
                (true, true) => "ADDING DETAIL · RIVERS AND GLACIERS",
                (false, true) => "ADDING DETAIL · GLACIERS",
                _ => "ADDING DETAIL · RIVERS",
            };
            let share = self
                .rivers_job
                .as_ref()
                .map_or(0.0, |_| self.rivers_progress.share());
            return (detail, Some(share));
        }
        ("SHAPING TERRAIN", None)
    }

    /// Apply a batch of erosion iterations and re-render. Called each frame.
    fn erode_batch(&mut self) {
        self.run_gpu_work(Self::erode_batch_inner);
    }

    fn erode_batch_inner(&mut self) {
        let batch_size = 5u32;
        let iters = batch_size.min(self.erosion_remaining);
        let climate = ErosionClimate {
            seed: self.params.seed,
            base_temp_c: self.derived.base_temperature_c,
            axial_tilt_rad: self.params.axial_tilt_deg.to_radians(),
            moisture: self.climate_moisture,
            ocean_fraction: self.derived.ocean_fraction,
            surface_pressure_bar: self.derived.surface_pressure_bar,
        };

        if let Some(mut terrain) = self.erosion_terrain.take() {
            let pipeline = self
                .erosion_pipeline
                .clone()
                .expect("procedural terrain owns erosion pipeline");
            let gpu = Arc::clone(&self.gpu);
            let ocean_level = self.erosion_ocean_level;
            let started = web_time::Instant::now();
            self.erosion_job = Some(Pending::spawn(&self.egui_ctx, async move {
                let result = pipeline
                    .erode_async(&gpu, &mut terrain, iters, ocean_level, climate)
                    .await;
                ErosionJob {
                    terrain,
                    iterations: iters,
                    result,
                    started,
                }
            }));
            self.poll_erosion_job();
        } else {
            self.finish_terrain_step();
        }
    }

    /// Applies a finished erosion batch: shows the eroded terrain and, after
    /// the last batch, hands the terrain to the weather solver.
    fn poll_erosion_job(&mut self) {
        let Some(job) = self.erosion_job.as_ref().and_then(Pending::take) else {
            return;
        };
        self.erosion_job = None;
        let ErosionJob {
            terrain,
            iterations,
            result,
            started,
        } = job;
        if let Err(error) = result {
            self.erosion_terrain = Some(terrain);
            self.gpu_error = Some(error.to_string());
            self.erosion_remaining = 0;
            return;
        }
        self.cached_cubemap_view = Some(self.preview_renderer.upload_terrain(&self.gpu, &terrain));
        self.erosion_remaining -= iterations;
        self.measured_ocean_coverage =
            Some(terrain.solid_angle_ocean_coverage(self.erosion_ocean_level));
        self.erosion_terrain = Some(terrain);

        log::info!(
            "[erosion batch] {} iters in {:.0}ms, {} remaining",
            iterations,
            started.elapsed().as_secs_f64() * 1000.0,
            self.erosion_remaining,
        );
        self.finish_terrain_step();
    }

    /// Hands the terrain to the weather solver after its last step.
    fn finish_terrain_step(&mut self) {
        if !self.terrain_is_eroding() {
            self.weather_terrain = self.erosion_terrain.take();
            let raw = self.raw_terrain.take();
            if let Some(terrain) = &self.weather_terrain {
                self.terrain_detail
                    .set_carving(&self.gpu, raw.as_ref(), terrain);
            }
            self.measured_ocean_coverage = self
                .weather_terrain
                .as_ref()
                .map(|terrain| terrain.solid_angle_ocean_coverage(self.erosion_ocean_level));
            self.terrain_start = None;
            self.request_weather(self.erosion_ocean_level);
            self.dispatch_weather();
        }
        self.needs_render = true;
    }

    /// True while terrain or an erosion batch waits for its GPU readback.
    fn gpu_job_in_flight(&self) -> bool {
        self.terrain_job.is_some() || self.erosion_job.is_some()
    }

    /// Natively, runs `operation` inside error scopes and reports what they
    /// caught. The browser cannot block on a scope, so there `operation` runs
    /// bare and errors arrive through the device's uncaptured-error handler.
    #[cfg(target_arch = "wasm32")]
    fn run_gpu_work(&mut self, operation: fn(&mut Self)) {
        operation(self);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn run_gpu_work(&mut self, operation: fn(&mut Self)) {
        let device = self.gpu.device.clone();
        device.push_error_scope(wgpu::ErrorFilter::Validation);
        device.push_error_scope(wgpu::ErrorFilter::OutOfMemory);

        operation(self);

        // Both scopes belong to this operation, even when it returns early.
        let out_of_memory = pollster::block_on(device.pop_error_scope());
        let validation = pollster::block_on(device.pop_error_scope());
        if let Some(error) = out_of_memory.or(validation) {
            if matches!(error, wgpu::Error::OutOfMemory { .. }) {
                self.gpu_failed.store(true, Ordering::Relaxed);
            }
            self.gpu_error = Some(format!("GPU error: {error}"));
            self.erosion_remaining = 0;
            self.needs_render = false;
        }
    }

    /// Rebuilds the preview's weather systems when the displayed weather or the
    /// synthesis strength changes; export builds the same catalogue from its
    /// snapshot.
    fn sync_cloud_synthesis(&mut self) {
        let snapshot = self
            .weather
            .as_ref()
            .and_then(WeatherLifecycle::front_snapshot);
        if snapshot.is_none() {
            self.preview_renderer
                .expect_cloud_synthesis(self.cloud_synthesis > 0.0);
        }
        let key = snapshot.map(|snapshot| (snapshot, self.cloud_synthesis, self.storm_intensity));
        if key == self.cloud_synthesis_key {
            return;
        }
        let data = match snapshot {
            Some(snapshot) => {
                let terrain = self
                    .weather_terrain
                    .as_ref()
                    .or(self.erosion_terrain.as_ref());
                weather_systems_with_storms(
                    &snapshot,
                    self.cloud_synthesis,
                    self.storm_intensity,
                    |direction| {
                        terrain.is_none_or(|terrain| {
                            export::sample_cubemap_height(terrain, direction) < snapshot.ocean_level
                        })
                    },
                )
            }
            None => CloudSynthesisGpu::disabled(),
        };
        self.preview_renderer
            .upload_cloud_synthesis(&self.gpu, &data);
        self.storm_centers = data.tropical_cyclones().collect();
        self.cloud_synthesis_key = key;
    }

    /// Everything the preview shader reads, once there is terrain to show.
    fn preview_inputs(&self) -> Option<PreviewInputs<'_>> {
        self.preview_inputs_with(self.build_uniforms())
    }

    fn preview_inputs_with(&self, uniforms: PreviewUniforms) -> Option<PreviewInputs<'_>> {
        Some(PreviewInputs {
            uniforms,
            cubemap: self.cached_cubemap_view.as_ref()?,
            // Debug views 16/17 use continentality/pressure cubemap in the cloud_tex slot
            clouds: self
                .dynamics
                .as_ref()
                .map(|dynamics| match uniforms.view_mode {
                    17 => &dynamics.pressure,
                    _ => &dynamics.wind_continentality,
                }),
            weather: self
                .weather
                .as_ref()
                .map(|weather| (&weather.front().mass, &weather.front().geometry)),
        })
    }

    fn render_preview(&mut self, drawing: Drawing) {
        self.sync_cloud_synthesis();
        if self.cached_cubemap_view.is_some() {
            let size = drawing.size(self.viewport_render_size);
            let renderer = Arc::clone(&self.render_state.renderer);
            let texture_id = self.texture_id;
            self.preview_renderer
                .resize_target(&self.gpu, size, |view| {
                    renderer.write().update_egui_texture_from_wgpu_texture(
                        &self.gpu.device,
                        view,
                        wgpu::FilterMode::Linear,
                        texture_id,
                    );
                });
        }
        if let Some(inputs) = self.preview_inputs() {
            let measure = !self.draft_view.is_timing();
            let timer = measure.then(|| PassTimer::new(&self.gpu)).flatten();
            self.preview_renderer.render_interactive(
                &self.gpu,
                &inputs.uniforms,
                inputs.cubemap,
                inputs.clouds,
                inputs.weather,
                timer.as_ref(),
            );
            if measure {
                let frame = match timer {
                    Some(timer) => SubmittedWork::timed(timer),
                    None => SubmittedWork::new(&self.gpu.queue),
                };
                self.draft_view.frame_submitted(drawing, frame);
            }
            #[cfg(target_arch = "wasm32")]
            self.gpu
                .queue
                .on_submitted_work_done(crate::web::hide_loading);
        }
        self.needs_render = false;
    }

    /// Compiles the shader of the chosen view in the background. False while
    /// there is nothing to draw it with; the last picture stays until then.
    fn compile_shaders(&mut self, ctx: &egui::Context) -> bool {
        self.sync_cloud_synthesis();
        let compiled = self
            .preview_renderer
            .compile_for(&self.gpu, &self.build_uniforms());
        if compiled != self.compiled {
            self.compiled = compiled;
            self.needs_render = true;
        }
        if compiled != Compiled::Everything {
            ctx.request_repaint_after(COMPILE_POLL);
            // The app says itself what compiles, once the browser has caught up
            // with the smaller shaders and shows its frames.
            #[cfg(target_arch = "wasm32")]
            self.gpu
                .queue
                .on_submitted_work_done(crate::web::hide_loading);
        }
        compiled != Compiled::Nothing
    }

    /// Draws the viewport when it is out of date: lighter while the user moves
    /// the view on a slow GPU, then again at full size once it has settled.
    fn draw_viewport(&mut self, ctx: &egui::Context) {
        if self.draft_view.is_timing() || self.terrain_detail.is_busy() {
            // Natively the work's completion only arrives through a poll. A
            // lost device reports through its own handler.
            let _ = self.gpu.device.poll(wgpu::PollType::Poll);
        }
        if !self.compile_shaders(ctx) {
            return;
        }
        let moving = ctx.input(|i| {
            i.pointer.any_down()
                || i.smooth_scroll_delta != egui::Vec2::ZERO
                || !i.keys_down.is_empty()
        });
        let now = web_time::Instant::now();
        if let Some(drawing) = self.draft_view.next(now, self.needs_render, moving) {
            self.render_preview(drawing);
        }
        if let Some(rest) = self.draft_view.settles_in(now) {
            ctx.request_repaint_after(rest);
        }
        if self.draft_view.is_timing() {
            ctx.request_repaint();
        }
        self.refine_terrain(ctx);
    }

    /// Requests fine terrain for the part in view, once the view is not a
    /// draft and the terrain has its final shape.
    fn refine_terrain(&mut self, ctx: &egui::Context) {
        self.terrain_detail.poll();
        if self.turntable.is_some() {
            // Its frames look at every side of the planet, which no set of
            // tiles covers evenly.
            self.preview_renderer.set_detail(None);
            return;
        }
        let uniforms = self.build_uniforms();
        let hidden = uniforms.giant.envelope >= 1.0;
        if !hidden
            && self
                .draft_view
                .settles_in(web_time::Instant::now())
                .is_none()
            && !self.terrain_is_eroding()
        {
            let view = DetailView::new(&uniforms, self.viewport_render_size);
            if self.terrain_detail.update(&self.gpu, view) {
                self.needs_render = true;
            }
        }
        self.preview_renderer
            .set_detail(self.terrain_detail.bindings());
        if self.needs_render || self.terrain_detail.is_busy() {
            ctx.request_repaint();
        }
    }

    /// The export releases the preview's weather, so there is nothing
    /// complete to photograph until it ends.
    fn can_save_image(&self) -> bool {
        self.cached_cubemap_view.is_some()
            && self.compiled == Compiled::Everything
            && self.export_handle.is_none()
            && self.image_job.is_none()
            && !self.gpu_failed.load(Ordering::Relaxed)
    }

    /// Save the viewport as a PNG, at least [`SAVED_IMAGE_SIZE`] pixels
    /// square. Desktop: into a file chosen in a dialog; browser: a download.
    fn save_image(&mut self, ctx: &egui::Context) {
        if !self.can_save_image() {
            return;
        }
        let name = std::path::PathBuf::from(planet_file::default_filename(&self.planet_name))
            .with_extension("png");
        #[cfg(target_arch = "wasm32")]
        let path = name;
        #[cfg(not(target_arch = "wasm32"))]
        let path = {
            let mut dialog = rfd::FileDialog::new()
                .set_file_name(name.to_string_lossy())
                .add_filter("PNG image", &["png"]);
            if let Some(dir) = self.last_file_path.as_ref().and_then(|p| p.parent()) {
                dialog = dialog.set_directory(dir);
            }
            let Some(mut path) = dialog.save_file() else {
                return; // dialog cancelled
            };
            if path
                .extension()
                .is_none_or(|e| !e.eq_ignore_ascii_case("png"))
            {
                path.as_mut_os_string().push(".png");
            }
            path
        };
        self.sync_cloud_synthesis();
        let size = self.viewport_render_size.max(SAVED_IMAGE_SIZE);
        let Some(inputs) = self.preview_inputs() else {
            return;
        };
        let pixels = self.preview_renderer.capture(
            &self.gpu,
            &inputs.uniforms,
            inputs.cubemap,
            inputs.clouds,
            inputs.weather,
            size,
        );
        let png = Pending::spawn(ctx, async move { encode_png(&pixels.await?, size) });
        self.image_job = Some(ImageJob { path, png });
        ctx.request_repaint();
    }

    fn poll_image_job(&mut self) {
        let Some(result) = self.image_job.as_ref().and_then(|job| job.png.take()) else {
            return;
        };
        let Some(ImageJob { path, .. }) = self.image_job.take() else {
            return;
        };
        match result.and_then(|png| store_file(&path, "image/png", &png)) {
            Ok(()) => self.set_file_msg(true, format!("saved {}", path.display())),
            Err(e) => self.set_file_msg(false, format!("image not saved: {e}")),
        }
    }

    /// Terrain, erosion or weather is still on its way to the preview.
    fn planet_is_building(&self) -> bool {
        self.needs_terrain
            || self.terrain_pending
            || self.gpu_job_in_flight()
            || self.terrain_is_eroding()
            || self.cached_cubemap_view.is_none()
            || self.weather.as_ref().is_none_or(WeatherLifecycle::is_busy)
    }

    fn can_start_turntable(&self) -> bool {
        self.turntable.is_none()
            && self.export_handle.is_none()
            && !self.planet_is_building()
            && self.compiled == Compiled::Everything
            && !self.gpu_failed.load(Ordering::Relaxed)
    }

    fn start_turntable(&mut self, ctx: &egui::Context) {
        if !self.can_start_turntable() {
            return;
        }
        self.sync_cloud_synthesis();
        match Turntable::start(
            &self.export_root(),
            self.collect_settings(),
            self.build_uniforms(),
            self.turntable_frames,
            self.turntable_size,
        ) {
            Ok(turntable) => {
                self.turntable = Some(turntable);
                self.turntable_result = None;
                ctx.request_repaint();
            }
            Err(error) => {
                self.turntable_result = Some((false, format!("Turntable not started: {error}")));
            }
        }
    }

    fn stop_turntable(&mut self, reason: &str) {
        if let Some(turntable) = self.turntable.take() {
            turntable.discard();
            self.turntable_result = Some((false, format!("Turntable stopped: {reason}")));
        }
    }

    /// Takes the running turntable one frame further.
    fn poll_turntable(&mut self, ctx: &egui::Context) {
        let Some(turntable) = self.turntable.as_ref() else {
            return;
        };
        if self.planet_is_building() || !same_planet(&turntable.planet, &self.collect_settings()) {
            self.stop_turntable("the planet changed.");
            return;
        }
        match self.advance_turntable(ctx) {
            Ok(false) => {}
            Ok(true) => self.finish_turntable(),
            Err(error) => self.stop_turntable(&error),
        }
    }

    /// Stores the frame that has arrived and draws the next one. True once
    /// every frame is stored.
    fn advance_turntable(&mut self, ctx: &egui::Context) -> Result<bool, String> {
        let Some(turntable) = self.turntable.as_mut() else {
            return Ok(false);
        };
        if let Some(frame) = &turntable.frame {
            let Some(png) = frame.take() else {
                return Ok(false); // the browser repaints when it arrives
            };
            turntable.frame = None;
            turntable.write_frame(&png?).map_err(|e| e.to_string())?;
        }
        if turntable.is_finished() {
            return Ok(true);
        }
        let size = turntable.size;
        let uniforms = turntable.next_uniforms();
        let inputs = self
            .preview_inputs_with(uniforms)
            .ok_or("there is no terrain to show.")?;
        let pixels = self.preview_renderer.capture(
            &self.gpu,
            &inputs.uniforms,
            inputs.cubemap,
            inputs.clouds,
            inputs.weather,
            size,
        );
        let frame = Pending::spawn(ctx, async move { encode_png(&pixels.await?, size) });
        if let Some(turntable) = self.turntable.as_mut() {
            turntable.frame = Some(frame);
        }
        ctx.request_repaint();
        Ok(false)
    }

    fn finish_turntable(&mut self) {
        let Some(turntable) = self.turntable.take() else {
            return;
        };
        #[cfg(target_arch = "wasm32")]
        let saved = {
            let name = turntable
                .folder
                .file_name()
                .map(|name| name.to_string_lossy().into_owned())
                .unwrap_or_default();
            crate::web::download_export(&turntable.folder, &name).map(|()| format!("{name}.zip"))
        };
        #[cfg(not(target_arch = "wasm32"))]
        let saved: Result<String, String> = Ok(turntable.folder.display().to_string());
        // Also in the top bar: the turntable section may be scrolled away.
        match &saved {
            Ok(place) => self.set_file_msg(true, format!("saved turntable {place}")),
            Err(_) => self.set_file_msg(false, "turntable not saved".into()),
        }
        self.turntable_result = Some(match saved {
            Ok(place) => (true, format!("{} frames: {place}", turntable.frames)),
            Err(error) => (false, format!("Turntable download failed: {error}")),
        });
    }

    fn request_weather(&mut self, ocean_level: f32) {
        if self.weather.is_none() {
            self.weather = Some(WeatherLifecycle::new(
                &self.weather_pipeline,
                &self.gpu,
                DEFAULT_WEATHER_RESOLUTION,
            ));
        }
        let resolution = self
            .weather
            .as_ref()
            .expect("weather lifecycle is created above")
            .front()
            .resolution;
        let snapshot = self.weather_snapshot(resolution, ocean_level);
        self.weather
            .as_mut()
            .expect("weather lifecycle is created above")
            .request(snapshot);
    }

    fn weather_snapshot(&self, resolution: u32, ocean_level: f32) -> WeatherSnapshot {
        scene::weather_snapshot(
            &self.collect_settings(),
            &self.derived,
            resolution,
            ocean_level,
        )
    }

    fn invalidate_weather(&mut self) {
        let ocean_level = self.ocean_level();
        self.request_weather(ocean_level);
        self.needs_render = true;
    }

    fn dispatch_weather(&mut self) {
        let Some(terrain) = self.weather_terrain.as_ref() else {
            return;
        };
        let Some(dynamics) = self.dynamics.as_ref() else {
            return;
        };
        let Some(weather) = self.weather.as_mut() else {
            return;
        };
        let Some((revision, snapshot)) = weather.next_submission() else {
            return;
        };
        // Weather controls and completed erosion must use the matching wind field.
        self.wind_pipeline.generate_gpu(
            &self.gpu,
            terrain,
            dynamics,
            snapshot.seed,
            snapshot.ocean_level,
            snapshot.axial_tilt_rad,
            snapshot.season,
            earth_relative_rotation_rate(snapshot.rotation_rate_rad_s),
            snapshot.base_temp_c,
            snapshot.surface_pressure_bar,
            snapshot.wind_scale,
        );
        self.weather_pipeline
            .generate(&self.gpu, snapshot, terrain, dynamics, weather.back());
        weather.mark_submitted(&self.gpu.queue, revision);
        // The wind that draws out the clouds is already the new one.
        self.preview_renderer.clouds_changed();
    }

    fn poll_weather(&mut self) -> bool {
        let _ = self.gpu.device.poll(wgpu::PollType::Poll);
        if self.weather.as_mut().is_some_and(WeatherLifecycle::poll) {
            self.preview_renderer.clouds_changed();
            self.needs_render = true;
        }
        self.dispatch_weather();
        self.weather.as_ref().is_some_and(WeatherLifecycle::is_busy)
    }

    fn update_derived(&mut self) {
        self.derived = DerivedProperties::from_params_with(&self.params, &self.surface);
    }

    fn ocean_level(&self) -> f32 {
        scene::sea_level(&self.derived, self.water_loss)
    }

    /// Folder the export writes `<planet_name>/` into.
    fn export_root(&self) -> std::path::PathBuf {
        self.export_dir
            .clone()
            .unwrap_or_else(|| std::env::current_dir().unwrap_or_default().join("output"))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn pick_export_dir(&mut self) {
        let mut dialog = rfd::FileDialog::new().set_title("Export folder");
        let start = self.export_root();
        if start.is_dir() {
            dialog = dialog.set_directory(start);
        }
        if let Some(dir) = dialog.pick_folder() {
            self.export_dir = Some(dir);
        }
    }

    fn start_export(&mut self) {
        // Capture authored weather inputs at click time. Presentation-only controls are
        // deliberately absent from WeatherSnapshot, so later visibility/opacity edits
        // cannot change this export.
        let weather = self.weather_snapshot(
            self.weather
                .as_ref()
                .map_or(DEFAULT_WEATHER_RESOLUTION, |weather| {
                    weather.front().resolution
                }),
            self.ocean_level(),
        );
        let output_dir = self.export_root();
        self.export_destination = if cfg!(target_arch = "wasm32") {
            format!("{}.zip", self.planet_name)
        } else {
            output_dir.join(&self.planet_name).display().to_string()
        };
        self.export_layers = self
            .export_layer_flags()
            .iter()
            .zip(EXPORT_LAYERS)
            .filter_map(|(enabled, (_, file))| enabled.then_some(*file))
            .collect::<Vec<_>>()
            .join(", ");
        let config = ExportConfig {
            face_resolution: self.export_resolution,
            tile_size: export::TILE_SIZE,
            output_dir,
            planet_name: self.planet_name.clone(),
            erosion_iterations: if self.show_erosion {
                self.erosion_iterations
            } else {
                0
            },
            river_valleys: self.river_valleys,
            glaciers: self.glaciers,
            layers: ExportLayers {
                height: self.export_height,
                albedo: self.export_albedo,
                ao: self.export_ao,
                normals: self.export_normals,
                roughness: self.export_roughness,
                water_mask: self.export_water_mask,
                clouds: self.export_clouds,
                emission: self.export_emission,
                cloud_reconstruction: self.export_cloud_reconstruction,
                cloud_drivers: self.export_cloud_drivers,
            },
            weather,
            night_lights: self.night_lights,
            albedo_ao: (self.export_albedo && self.export_bake_ao)
                .then_some(self.export_bake_ao_strength),
            cloud_thin_lift: self.cloud_thin_lift,
            cloud_synthesis: self.cloud_synthesis,
            storm_intensity: self.storm_intensity,
            lava_glow: self.lava_glow,
            star_direction: crate::scene::star_direction(&self.collect_settings()),
        };

        let terrain_params = self.terrain_params();

        let handle = export::spawn_export(
            Arc::clone(&self.gpu),
            config,
            self.params.clone(),
            self.derived.clone(),
            self.continental_scale,
            self.water_loss,
            terrain_params,
        );

        self.export_handle = Some(handle);
        // Free preview-side GPU memory for the export's footprint: height
        // view, wind dynamics, and weather cubemaps. The CPU terrain stays;
        // restore_preview_after_export rebuilds these when the export finishes.
        self.cached_cubemap_view = None;
        self.terrain_detail.release(&self.gpu);
        self.preview_renderer.set_detail(None);
        self.weather = None;
        self.dynamics = None;
        self.export_status = format!(
            "Starting export to {} (layers: {}).",
            self.export_destination, self.export_layers
        );
        self.export_progress = 0.0;
        self.export_steps.clear();
        self.export_step = 0;
        self.export_step_fraction = 0.0;
        self.export_started = Some(web_time::Instant::now());
        self.export_eta = None;
        self.export_done_ok = false;
    }

    fn poll_export(&mut self) {
        // Interactive export shares eframe's device and queue. Poll that shared device
        // from the update loop so async export readbacks progress without creating a
        // competing standalone context.
        let _ = self.gpu.device.poll(wgpu::PollType::Poll);
        let mut finished = false;
        #[cfg(target_arch = "wasm32")]
        let output_root = self.export_root();
        if let Some(ref handle) = self.export_handle {
            while let Ok(progress) = handle.progress_rx.try_recv() {
                match progress {
                    ExportProgress::Plan(steps) => {
                        self.export_steps = steps.into_iter().map(|step| step.label).collect();
                    }
                    ExportProgress::Progress {
                        message,
                        fraction,
                        step,
                        step_fraction,
                    } => {
                        self.export_status = message;
                        self.export_progress = fraction;
                        self.export_step = step;
                        self.export_step_fraction = step_fraction;
                    }
                    ExportProgress::Complete => {
                        #[cfg(target_arch = "wasm32")]
                        if let Err(error) =
                            crate::web::download_export(&output_root, &self.planet_name)
                        {
                            self.gpu_error = Some(format!("Export download failed: {error}"));
                        }
                        self.export_status = format!(
                            "Export complete: wrote {} (layers: {}).",
                            self.export_destination, self.export_layers
                        );
                        self.export_progress = 1.0;
                        self.export_step = self.export_steps.len();
                        self.export_done_ok = true;
                        finished = true;
                    }
                    ExportProgress::Error(e) => {
                        // Drop the layers finished so far; they only exist in memory.
                        #[cfg(target_arch = "wasm32")]
                        let _ = crate::storage::remove_dir_all(&output_root);
                        self.export_status = if e == "Cancelled" {
                            format!(
                                "Export cancelled for {} (layers: {}). Recovery: adjust settings and retry.",
                                self.export_destination, self.export_layers
                            )
                        } else {
                            format!(
                                "Export failed for {} (layers: {}). {e} Recovery: check disk space or GPU, then retry.",
                                self.export_destination, self.export_layers
                            )
                        };
                        self.export_progress = 0.0;
                        self.export_done_ok = false;
                        self.gpu_error = Some(self.export_status.clone());
                        finished = true;
                    }
                }
            }
        }
        if finished {
            self.export_handle = None;
            self.export_started = None;
            self.export_eta = None;
            self.restore_preview_after_export();
        } else {
            self.update_export_eta();
        }
    }

    /// Blends each frame's raw estimate into the shown one so the countdown
    /// stays steady while step weights over- or under-shoot.
    fn update_export_eta(&mut self) {
        let Some(started) = self.export_started else {
            return;
        };
        let now = web_time::Instant::now();
        let raw = export::estimate_remaining(started.elapsed(), self.export_progress);
        self.export_eta = match (raw, self.export_eta) {
            (Some(raw), Some((shown, at))) => {
                let carried = shown.saturating_sub(now - at);
                Some((carried.mul_f32(0.9) + raw.mul_f32(0.1), now))
            }
            (raw, _) => raw.map(|raw| (raw, now)),
        };
    }

    /// `~3m 05s left`, or `estimating…` until there is enough progress.
    fn export_eta_text(&self) -> String {
        match self.export_eta {
            Some((eta, _)) => format!("~{} left", export::format_duration(eta)),
            None => "estimating…".into(),
        }
    }

    /// Rebuild the preview GPU resources that `start_export` released. Terrain
    /// compute is skipped: the CPU terrain is unchanged, so only the height
    /// view, wind dynamics, and weather spinup need rebuilding. No-op when a
    /// full regeneration or progressive erosion will rebuild the views itself.
    fn restore_preview_after_export(&mut self) {
        if self.gpu_failed.load(Ordering::Relaxed)
            || self.needs_terrain
            || self.terrain_pending
            || self.terrain_is_eroding()
        {
            return;
        }
        let Some(terrain) = self.weather_terrain.as_ref() else {
            return;
        };
        self.cached_cubemap_view = Some(self.preview_renderer.upload_terrain(&self.gpu, terrain));
        let cloud_res = (self.preview_resolution / 2).max(192);
        if self.dynamics.as_ref().map(|d| d.resolution) != Some(cloud_res) {
            let ocean_level = self.ocean_level();
            self.dynamics = Some(self.wind_pipeline.create_textures(
                &self.gpu,
                cloud_res,
                terrain,
                ocean_level,
            ));
        }
        self.request_weather(self.ocean_level());
        self.dispatch_weather();
        self.needs_render = true;
    }

    fn reset_preview(&mut self) {
        self.rot = IDENTITY3;
        self.zoom = 1.0;
        self.pan = [0.0, 0.0];
        self.camera_height = camera::FAR;
        self.needs_render = true;
    }

    /// Apply a view-space rotation: tilt by `pitch` about the viewer's
    /// horizontal axis and yaw by `yaw` about the viewer's vertical axis,
    /// composed onto the current orientation (pre-multiply). No Euler clamp —
    /// the accumulated matrix has no gimbal singularity; RESET VIEW returns
    /// to identity.
    fn apply_view_rotation(&mut self, pitch: f32, yaw: f32) {
        if pitch == 0.0 && yaw == 0.0 {
            return;
        }
        let d = rot3_view_delta(pitch, yaw);
        self.rot = rot3_orthonormalize(&rot3_mul(&d, &self.rot));
    }

    /// Turns the planet so that the next tropical cyclone faces the viewer.
    fn show_next_storm(&mut self) {
        let count = self.storm_centers.len().max(1);
        let Some(&center) = self.storm_centers.get(self.next_storm % count) else {
            return;
        };
        self.next_storm = (self.next_storm + 1) % count;
        self.rot = rot3_facing(center);
        self.pan = [0.0, 0.0];
        self.needs_render = true;
    }

    /// Below Storm count: how many storms there are, or why there are none.
    fn storm_status(&mut self, ui: &mut egui::Ui) {
        if self.derived.envelope >= 0.5 {
            return;
        }
        let Some((snapshot, structure, _)) = self.cloud_synthesis_key else {
            return;
        };
        let obstacle = match storm_obstacle(&snapshot) {
            _ if snapshot.coverage <= 0.0 => Some("No storms: Coverage is 0"),
            _ if structure <= 0.0 => Some("No storms: Structure is 0"),
            Some(StormObstacle::ColdSea) => Some("No storms: the sea is too cold"),
            Some(StormObstacle::DryAir) => Some("No storms: the air is too dry"),
            Some(StormObstacle::ThickAir) => Some("No storms: the air is too thick"),
            None if self.storm_centers.is_empty() => Some("No storms: no open warm sea"),
            None => None,
        };
        widgets::control_line(ui, |ui| {
            if let Some(obstacle) = obstacle {
                widgets::dim(ui, obstacle);
                return;
            }
            if ui
                .small_button(RichText::new("SHOW NEXT").color(theme::TEXT_DIM))
                .on_hover_text("Turn the planet to the next storm")
                .clicked()
            {
                self.show_next_storm();
            }
            let (found, wanted) = (self.storm_centers.len(), snapshot.storm_count as usize);
            if found < wanted {
                widgets::dim(ui, &format!("room for {found} of {wanted}"));
            }
        });
    }

    fn handle_keyboard_shortcuts(&mut self, ctx: &egui::Context) {
        if ctx.wants_keyboard_input() {
            return;
        }
        let (
            randomize_seed,
            reset,
            save,
            quick_save,
            incremental_save,
            load,
            left,
            right,
            up,
            down,
            zoom_in,
            zoom_out,
            help,
            escape,
            undo,
            redo,
            image,
            link,
        ) = ctx.input(|input| {
            use egui::Key;
            // Modifiers of the key press itself: after a slow frame the
            // input state already shows them released.
            let pressed = |wanted: Key, ctrl: bool, shift: Option<bool>| {
                input.events.iter().any(|event| {
                    matches!(event, egui::Event::Key { key, pressed: true, modifiers, .. }
                        if *key == wanted
                            && (modifiers.ctrl || modifiers.command) == ctrl
                            && shift.is_none_or(|shift| modifiers.shift == shift))
                })
            };
            (
                pressed(Key::N, false, None),
                pressed(Key::R, false, None),
                pressed(Key::S, false, None),
                pressed(Key::S, true, Some(false)),
                pressed(Key::S, true, Some(true)),
                pressed(Key::L, false, None),
                input.key_pressed(Key::ArrowLeft),
                input.key_pressed(Key::ArrowRight),
                input.key_pressed(Key::ArrowUp),
                input.key_pressed(Key::ArrowDown),
                input.key_pressed(Key::Plus) || input.key_pressed(Key::Equals),
                input.key_pressed(Key::Minus),
                input.key_pressed(Key::F1)
                    || input.key_pressed(Key::Questionmark)
                    || pressed(Key::Slash, false, Some(true)),
                input.key_pressed(Key::Escape),
                pressed(Key::Z, true, Some(false)),
                pressed(Key::Z, true, Some(true)) || pressed(Key::Y, true, None),
                pressed(Key::P, false, None),
                pressed(Key::C, false, None),
            )
        });

        if help {
            self.show_help = !self.show_help;
        }
        if escape && self.show_help {
            self.show_help = false;
        }
        if undo {
            self.undo();
        }
        if redo {
            self.redo();
        }
        if image {
            self.save_image(ctx);
        }
        if link {
            self.copy_link(ctx);
        }
        if randomize_seed {
            self.params.seed = rand_seed();
            self.planet_name = format!("planet_{}", self.params.seed);
            self.update_derived();
            self.needs_terrain = true;
        }
        if reset {
            self.reset_preview();
        }
        if save {
            self.save_planet_file(ctx);
        }
        if quick_save {
            self.quick_save(ctx);
        }
        if incremental_save {
            self.incremental_save(ctx);
        }
        if load {
            self.load_planet_file(ctx);
        }
        let rotation_step = 0.1;
        self.apply_view_rotation(
            rotation_step * (down as i8 - up as i8) as f32,
            rotation_step * (left as i8 - right as i8) as f32,
        );
        if left || right || up || down {
            self.needs_render = true;
        }
        if zoom_in || zoom_out {
            self.zoom = (self.zoom * if zoom_in { 1.1 } else { 1.0 / 1.1 }).clamp(0.1, 20.0);
            self.needs_render = true;
        }
    }
}

// ============================================================================
// UI shell — instrument panel.
// Layout: top bar / tabbed left rail / viewport (header + HUD) / right
// inspector / bottom status line. Design lineage and rationale:
// docs/plans/2026-09-05-001-feat-ui-redesign-instrument-panel-plan.md
// ============================================================================

use crate::ui::theme;
use crate::ui::widgets::{self, Param};
use eframe::egui::RichText;

/// Distances from the star to choose from, in AU.
const NEAREST_AU: f32 = 0.005;
const FARTHEST_AU: f32 = 50.0;

#[derive(Clone, Copy, PartialEq)]
enum ViewGroup {
    Shaded,
    Maps,
    Debug,
}

/// Single source of truth for viewport view modes: drives the header chips,
/// the HUD badge, and debug texture-slot selection. Adding a map = one row.
struct ViewMode {
    id: u32,
    label: &'static str,
    group: ViewGroup,
}

const VIEW_MODES: &[ViewMode] = &[
    ViewMode {
        id: 0,
        label: "ALL",
        group: ViewGroup::Shaded,
    },
    ViewMode {
        id: 1,
        label: "HEIGHT",
        group: ViewGroup::Maps,
    },
    ViewMode {
        id: 7,
        label: "ROUGHNESS",
        group: ViewGroup::Maps,
    },
    ViewMode {
        id: 9,
        label: "CLOUDS",
        group: ViewGroup::Maps,
    },
    ViewMode {
        id: 20,
        label: "CLOUD DENSITY",
        group: ViewGroup::Maps,
    },
    ViewMode {
        id: 21,
        label: "CLOUD HEIGHT",
        group: ViewGroup::Maps,
    },
    ViewMode {
        id: 10,
        label: "EMISSION",
        group: ViewGroup::Maps,
    },
    ViewMode {
        id: 13,
        label: "NORMALS",
        group: ViewGroup::Maps,
    },
    ViewMode {
        id: 8,
        label: "AO",
        group: ViewGroup::Debug,
    },
    ViewMode {
        id: 6,
        label: "PLATES",
        group: ViewGroup::Debug,
    },
    ViewMode {
        id: 22,
        label: "GEOLOGY",
        group: ViewGroup::Debug,
    },
    ViewMode {
        id: 2,
        label: "TEMP",
        group: ViewGroup::Debug,
    },
    ViewMode {
        id: 3,
        label: "MOISTURE",
        group: ViewGroup::Debug,
    },
    ViewMode {
        id: 4,
        label: "BIOME",
        group: ViewGroup::Debug,
    },
    ViewMode {
        id: 5,
        label: "OCEAN/ICE",
        group: ViewGroup::Debug,
    },
    ViewMode {
        id: 11,
        label: "BOUNDARY",
        group: ViewGroup::Debug,
    },
    ViewMode {
        id: 12,
        label: "SNOW",
        group: ViewGroup::Debug,
    },
    ViewMode {
        id: 14,
        label: "WIND",
        group: ViewGroup::Debug,
    },
    ViewMode {
        id: 15,
        label: "CURRENTS",
        group: ViewGroup::Debug,
    },
    ViewMode {
        id: 16,
        label: "CONTINENTALITY",
        group: ViewGroup::Debug,
    },
    ViewMode {
        id: 17,
        label: "PRESSURE",
        group: ViewGroup::Debug,
    },
];

/// Surface pressure for the inspector, from Venus-like bars to a vacuum.
fn format_pressure(bar: f32) -> String {
    if bar >= 0.1 {
        format!("{bar:.2} bar")
    } else if bar >= 1.0e-4 {
        format!("{:.1} mbar", bar * 1000.0)
    } else {
        "vacuum".to_owned()
    }
}

fn view_mode_info(id: u32) -> &'static ViewMode {
    VIEW_MODES
        .iter()
        .find(|v| v.id == id)
        .unwrap_or(&VIEW_MODES[0])
}

fn view_opts(group: ViewGroup) -> Vec<(u32, &'static str)> {
    VIEW_MODES
        .iter()
        .filter(|v| v.group == group)
        .map(|v| (v.id, v.label))
        .collect()
}

/// Single source of truth for export layers: drives the checklist and the
/// summary string. Order must match `export_layer_flags`.
const EXPORT_LAYERS: &[(&str, &str)] = &[
    ("Albedo", "albedo.png"),
    ("Ambient occlusion", "ao.png"),
    ("Roughness", "roughness.png"),
    ("Clouds", "density + height EXR"),
    ("Height", "height.exr"),
    ("Emission", "emission.exr"),
    ("Water mask", "water_mask.png"),
    ("Normals", "normal.exr"),
];

/// eframe storage key for the remembered export folder.
const EXPORT_DIR_KEY: &str = "export_dir";
/// eframe storage key for the choice between simple and advanced controls.
const ADVANCED_CONTROLS_KEY: &str = "advanced_controls";

/// Steps of the preview's quality: cube face size of its terrain, in pixels.
/// Winds use half of it. Zooming in stays sharp at every step
/// (`terrain_detail`), so the globe looks nearly the same at all of them, and a
/// size above 1024 only costs time.
const PREVIEW_QUALITIES: [(u32, &str); 3] = [
    (512, "LOW"),
    (crate::preview::DEFAULT_PREVIEW_SIZE, "MEDIUM"),
    (1024, "HIGH"),
];

const TABS: [&str; 5] = ["PLANET", "TERRAIN", "CLIMATE", "LOOK", "RENDER"];

impl PlanetGenApp {
    fn export_layer_flags(&self) -> [bool; EXPORT_LAYERS.len()] {
        [
            self.export_albedo,
            self.export_ao,
            self.export_roughness,
            self.export_clouds,
            self.export_height,
            self.export_emission,
            self.export_water_mask,
            self.export_normals,
        ]
    }

    fn apply_preset(&mut self, name: &str) {
        let mut file = self.collect_settings();
        presets::apply(&mut file, name);
        self.apply_settings(&file);
    }

    // ---- Save / load ------------------------------------------------------

    /// Snapshot every user-settable generation parameter into a planet file.
    fn collect_settings(&self) -> PlanetFile {
        PlanetFile {
            format: planet_file::FILE_FORMAT.to_owned(),
            version: planet_file::FILE_VERSION,
            star_distance_au: self.params.star_distance_au,
            star_temperature_k: self.params.star.temperature_k,
            star_radius: self.params.star.radius,
            star_color_temp: None,
            mass_earth: self.params.mass_earth,
            metallicity: self.params.metallicity,
            axial_tilt_deg: self.params.axial_tilt_deg,
            rotation_period_h: self.params.rotation_period_h,
            seed: self.params.seed,
            continental_scale: self.continental_scale,
            water_loss: self.water_loss,
            climate_moisture: self.climate_moisture,
            season: self.season,
            erosion_iterations: self.erosion_iterations,
            light_azimuth: self.light_azimuth,
            light_elevation: self.light_elevation,
            exposure: self.exposure,
            lens_glare: self.lens_glare,
            height_scale: self.height_scale,
            show_atmosphere: self.show_atmosphere,
            show_ao: self.show_ao,
            show_water: self.show_water,
            show_ice: self.show_ice,
            show_biomes: self.show_biomes,
            show_clouds: self.show_clouds,
            show_cloud_shadows: self.show_cloud_shadows,
            show_wind_effects: self.show_wind_effects,
            show_cities: self.show_cities,
            show_erosion: self.show_erosion,
            mountain_scale: self.mountain_scale,
            boundary_width: self.boundary_width,
            warp_strength: self.warp_strength,
            detail_scale: self.detail_scale,
            age_override: self.age_override,
            num_plates_override: self.num_plates_override,
            num_continents: self.num_continents,
            continent_size_variety: self.continent_size_variety,
            mantle_flow: self.mantle_flow,
            geologic_time_myr: self.geologic_time_myr,
            river_valleys: self.river_valleys,
            glaciers: self.glaciers,
            pressure_override: self.surface.pressure_bar,
            tectonics_override: self.surface.tectonics,
            crater_age_override: self.surface.crater_age_gyr,
            mare_override: self.surface.mare_flooding,
            volcanism_override: self.surface.shield_volcanism,
            dichotomy: self.surface.dichotomy,
            dust_override: self.surface.dust,
            envelope_override: self.surface.envelope,
            ice_override: self.surface.ice_crust,
            gases: self.surface.gases,
            cloud_coverage: self.cloud_coverage,
            cloud_seed: self.cloud_seed,
            cloud_opacity: self.cloud_opacity,
            cloud_detail: self.cloud_detail,
            cloud_thin_lift: self.cloud_thin_lift,
            cloud_synthesis: self.cloud_synthesis,
            wind_scale: self.wind_scale,
            lava_glow: self.lava_glow,
            ring_inner: self.ring_inner,
            ring_outer: self.ring_outer,
            ring_tilt: self.ring_tilt,
            ring_opacity: self.ring_opacity,
            storm_count: self.storm_count,
            storm_size: self.storm_size,
            storm_intensity: self.storm_intensity,
            aurora: self.aurora,
            high_layers: self.high_layers,
            night_lights: self.night_lights,
            haze: self.haze,
            haze_tint: self.haze_tint,
            city_light_hue: self.city_light_hue,
            view_mode: self.view_mode,
            rot: self.rot,
            zoom: self.zoom,
            pan: self.pan,
            camera_height: self.camera_height,
            planet_name: self.planet_name.clone(),
        }
    }

    /// Apply a loaded planet file. Mirrors the tail of `apply_preset`
    /// (`update_derived` + `needs_terrain`) but deliberately does NOT
    /// recompute `cloud_seed` or `planet_name` from the seed — both are
    /// restored verbatim from the file. Weather rebuild rides the existing
    /// two-frame defer inside `regenerate_terrain()`.
    fn apply_settings(&mut self, file: &PlanetFile) {
        self.params = scene::planet_params(file);
        self.continental_scale = file.continental_scale;
        self.water_loss = file.water_loss;
        self.climate_moisture = file.climate_moisture;
        self.season = file.season;
        self.erosion_iterations = file.erosion_iterations;
        self.light_azimuth = file.light_azimuth;
        self.light_elevation = file.light_elevation;
        self.exposure = file.exposure;
        self.lens_glare = file.lens_glare;
        self.height_scale = file.height_scale;
        self.show_atmosphere = file.show_atmosphere;
        self.show_ao = file.show_ao;
        self.show_water = file.show_water;
        self.show_ice = file.show_ice;
        self.show_biomes = file.show_biomes;
        self.show_clouds = file.show_clouds;
        self.show_cloud_shadows = file.show_cloud_shadows;
        self.show_wind_effects = file.show_wind_effects;
        self.show_cities = file.show_cities;
        self.show_erosion = file.show_erosion;
        self.mountain_scale = file.mountain_scale;
        self.boundary_width = file.boundary_width;
        self.warp_strength = file.warp_strength;
        self.detail_scale = file.detail_scale;
        self.age_override = file.age_override;
        self.num_plates_override = file.num_plates_override;
        self.num_continents = file.num_continents;
        self.continent_size_variety = file.continent_size_variety;
        self.river_valleys = file.river_valleys;
        self.glaciers = file.glaciers;
        self.mantle_flow = file.mantle_flow;
        self.geologic_time_myr = file
            .geologic_time_myr
            .clamp(0.0, crate::tectonic_history::MAX_GEOLOGIC_TIME_MYR);
        self.surface = scene::surface_overrides(file);
        self.cloud_coverage = file.cloud_coverage;
        self.cloud_seed = file.cloud_seed;
        self.cloud_opacity = file.cloud_opacity;
        self.cloud_detail = file.cloud_detail;
        self.cloud_thin_lift = file.cloud_thin_lift.clamp(0.0, 1.0);
        self.cloud_synthesis = file.cloud_synthesis.clamp(0.0, 1.0);
        self.wind_scale = file.wind_scale;
        self.lava_glow = file.lava_glow;
        self.ring_inner = file.ring_inner;
        self.ring_outer = file.ring_outer;
        self.ring_tilt = file.ring_tilt;
        self.ring_opacity = file.ring_opacity;
        self.storm_count = file.storm_count;
        self.storm_size = file.storm_size;
        self.storm_intensity = file.storm_intensity.clamp(0.0, 1.0);
        self.aurora = file.aurora;
        self.high_layers = file.high_layers;
        self.night_lights = file.night_lights;
        self.haze = file.haze;
        self.haze_tint = file.haze_tint;
        self.city_light_hue = file.city_light_hue;
        self.view_mode = file.view_mode;
        self.rot = file.rot;
        self.zoom = file.zoom;
        self.pan = file.pan;
        self.camera_height = file.camera_height;
        self.planet_name = file.planet_name.clone();
        self.update_derived();
        self.needs_terrain = true;
    }

    fn undo(&mut self) {
        let now = self.collect_settings();
        if let Some(file) = self.history.undo(&now) {
            self.restore_settings(&now, &file);
        }
    }

    fn redo(&mut self) {
        let now = self.collect_settings();
        if let Some(file) = self.history.redo(&now) {
            self.restore_settings(&now, &file);
        }
    }

    /// Goes from the settings `now` to `file`, redoing only the work that
    /// their differences need.
    fn restore_settings(&mut self, now: &PlanetFile, file: &PlanetFile) {
        let terrain_was_due = self.needs_terrain;
        self.apply_settings(file);
        match rebuild_between(now, file) {
            Rebuild::Terrain => {}
            Rebuild::Weather => {
                self.needs_terrain = terrain_was_due;
                self.invalidate_weather();
            }
            Rebuild::View => {
                self.needs_terrain = terrain_was_due;
                self.needs_render = true;
            }
        }
    }

    fn set_file_msg(&mut self, ok: bool, text: String) {
        let until = web_time::Instant::now() + std::time::Duration::from_secs(8);
        self.file_msg = Some((ok, text, until));
    }

    /// Serialize the current configuration and write it to `path`. Reports
    /// success/failure via the top-bar file message; returns true on success.
    /// The file becomes the current file.
    fn write_planet_file(&mut self, path: &std::path::Path) -> bool {
        let file = self.collect_settings();
        let result = serde_json::to_string_pretty(&file)
            .map_err(|e| e.to_string())
            .and_then(|json| store_file(path, "application/json", json.as_bytes()));
        match result {
            Ok(()) => {
                self.set_file_msg(true, format!("saved {}", path.display()));
                self.last_file_path = Some(path.to_path_buf());
                self.saved_settings = Some(file);
                true
            }
            Err(e) => {
                self.set_file_msg(false, format!("save failed: {e}"));
                false
            }
        }
    }

    /// True when the settings differ from the current file (or nothing has
    /// been saved yet). Viewport state counts: the file stores it.
    fn has_unsaved_changes(&self) -> bool {
        self.saved_settings.as_ref() != Some(&self.collect_settings())
    }

    /// Keep the window title on the current file: `abc.002.json • — Planet
    /// Gen 0.2.0`, with `•` while there are unsaved changes.
    fn sync_window_title(&mut self, ctx: &egui::Context) {
        let app = format!("Planet Gen {}", env!("CARGO_PKG_VERSION"));
        let title = match self.last_file_path.as_ref().and_then(|p| p.file_name()) {
            Some(name) => {
                let dirty = if self.has_unsaved_changes() {
                    " •"
                } else {
                    ""
                };
                format!("{}{dirty} — {app}", name.to_string_lossy())
            }
            None => app,
        };
        if title != self.window_title {
            #[cfg(not(target_arch = "wasm32"))]
            ctx.send_viewport_cmd(egui::ViewportCommand::Title(title.clone()));
            #[cfg(target_arch = "wasm32")]
            {
                let _ = ctx;
                crate::web::set_document_title(&title);
            }
            self.window_title = title;
        }
    }

    /// Open the native save dialog (seeded with the last used folder) and
    /// write the current configuration. The chosen path becomes the current
    /// file for Ctrl+S overwrite and incremental saves.
    /// Browser: download the configuration as `<planet>.json`; the browser
    /// decides where it goes (usually the Downloads folder).
    #[cfg(target_arch = "wasm32")]
    fn save_planet_file(&mut self, ctx: &egui::Context) {
        let name = planet_file::default_filename(&self.planet_name);
        self.write_planet_file(std::path::Path::new(&name));
        ctx.request_repaint();
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn save_planet_file(&mut self, ctx: &egui::Context) {
        let default_name = planet_file::default_filename(&self.planet_name);
        let mut dialog = rfd::FileDialog::new()
            .set_file_name(&default_name)
            .add_filter("Planet JSON", &["json"]);
        if let Some(dir) = self.last_file_path.as_ref().and_then(|p| p.parent()) {
            dialog = dialog.set_directory(dir);
        }
        if let Some(mut path) = dialog.save_file() {
            if path.extension().and_then(|e| e.to_str()) != Some("json") {
                path.set_extension("json");
            }
            self.write_planet_file(&path);
        } // dialog cancelled — silent no-op
        ctx.request_repaint();
    }

    /// Ctrl/⌘+S: overwrite the current file directly, no dialog. Falls back
    /// to the save dialog when no file has been saved or loaded yet.
    fn quick_save(&mut self, ctx: &egui::Context) {
        match self.last_file_path.clone() {
            Some(path) => {
                let _ = self.write_planet_file(&path);
            }
            None => self.save_planet_file(ctx),
        }
        ctx.request_repaint();
    }

    /// Ctrl/⌘+Shift+S: save the next version of the current file beside it
    /// and continue on it, e.g. `abc.json` → `abc.001.json`, `abc.001.json` →
    /// `abc.002.json`, `abc_v3.json` → `abc_v4.json` (see
    /// `planet_file::next_version_name`). Never overwrites an existing file.
    /// With no current file, falls back to the save dialog.
    fn incremental_save(&mut self, ctx: &egui::Context) {
        let Some(current) = self.last_file_path.clone() else {
            self.save_planet_file(ctx);
            return;
        };
        let dir = current
            .parent()
            .map(std::path::Path::to_path_buf)
            .unwrap_or_default();
        let current_name = current
            .file_name()
            .map(|n| n.to_string_lossy().into_owned())
            .unwrap_or_else(|| "planet.json".to_owned());
        let listing_dir = if dir.as_os_str().is_empty() {
            std::path::Path::new(".")
        } else {
            dir.as_path()
        };
        let mut existing: Vec<String> = std::fs::read_dir(listing_dir)
            .map(|entries| {
                entries
                    .filter_map(Result::ok)
                    .map(|e| e.file_name().to_string_lossy().into_owned())
                    .collect()
            })
            .unwrap_or_default();
        // A version may appear between listing and writing; step past it.
        for _ in 0..16 {
            let Some(name) =
                planet_file::next_version_name(&current_name, existing.iter().map(String::as_str))
            else {
                break;
            };
            let candidate = dir.join(&name);
            if !candidate.exists() {
                self.write_planet_file(&candidate);
                ctx.request_repaint();
                return;
            }
            existing.push(name);
        }
        self.set_file_msg(
            false,
            format!("incremental save failed: no free version after {current_name}"),
        );
        ctx.request_repaint();
    }

    /// Open the native open dialog (seeded with the last used folder) and load
    /// a planet file. The file is fully parsed and validated before any app
    /// state is assigned (all-or-nothing). A successful load makes that file
    /// the current file for Ctrl+S overwrite.
    /// Browser: pick a planet file with the browser's file picker; it is
    /// applied on a later frame by [`Self::poll_planet_file_pick`].
    #[cfg(target_arch = "wasm32")]
    fn load_planet_file(&mut self, ctx: &egui::Context) {
        if self.planet_file_pick.is_some() {
            return;
        }
        self.planet_file_pick = Some(Pending::spawn(ctx, async {
            let file = rfd::AsyncFileDialog::new()
                .add_filter("Planet JSON", &["json"])
                .pick_file()
                .await?;
            Some((file.file_name(), file.read().await))
        }));
    }

    /// Applies a planet file picked in the browser, all-or-nothing like the
    /// desktop load.
    fn poll_planet_file_pick(&mut self) {
        let Some(picked) = self.planet_file_pick.as_ref().and_then(Pending::take) else {
            return;
        };
        self.planet_file_pick = None;
        let Some((name, bytes)) = picked else {
            return; // picker cancelled
        };
        self.open_planet(std::path::PathBuf::from(name), &bytes);
    }

    /// Applies the planet file `bytes` read from `path`, all-or-nothing, and
    /// makes it the current file. Undo starts over with the opened planet.
    fn open_planet(&mut self, path: std::path::PathBuf, bytes: &[u8]) {
        let file = std::str::from_utf8(bytes)
            .map_err(|_| "not a text file".to_owned())
            .and_then(planet_file::checked_load);
        match file {
            Ok(file) => {
                self.apply_settings(&file);
                self.set_file_msg(true, format!("loaded {}", path.display()));
                self.last_file_path = Some(path);
                // Compare against the app's own view of the file so fields it
                // normalises on load do not read as edits.
                let settings = self.collect_settings();
                self.history = History::new(settings.clone());
                self.saved_settings = Some(settings);
            }
            Err(e) => self.set_file_msg(false, format!("{} not loaded: {e}", path.display())),
        }
    }

    /// Copies a link that opens the planet, as seen now, in a browser.
    fn copy_link(&mut self, ctx: &egui::Context) {
        #[cfg(not(target_arch = "wasm32"))]
        let base = crate::share::BROWSER_URL.to_owned();
        #[cfg(target_arch = "wasm32")]
        let base = crate::web::page_address();
        match crate::share::link(&base, &self.collect_settings()) {
            Ok(link) => {
                ctx.copy_text(link);
                self.set_file_msg(true, "link copied".to_owned());
            }
            Err(e) => self.set_file_msg(false, format!("no link: {e}")),
        }
    }

    /// Opens the planet of the link that led to this page, if it had one.
    /// It has no file, so SAVE asks for a name.
    #[cfg(target_arch = "wasm32")]
    pub fn open_linked_planet(&mut self) {
        match crate::web::address_fragment()
            .as_deref()
            .and_then(crate::share::planet_in_fragment)
        {
            Some(Ok(file)) => {
                self.apply_settings(&file);
                self.history = History::new(self.collect_settings());
            }
            Some(Err(e)) => self.set_file_msg(false, format!("planet link not opened: {e}")),
            None => {}
        }
    }

    /// Opens a planet file dropped onto the window. Browsers hand over the
    /// contents, the desktop the path.
    fn open_dropped_file(&mut self, ctx: &egui::Context) {
        let Some(file) = ctx.input(|input| input.raw.dropped_files.first().cloned()) else {
            return;
        };
        match (file.bytes, file.path) {
            (Some(bytes), _) => self.open_planet(file.name.into(), &bytes),
            (None, Some(path)) => self.open_planet_file(path),
            (None, None) => {}
        }
    }

    /// Reads and opens the planet file at `path`.
    pub fn open_planet_file(&mut self, path: std::path::PathBuf) {
        match std::fs::read(&path) {
            Ok(bytes) => self.open_planet(path, &bytes),
            Err(e) => self.set_file_msg(false, format!("{} not read: {e}", path.display())),
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn load_planet_file(&mut self, ctx: &egui::Context) {
        let mut dialog = rfd::FileDialog::new().add_filter("Planet JSON", &["json"]);
        if let Some(dir) = self.last_file_path.as_ref().and_then(|p| p.parent()) {
            dialog = dialog.set_directory(dir);
        }
        if let Some(path) = dialog.pick_file() {
            self.open_planet_file(path);
        } // dialog cancelled — silent no-op
        ctx.request_repaint();
    }

    // ---- Shell regions ----------------------------------------------------

    fn top_bar(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("top_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let mut wordmark = egui::text::LayoutJob::single_section(
                    "PLANET".to_owned(),
                    egui::TextFormat {
                        font_id: egui::FontId::monospace(14.0),
                        color: theme::TEXT,
                        ..Default::default()
                    },
                );
                wordmark.append(
                    "·GEN",
                    0.0,
                    egui::TextFormat {
                        font_id: egui::FontId::monospace(14.0),
                        color: theme::ACCENT,
                        ..Default::default()
                    },
                );
                ui.label(wordmark);
                ui.add_space(16.0);

                if widgets::primary_button(ui, "RANDOMIZE SEED", true).clicked() {
                    self.params.seed = rand_seed();
                    self.planet_name = format!("planet_{}", self.params.seed);
                    self.update_derived();
                    self.needs_terrain = true;
                }

                ui.add_space(8.0);
                ui.label(
                    RichText::new(&self.planet_name)
                        .monospace()
                        .size(12.0)
                        .color(theme::TEXT_FAINT),
                );

                ui.add_space(12.0);
                let save_hint = match &self.last_file_path {
                    Some(path) => format!("Overwrite {} (Ctrl+S)", path.display()),
                    None => "Save to a new file (Ctrl+S)".to_owned(),
                };
                if ui
                    .small_button(RichText::new("SAVE").color(theme::TEXT_DIM))
                    .on_hover_text(save_hint)
                    .clicked()
                {
                    self.quick_save(ctx);
                }
                if ui
                    .small_button(RichText::new("SAVE AS…").color(theme::TEXT_DIM))
                    .on_hover_text("Save to a new file, chosen in a dialog (S)")
                    .clicked()
                {
                    self.save_planet_file(ctx);
                }
                let increment_hint = match self.last_file_path.as_ref().and_then(|p| {
                    let name = p.file_name()?.to_string_lossy().into_owned();
                    planet_file::next_version_name(&name, std::iter::empty())
                }) {
                    Some(next) => format!(
                        "Save the next version, e.g. {next}, and continue on it (Ctrl+Shift+S)"
                    ),
                    None => "Save the next version: abc.json → abc.001.json → abc.002.json; \
                        also bumps abc_01, abc-v2 … (Ctrl+Shift+S)"
                        .to_owned(),
                };
                if ui
                    .small_button(RichText::new("SAVE +1").color(theme::TEXT_DIM))
                    .on_hover_text(increment_hint)
                    .clicked()
                {
                    self.incremental_save(ctx);
                }
                if ui
                    .small_button(RichText::new("LOAD").color(theme::TEXT_DIM))
                    .on_hover_text("Load a planet file (L), or drop one onto the window")
                    .clicked()
                {
                    self.load_planet_file(ctx);
                }
                if ui
                    .small_button(RichText::new("COPY LINK").color(theme::TEXT_DIM))
                    .on_hover_text("Copy a link that opens this planet in the browser version (C)")
                    .clicked()
                {
                    self.copy_link(ctx);
                }
                ui.add_space(12.0);
                let step = |ui: &mut egui::Ui, enabled: bool, label: &str, tip: &str| {
                    ui.add_enabled(
                        enabled,
                        egui::Button::new(RichText::new(label).color(theme::TEXT_DIM)).small(),
                    )
                    .on_hover_text(tip)
                    .clicked()
                };
                if step(ui, self.history.can_undo(), "UNDO", "Undo (Ctrl+Z)") {
                    self.undo();
                }
                if step(ui, self.history.can_redo(), "REDO", "Redo (Ctrl+Shift+Z)") {
                    self.redo();
                }
                if let Some(name) = self.last_file_path.as_ref().and_then(|p| p.file_name()) {
                    let dirty = self.has_unsaved_changes();
                    ui.add_space(6.0);
                    ui.label(
                        RichText::new(format!(
                            "{}{}",
                            name.to_string_lossy(),
                            if dirty { " •" } else { "" }
                        ))
                        .monospace()
                        .size(11.0)
                        .color(if dirty {
                            theme::TEXT_DIM
                        } else {
                            theme::TEXT_FAINT
                        }),
                    )
                    .on_hover_text(if dirty {
                        "Current file — unsaved changes"
                    } else {
                        "Current file — saved"
                    });
                }

                // Transient save/load feedback (auto-expires in update()).
                if let Some((ok, text, _until)) = &self.file_msg {
                    ui.add_space(12.0);
                    widgets::callout(
                        ui,
                        if *ok { "OK" } else { "ERROR" },
                        text,
                        if *ok { theme::OK } else { theme::DANGER },
                    );
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    if ui
                        .small_button(RichText::new("?  HELP").color(theme::TEXT_DIM))
                        .on_hover_text("Shortcuts and gestures (F1)")
                        .clicked()
                    {
                        self.show_help = !self.show_help;
                    }
                });
            });
        });
    }

    fn status_bar(&self, ctx: &egui::Context) {
        egui::TopBottomPanel::bottom("status_bar").show(ctx, |ui| {
            ui.horizontal(|ui| {
                let seg = |ui: &mut egui::Ui, text: String| {
                    ui.label(
                        RichText::new(text)
                            .monospace()
                            .size(10.5)
                            .color(theme::TEXT_FAINT),
                    );
                };
                let dot = |ui: &mut egui::Ui| {
                    ui.label(RichText::new("·").monospace().size(10.5).color(theme::EDGE_STRONG))
                };
                let gpu = self.gpu.adapter_name();
                let gpu_short: String = gpu.chars().take(26).collect();
                seg(ui, gpu_short);
                dot(ui);
                seg(ui, format!("PREVIEW {}px", self.preview_resolution));
                dot(ui);
                seg(ui, format!("VIEW {}", view_mode_info(self.view_mode).label));
                ui.add_space(6.0);
                widgets::lamp(ui, "WEATHER", self.weather_busy);
                if self.rivers_due || self.rivers_job.is_some() {
                    widgets::lamp(ui, "RIVERS", true);
                } else if self.erosion_remaining > 0 {
                    widgets::lamp(ui, &format!("EROSION {}", self.erosion_remaining), true);
                }
                if self.export_handle.is_some() {
                    ui.label(
                        RichText::new(format!(
                            "EXPORT {:.0}% · {}",
                            self.export_progress * 100.0,
                            self.export_eta_text().to_uppercase()
                        ))
                            .monospace()
                            .size(10.5)
                            .color(theme::ACCENT),
                    );
                }
                if let Some(turntable) = &self.turntable {
                    ui.label(
                        RichText::new(format!("TURNTABLE {:.0}%", turntable.fraction() * 100.0))
                            .monospace()
                            .size(10.5)
                            .color(theme::ACCENT),
                    );
                }

                ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                    ui.label(
                        RichText::new("DRAG ROTATE · SCROLL ZOOM · MMB PAN · DBL-CLICK RESET · N SEED · R VIEW · S SAVE · L LOAD · ? HELP")
                            .monospace()
                            .size(10.5)
                            .color(theme::TEXT_FAINT),
                    );
                });
            });
        });
    }

    fn controls_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::left("controls")
            .resizable(true)
            .default_width(300.0)
            .show(ctx, |ui| {
                ui.horizontal(|ui| {
                    ui.label(RichText::new("CONTROLS").small().color(theme::TEXT_FAINT));
                    let levels = [(false, "SIMPLE"), (true, "ADVANCED")];
                    if let Some(advanced) = widgets::chips(ui, &levels, self.advanced_controls) {
                        self.advanced_controls = advanced;
                    }
                });
                // Tight enough that all tabs fit one row of the default panel.
                let padding = ui.spacing().button_padding.x;
                ui.spacing_mut().button_padding.x = 6.0;
                let tab_opts: Vec<(usize, &'static str)> =
                    TABS.iter().enumerate().map(|(i, t)| (i, *t)).collect();
                if let Some(tab) = widgets::chip_bar(ui, &tab_opts, self.active_tab) {
                    self.active_tab = tab;
                }
                ui.spacing_mut().button_padding.x = padding;
                ui.add_space(2.0);
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        widgets::begin_controls(ui, self.advanced_controls);
                        match self.active_tab {
                            1 => self.tab_terrain(ui),
                            2 => self.tab_climate(ui),
                            3 => self.tab_look(ui),
                            4 => self.tab_render_layers(ui),
                            _ => self.tab_planet(ui),
                        }
                        self.hidden_changes_notice(ui);
                    });
            });
    }

    /// Says that advanced settings of this tab are at work, so that a simple
    /// panel does not hide why a planet looks the way it does.
    fn hidden_changes_notice(&mut self, ui: &mut egui::Ui) {
        let hidden = widgets::hidden_changes(ui);
        if hidden == 0 {
            return;
        }
        ui.add_space(10.0);
        let settings = if hidden == 1 { "setting" } else { "settings" };
        let text = format!("● {hidden} advanced {settings} changed");
        if ui
            .small_button(RichText::new(text).color(theme::TEXT_DIM))
            .on_hover_text("Settings of this tab that differ from their default. Click to show the advanced controls")
            .clicked()
        {
            self.advanced_controls = true;
        }
    }

    fn tab_planet(&mut self, ui: &mut egui::Ui) {
        widgets::section_header(ui, "orbit & mass");
        let mut changed = false;
        changed |= widgets::slider_row(
            ui,
            &mut self.params.star_distance_au,
            NEAREST_AU..=FARTHEST_AU,
            Param::new(
                "Distance",
                "Distance from star. Closer = hotter/smoother, farther = colder/rougher",
                1.0,
            )
            .with(2, " AU")
            .log_scale(),
        );
        self.star_controls(ui, &mut changed);
        changed |= widgets::slider_row(
            ui,
            &mut self.params.mass_earth,
            0.01..=crate::planet::MAX_MASS_EARTH,
            Param::new(
                "Mass",
                "Planet mass. Affects gravity, terrain relief, plate count. Above ~3 M⊕ a gas envelope takes over: ice giants (Uranus 14.5, Neptune 17), gas giants (Saturn 95, Jupiter 318)",
                1.0,
            )
            .with(2, " M⊕")
            .log_scale(),
        );
        let auto = DerivedProperties::from_params(&self.params);
        if widgets::override_row(
            ui,
            &mut self.surface.envelope,
            auto.envelope,
            0.0..=1.0,
            Param::advanced(
                "Envelope",
                "Hydrogen-helium envelope. 0 = rocky surface, 1 = giant: banded cloud decks instead of terrain. AUTO follows the mass (most planets above ~1.6 R⊕ are not rocky)",
                auto.envelope,
            )
            .with(2, ""),
        ) {
            changed = true;
        }
        changed |= widgets::slider_row(
            ui,
            &mut self.params.metallicity,
            -1.0..=1.0,
            Param::advanced(
                "[Fe/H]",
                "Stellar metallicity. Higher = rougher terrain",
                0.0,
            )
            .with(2, ""),
        );
        changed |= widgets::slider_row(
            ui,
            &mut self.params.axial_tilt_deg,
            0.0..=90.0,
            Param::new(
                "Axial tilt",
                "Axial tilt. Shifts climate zones, affects terrain detail",
                23.4,
            )
            .with(1, "°"),
        );
        changed |= widgets::slider_row(
            ui,
            &mut self.params.rotation_period_h,
            1.0..=1000.0,
            Param::new("Day length", "Rotation period", 24.0)
                .with(1, " h")
                .log_scale(),
        );

        widgets::section_header(ui, "seed");
        widgets::control_line(ui, |ui| {
            if ui
                .small_button(RichText::new("RANDOMIZE").color(theme::TEXT_DIM))
                .on_hover_text("New random seed (N)")
                .clicked()
            {
                self.params.seed = rand_seed();
                self.planet_name = format!("planet_{}", self.params.seed);
                changed = true;
            }
            if widgets::seed_box(ui, &mut self.params.seed, "Planet seed") {
                self.planet_name = format!("planet_{}", self.params.seed);
                changed = true;
            }
        });

        widgets::section_header(ui, "presets");
        let preset_opts: Vec<(usize, &'static str)> = presets::PRESETS
            .iter()
            .enumerate()
            .map(|(i, p)| (i, *p))
            .collect();
        if let Some(idx) = widgets::chip_bar(ui, &preset_opts, usize::MAX) {
            self.apply_preset(presets::PRESETS[idx]);
        }
        ui.add_space(2.0);
        widgets::dim(
            ui,
            "Curated parameter bundles. Sliders marked ● differ from default; double-click resets.",
        );

        if changed {
            self.update_derived();
            self.needs_terrain = true;
        }
    }

    /// The star's type and size. A star of another type keeps the light on the
    /// planet: the planet moves nearer or farther, and nothing else changes.
    fn star_controls(&mut self, ui: &mut egui::Ui, changed: &mut bool) {
        let before = self.params.star;
        let light_before = self.params.sunlike_distance_au();
        if widgets::slider_row(
            ui,
            &mut self.params.star.temperature_k,
            star::COOLEST_K..=star::HOTTEST_K,
            Param::new(
                "Star",
                "Surface temperature of the star: red dwarfs 3000 K, the Sun 5772 K, blue stars above 10 000 K. The planet's distance follows, so that it keeps its light",
                star::SUN_TEMPERATURE_K,
            )
            .with(0, " K")
            .log_scale(),
        ) {
            let star = self.params.star;
            self.params.star_distance_au = star
                .distance_with_light_of(before, self.params.star_distance_au)
                .clamp(NEAREST_AU, FARTHEST_AU);
            // Only a distance at the end of its range changes the light.
            *changed |= (self.params.sunlike_distance_au() / light_before - 1.0).abs() > 1.0e-4;
            self.needs_render = true;
        }
        let star = self.params.star;
        *changed |= widgets::override_row(
            ui,
            &mut self.params.star.radius,
            Star { radius: None, ..star }.radius(),
            0.1..=100.0,
            Param::advanced(
                "Star size",
                "Radius of the star in Suns. A larger star is brighter and warms the planet. AUTO: a normal star of this temperature",
                1.0,
            )
            .with(2, " R☉")
            .log_scale(),
        );
        let degrees = 2.0
            * star
                .angular_radius(self.params.star_distance_au)
                .to_degrees();
        let light = self.params.sunlike_distance_au().powi(-2);
        ui.label(
            egui::RichText::new(format!(
                "{}, {degrees:.2}° wide in the sky, {light:.2}× Earth's sunlight",
                star.class()
            ))
            .small()
            .color(theme::TEXT_DIM),
        );
    }

    /// Sets the camera, light and exposure of a ready-made view.
    fn show_sun_view(&mut self, view: SunView) {
        let file = scene::sun_view(&self.collect_settings(), view);
        self.view_mode = file.view_mode;
        self.light_azimuth = file.light_azimuth;
        self.light_elevation = file.light_elevation;
        self.exposure = file.exposure;
        self.camera_height = file.camera_height;
        self.zoom = file.zoom;
        self.pan = file.pan;
        self.needs_render = true;
    }

    fn tab_terrain(&mut self, ui: &mut egui::Ui) {
        let works = scene::plate_controls(&self.derived, self.lava_glow);
        widgets::section_header(ui, "continents");
        if let Some(note) = works.note {
            widgets::note(ui, note);
        }
        ui.add_enabled_ui(works.plates, |ui| self.continent_rows(ui));

        widgets::section_header(ui, "water & erosion");
        if widgets::slider_row(
            ui,
            &mut self.water_loss,
            0.0..=1.0,
            Param::new(
                "Water loss",
                "Sea level control. 0 = ocean world, 1 = no surface water",
                0.5,
            )
            .with(2, ""),
        ) {
            self.needs_terrain = true;
        }
        if widgets::slider_row(
            ui,
            &mut self.river_valleys,
            0.0..=2.0,
            Param::new(
                "River valleys",
                "How deep rivers and the gullies between them cut. 0 = none, 1 = Earth-like. Needs liquid water and rain",
                1.0,
            )
            .with(2, ""),
        ) {
            self.needs_terrain = true;
        }
        if widgets::slider_row(
            ui,
            &mut self.glaciers,
            0.0..=2.0,
            Param::new(
                "Glaciers",
                "How deep the ice of past ice ages cut. It leaves troughs, lakes and fjords. 0 = none, 1 = Earth-like. Needs a sea and cold land",
                1.0,
            )
            .with(2, ""),
        ) {
            self.needs_terrain = true;
        }
        let mut er = self.erosion_iterations as i32;
        if widgets::int_row(
            ui,
            &mut er,
            0..=50,
            Param::advanced(
                "Erosion iters",
                "Hydraulic erosion iterations. 0 = none, 25 = default, 50 = heavily eroded",
                25.0,
            ),
        ) {
            self.erosion_iterations = er as u32;
            self.needs_terrain = true;
        }
        if widgets::advanced_toggle_row(
            ui,
            &mut self.show_erosion,
            false,
            "Hydraulic erosion",
            "Weather the slopes with rain and gullies (progressive, batched per frame)",
        ) {
            self.needs_terrain = true;
        }

        widgets::section_header(ui, "mountains & plates");
        ui.add_enabled_ui(works.plates, |ui| self.plate_rows(ui));
        ui.add_enabled_ui(works.relief, |ui| self.mountain_rows(ui));
        ui.add_enabled_ui(works.plates, |ui| self.warp_row(ui));
        ui.add_enabled_ui(works.relief, |ui| self.detail_rows(ui));

        widgets::advanced_header(ui, "surface history");
        let auto = DerivedProperties::from_params(&self.params);
        let mut history = false;
        history |= widgets::override_row(
            ui,
            &mut self.surface.tectonics,
            auto.tectonics_factor,
            0.0..=1.0,
            Param::advanced(
                "Plate activity",
                "0 = stagnant lid: one-plate crust that keeps its craters, maria and volcanoes (Moon, Mars, Mercury). 1 = vigorous plate tectonics (Earth). AUTO derives it from mass",
                auto.tectonics_factor,
            )
            .with(2, ""),
        );
        history |= widgets::override_row(
            ui,
            &mut self.surface.crater_age_gyr,
            self.derived.crater_age_gyr,
            0.0..=crate::planet::MAX_CRATER_AGE_GYR,
            Param::advanced(
                "Crater age",
                "Age of the surface as recorded by impact craters. 4.4 Gyr = saturated highlands (Moon), 3.5 = Martian plains, 0 = no craters. AUTO follows the lid and mass",
                self.derived.crater_age_gyr,
            )
            .with(1, " Gyr"),
        );
        history |= widgets::override_row(
            ui,
            &mut self.surface.mare_flooding,
            self.derived.mare_flooding,
            0.0..=1.0,
            Param::advanced(
                "Maria",
                "Dark volcanic plains flooding impact basins, concentrated on one hemisphere like the lunar nearside",
                self.derived.mare_flooding,
            )
            .with(2, ""),
        );
        history |= widgets::override_row(
            ui,
            &mut self.surface.shield_volcanism,
            self.derived.shield_volcanism,
            0.0..=1.0,
            Param::advanced(
                "Volcanoes",
                "Volcanic rise with giant shield volcanoes and a rift canyon (Tharsis, Olympus Mons, Valles Marineris)",
                self.derived.shield_volcanism,
            )
            .with(2, ""),
        );
        history |= widgets::override_row(
            ui,
            &mut self.surface.ice_crust,
            self.derived.ice_crust,
            0.0..=1.0,
            Param::advanced(
                "Ice crust",
                "Water-ice crust on dry, airless worlds beyond the frost line: bright young ice with reddish lineae and chaos (Europa), grooved bright terrain between dark cratered plains (Ganymede), dark lag on old ice (Callisto). Crater age sets which. AUTO follows the distance from the frost line",
                self.derived.ice_crust,
            )
            .with(2, ""),
        );
        history |= widgets::slider_row(
            ui,
            &mut self.surface.dichotomy,
            0.0..=1.0,
            Param::advanced(
                "Dichotomy",
                "Hemispheric crustal dichotomy: smooth northern lowlands kilometres below cratered southern highlands (Mars = 1)",
                0.0,
            )
            .with(2, ""),
        );
        if history {
            self.update_derived();
            self.needs_terrain = true;
        }

        if !self.advanced_controls {
            return;
        }
        widgets::section_header(ui, "physics");
        widgets::instrument_row(
            ui,
            "GRAVITY",
            format!("{:.1} m/s²", self.derived.surface_gravity),
        );
        widgets::instrument_row(
            ui,
            "TECTONICS",
            format!("{:.0}%", self.derived.tectonics_factor * 100.0),
        );
        widgets::instrument_row(
            ui,
            "SURFACE AGE",
            format!(
                "{:.2}",
                self.age_override.unwrap_or(self.derived.surface_age)
            ),
        );
    }

    /// How large the continents are and how many.
    fn continent_rows(&mut self, ui: &mut egui::Ui) {
        if widgets::slider_row(
            ui,
            &mut self.continental_scale,
            0.5..=4.0,
            Param::advanced(
                "Continent scale",
                "Lower = fewer, larger continents. Higher = many small islands",
                1.0,
            )
            .with(2, ""),
        ) {
            self.needs_terrain = true;
        }
        let mut nc = self.num_continents as i32;
        if widgets::int_row(
            ui,
            &mut nc,
            1..=10,
            Param::new(
                "Continents",
                "Target number of distinct landmasses. 1 = supercontinent, 10 = archipelago",
                4.0,
            ),
        ) {
            self.num_continents = nc as u32;
            self.needs_terrain = true;
        }
        // Continents gather over the mantle's cold rock instead.
        let gathered = self.mantle_flow && self.derived.tectonics_factor > 0.0;
        ui.add_enabled_ui(!gathered, |ui| self.size_variety_row(ui));
    }

    /// How uneven the continents are.
    fn size_variety_row(&mut self, ui: &mut egui::Ui) {
        if widgets::slider_row(
            ui,
            &mut self.continent_size_variety,
            0.0..=1.0,
            Param::advanced(
                "Size variety",
                "Continent size distribution. 0 = equal sizes, 1 = one large + many small",
                0.35,
            )
            .with(2, ""),
        ) {
            self.needs_terrain = true;
        }
    }

    /// The plates and how they moved.
    fn plate_rows(&mut self, ui: &mut egui::Ui) {
        let mut plates = self.num_plates_override as i32;
        if widgets::int_row(
            ui,
            &mut plates,
            0..=30,
            Param::advanced(
                "Plates",
                "Number of tectonic plates. 0 = auto from planet mass",
                0.0,
            ),
        ) {
            self.num_plates_override = plates as u32;
            self.needs_terrain = true;
        }
        if widgets::advanced_toggle_row(
            ui,
            &mut self.mantle_flow,
            false,
            "Mantle flow",
            "Convection in the mantle shapes the plates: they part over rising hot rock and sink over cold rock, continents gather over the cold, and plumes leave chains of volcanoes. Shown in the PLATES view. Size variety has no effect then",
        ) {
            self.needs_terrain = true;
        }
        if widgets::slider_row(
            ui,
            &mut self.geologic_time_myr,
            0.0..=crate::tectonic_history::MAX_GEOLOGIC_TIME_MYR,
            Param::advanced(
                "Geologic time",
                "Simulate plate motion for this long: continents drift, collide into supercontinents and rift apart, leaving eroded mountain belts, volcanic arcs and rifts. 0 = present-day plates only",
                0.0,
            )
            .with(0, " Myr"),
        ) {
            self.needs_terrain = true;
        }
    }

    /// Mountain ranges along the plates.
    fn mountain_rows(&mut self, ui: &mut egui::Ui) {
        if widgets::slider_row(
            ui,
            &mut self.mountain_scale,
            0.0..=3.0,
            Param::new(
                "Mountain height",
                "Multiplier for tectonic mountain height. 0 = flat, 1 = default, 3 = extreme",
                1.0,
            )
            .with(2, ""),
        ) {
            self.needs_terrain = true;
        }
        if widgets::slider_row(
            ui,
            &mut self.boundary_width,
            0.03..=0.30,
            Param::advanced(
                "Range width",
                "How wide mountain ranges spread from plate boundaries. Low = narrow ridges, high = broad highlands",
                0.10,
            )
            .with(2, ""),
        ) {
            self.needs_terrain = true;
        }
    }

    /// How far the outlines of the plates wander.
    fn warp_row(&mut self, ui: &mut egui::Ui) {
        if widgets::slider_row(
            ui,
            &mut self.warp_strength,
            0.0..=3.0,
            Param::advanced(
                "Shape warp",
                "How organic plate boundaries look. 0 = geometric, 1 = default, 3 = very irregular",
                1.0,
            )
            .with(2, ""),
        ) {
            self.needs_terrain = true;
        }
    }

    /// Fine relief and wear of the plates' crust.
    fn detail_rows(&mut self, ui: &mut egui::Ui) {
        if widgets::slider_row(
            ui,
            &mut self.detail_scale,
            0.0..=3.0,
            Param::new(
                "Detail",
                "Fine terrain noise intensity. 0 = smooth, 1 = default, 3 = very rough",
                1.0,
            )
            .with(2, ""),
        ) {
            self.needs_terrain = true;
        }

        if widgets::override_row(
            ui,
            &mut self.age_override,
            self.derived.surface_age,
            0.0..=1.0,
            Param::advanced(
                "Surface age",
                "0 = young (sharp ridges, active volcanism), 1 = old (smooth peneplains). AUTO follows plate activity and mass",
                self.derived.surface_age,
            )
            .with(2, ""),
        ) {
            self.needs_terrain = true;
        }
    }

    /// Which gases the air holds and how much of each. Returns changed.
    fn gas_controls(&mut self, ui: &mut egui::Ui) -> bool {
        let before = self.surface.gases;
        let mut mix = self.derived.gases;
        ui.horizontal(|ui| {
            let mut is_auto = before.is_none();
            if ui
                .checkbox(
                    &mut is_auto,
                    egui::RichText::new("AUTO").small().color(theme::TEXT_DIM),
                )
                .on_hover_text("Use the air that fits this planet's distance, pressure and climate")
                .changed()
            {
                self.surface.gases = (!is_auto).then_some(mix);
            }
            ui.label(format!("Gases  {}", mix.summary())).on_hover_text(
                "What the air consists of. It sets the greenhouse and with it the climate, the height and colour of the sky, ozone and smog",
            );
        });
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing.x = 4.0;
            for gas in Gas::ALL {
                let used = mix.share(gas) > 0.0;
                let chip = widgets::toggle_chip(ui, gas.formula(), used).on_hover_text(format!(
                    "{}. {}",
                    gas.name(),
                    gas.description()
                ));
                if chip.clicked() {
                    mix.set_share(gas, if used { 0.0 } else { gas.first_share() });
                    self.surface.gases = Some(mix);
                }
            }
        });
        if self.surface.gases.is_some() {
            for gas in Gas::ALL {
                let mut share = mix.share(gas);
                if share <= 0.0 {
                    continue;
                }
                let range = SMALLEST_SHARE..=LARGEST_SHARE;
                if widgets::share_row(ui, &mut share, range, gas.name(), gas.description()) {
                    mix.set_share(gas, share);
                    self.surface.gases = Some(mix);
                }
            }
            if let Some(warning) = mix.instability(
                self.derived.escape_velocity_kms,
                255.0 / self.params.sunlike_distance_au().sqrt(),
            ) {
                ui.label(egui::RichText::new(warning).small().color(theme::TEXT_DIM));
            }
        }
        ui.horizontal_wrapped(|ui| {
            ui.label(egui::RichText::new("Mix").small().color(theme::TEXT_DIM));
            if let Some(air) = widgets::chips(
                ui,
                &Composition::EXAMPLES.map(|(name, air)| (Some(air), name)),
                before,
            ) {
                self.surface.gases = air;
            }
        });
        self.surface.gases != before
    }

    fn tab_climate(&mut self, ui: &mut egui::Ui) {
        widgets::section_header(ui, "atmosphere");
        let auto = DerivedProperties::from_params(&self.params);
        let mut air = false;
        air |= widgets::override_row(
            ui,
            &mut self.surface.pressure_bar,
            auto.surface_pressure_bar,
            0.00001..=crate::planet::MAX_PRESSURE_BAR,
            Param::new(
                "Pressure",
                "Surface pressure. AUTO keeps what escape velocity and stellar flux allow (cosmic shoreline): Earth 1 bar, Mars 0.006, Moon none. Below 6 mbar water cannot stay liquid",
                auto.surface_pressure_bar,
            )
            .with(4, " bar")
            .log_scale(),
        );
        // A giant is hydrogen and helium whatever the setting.
        if self.derived.envelope < 0.5 && !widgets::leave_out(ui, self.surface.gases.is_some()) {
            air |= self.gas_controls(ui);
        }
        air |= widgets::override_row(
            ui,
            &mut self.surface.dust,
            self.derived.dust,
            0.0..=1.0,
            Param::advanced(
                "Dust",
                "Oxidized dust on the surface and in the air: bright ochre deposits and a butterscotch haze (Mars). AUTO lifts it in thin, dry air",
                self.derived.dust,
            )
            .with(2, ""),
        );
        if air {
            self.update_derived();
            self.needs_terrain = true;
            self.invalidate_weather();
        }
        if widgets::slider_row(
            ui,
            &mut self.haze,
            0.0..=1.0,
            Param::new(
                "Haze",
                "Global haze or cloud deck. 0 = clear, 0.3 = a veil over the ground, 1 = hides it (Venus, Titan). Exported textures show the ground without it",
                0.0,
            )
            .with(2, ""),
        ) {
            self.needs_render = true;
        }
        if self.haze > 0.0
            && widgets::slider_row(
                ui,
                &mut self.haze_tint,
                0.0..=1.0,
                Param::new(
                    "Haze color",
                    "0 = cream sulphuric acid clouds (Venus), 1 = orange organic smog (Titan, early Earth)",
                    0.0,
                )
                .with(2, ""),
            )
        {
            self.needs_render = true;
        }
        if widgets::slider_row(
            ui,
            &mut self.high_layers,
            0.0..=1.0,
            Param::new(
                "High layers",
                "Thin layers high above the weather: green airglow at night, night-shining clouds over the summer pole, ice and dust on MARS, the upper haze of VENUS and TITAN. 0 = none",
                0.0,
            )
            .with(2, ""),
        ) {
            self.needs_render = true;
        }
        if widgets::slider_row(
            ui,
            &mut self.climate_moisture,
            0.0..=1.0,
            Param::new(
                "Atm. moisture",
                "Atmospheric moisture. 0 = bone dry (desert world), 1 = full moisture. Independent of water loss.",
                1.0,
            )
            .with(2, ""),
        ) {
            self.needs_terrain = true;
            self.invalidate_weather();
        }
        if widgets::slider_row(
            ui,
            &mut self.season,
            0.0..=1.0,
            Param::new(
                "Season",
                "0 = deep winter, 0.5 = equinox, 1 = deep summer. Affects vegetation color and ice extent",
                0.5,
            )
            .with(2, ""),
        ) {
            self.needs_terrain = true;
        }

        widgets::section_header(ui, "clouds");
        if widgets::slider_row(
            ui,
            &mut self.cloud_coverage,
            0.0..=1.0,
            Param::new(
                "Coverage",
                "Cloud coverage fraction. 0 = clear sky, 1 = heavy overcast",
                0.5,
            )
            .with(2, ""),
        ) {
            self.invalidate_weather();
        }
        if widgets::slider_row(
            ui,
            &mut self.cloud_opacity,
            0.0..=1.0,
            Param::advanced(
                "Opacity",
                "Cloud layer transparency: 0 = invisible, 1 = fully opaque",
                1.0,
            )
            .with(2, ""),
        ) {
            self.needs_render = true;
        }
        if widgets::slider_row(
            ui,
            &mut self.cloud_detail,
            0.0..=1.0,
            Param::advanced(
                "Detail",
                "Sub-texel cloud structure: 0 = raw weather field, 1 = billowed margins, broken thin cloud and bright thick cores",
                1.0,
            )
            .with(2, ""),
        ) {
            self.needs_render = true;
        }
        let grid = transport_resolution(self.cloud_synthesis);
        if widgets::slider_row(
            ui,
            &mut self.cloud_synthesis,
            0.0..=1.0,
            Param::advanced(
                "Structure",
                "Weather systems and cloud regimes: 0 = raw weather field, 1 = cyclones with fronts, ITCZ clusters, stratocumulus decks, cumulus fields and cirrus. Applies to the preview and exported clouds",
                1.0,
            )
            .with(2, ""),
        ) {
            self.needs_render = true;
            // The solver's own detail shows again below full Structure.
            if transport_resolution(self.cloud_synthesis) != grid {
                self.invalidate_weather();
            }
        }
        if widgets::slider_row(
                    ui,
                    &mut self.cloud_thin_lift,
                    0.0..=1.0,
                    Param::advanced(
                        "Thin lift",
                        "Raises faint, thin cloud (up to 3x) while thick decks stay as they are. Applies to the preview and exported cloud density; 0 = weather field as solved",
                        0.0,
                    )
                    .with(2, ""),
                ) {
                    self.needs_render = true;
                }
        if widgets::slider_row(
            ui,
            &mut self.wind_scale,
            0.0..=4.0,
            Param::advanced(
                "Wind strength",
                "0 = calm, 1 = physical baseline, 2 = strong transport, 4 = extreme. Regenerates weather transport; with Structure on, also sets jet-stream streaking and how far cumulus are drawn into streets along the wind.",
                1.0,
            )
            .with(2, ""),
        ) {
            self.invalidate_weather();
        }
        if widgets::advanced_toggle_row(
            ui,
            &mut self.show_wind_effects,
            true,
            "Wind transport",
            "Enable weather transport and wind-organized uplift; continentality and surface moisture remain active when off",
        ) {
            self.invalidate_weather();
        }
        widgets::control_line(ui, |ui| {
            if ui
                .small_button(RichText::new("RANDOMIZE").color(theme::TEXT_DIM))
                .clicked()
            {
                self.cloud_seed = rand_seed();
                self.invalidate_weather();
            }
            if widgets::seed_box(ui, &mut self.cloud_seed, "Cloud seed") {
                self.invalidate_weather();
            }
            widgets::dim(ui, "cloud seed");
        });

        widgets::section_header(ui, "storms");
        let mut storms = self.storm_count as i32;
        if widgets::int_row(
            ui,
            &mut storms,
            0..=MAX_TROPICAL_CYCLONES as i32,
            Param::new(
                "Storm count",
                "Tropical cyclones (hurricanes, typhoons) over warm tropical ocean. They need a sea of 22 C or more in the tropics, some moisture and air below about 6 bar. On giants: how many ovals and spots, 2 = natural",
                2.0,
            ),
        ) {
            self.storm_count = storms as u32;
            self.invalidate_weather();
        }
        if self.storm_count > 0 {
            self.storm_status(ui);
            if widgets::slider_row(
                ui,
                &mut self.storm_size,
                0.3..=3.0,
                Param::advanced(
                    "Storm size",
                    "Size of the storms: 0.3 = compact, 1 = a large typhoon (~800 km radius on Earth), 3 = storms as wide as a continent. On giants: size of the ovals and spots",
                    1.0,
                )
                .with(2, ""),
            ) {
                self.invalidate_weather();
            }
            if widgets::slider_row(
                ui,
                &mut self.storm_intensity,
                0.0..=1.0,
                Param::advanced(
                    "Intensity",
                    "Storm strength, shown with Structure on: 0 = tropical storms (curved bands round an exposed centre), 0.5 = dense overcast without an eye, 1 = major hurricanes with a clear eye. Storms vary around this value. On giants: how active the ovals and spots are",
                    DEFAULT_STORM_INTENSITY,
                )
                .with(2, ""),
            ) {
                self.needs_render = true;
            }
        }
    }

    fn tab_look(&mut self, ui: &mut egui::Ui) {
        widgets::section_header(ui, "star & sun");
        if widgets::angle_row(
            ui,
            &mut self.light_azimuth,
            -180.0..=180.0,
            Param::new(
                "Sun azimuth",
                "Horizontal angle of the sun",
                planet_file::DEFAULT_LIGHT_AZIMUTH,
            ),
        ) {
            self.needs_render = true;
        }
        if widgets::angle_row(
            ui,
            &mut self.light_elevation,
            -90.0..=180.0,
            Param::new(
                "Sun elevation",
                "Height of the sun: 0° = horizon, 90° = overhead, 180° = below",
                planet_file::DEFAULT_LIGHT_ELEVATION,
            ),
        ) {
            self.needs_render = true;
        }
        if widgets::slider_row(
            ui,
            &mut self.exposure,
            -4.0..=8.0,
            Param::advanced(
                "Exposure",
                "Brightness of the picture in stops. Raise it for dawns and dusks, which are far dimmer than the day side",
                0.0,
            )
            .with(1, " EV"),
        ) {
            self.needs_render = true;
        }
        if widgets::advanced_toggle_row(
            ui,
            &mut self.lens_glare,
            false,
            "Lens glare",
            "The glow that a camera's lens adds around the sun. It shows when the sun itself is in the picture",
        ) {
            self.needs_render = true;
        }
        if widgets::slider_row(
            ui,
            &mut self.camera_height,
            camera::LOWEST..=camera::FAR,
            Param::advanced(
                "Camera height",
                "Height of the camera in planet radii. Low: the planet curves away and the sun can stand at its edge. All the way up: seen from far away",
                camera::FAR,
            )
            .with(2, " R")
            .log_scale(),
        ) {
            self.needs_render = true;
        }
        ui.horizontal(|ui| {
            for (name, tip, view) in [
                (
                    "DAY",
                    "The usual view, from far away with the sun at your side",
                    SunView::Day,
                ),
                (
                    "DAWN",
                    "The sun just risen over the planet's edge, seen from a low orbit",
                    SunView::Dawn,
                ),
                (
                    "DUSK",
                    "The sun half set behind the planet's edge",
                    SunView::Dusk,
                ),
            ] {
                if ui.button(name).on_hover_text(tip).clicked() {
                    self.show_sun_view(view);
                }
            }
        });
        if widgets::slider_row(
            ui,
            &mut self.height_scale,
            0.5..=10.0,
            Param::new(
                "Relief",
                "How strongly sunlight brings out mountains and valleys. 1 = subtle, 10 = dramatic",
                3.0,
            )
            .with(1, ""),
        ) {
            self.needs_render = true;
        }

        widgets::section_header(ui, "night side");
        if widgets::slider_row(
            ui,
            &mut self.aurora,
            0.0..=1.0,
            Param::new(
                "Aurora",
                "Polar lights on the night side: 0 = none, 1 = a strong storm with wide ovals. The air sets the colors. Without a magnetic field they glow in patches, without air not at all",
                0.0,
            )
            .with(2, ""),
        ) {
            self.needs_render = true;
        }
        if widgets::slider_row(
            ui,
            &mut self.night_lights,
            0.0..=1.0,
            Param::new(
                "Development",
                "Urbanization level: 0 = pristine wilderness, 1 = heavily developed. Grey cities by day, lights at night",
                0.0,
            )
            .with(2, ""),
        ) {
            self.needs_render = true;
        }
        if self.night_lights > 0.0
            && widgets::slider_row(
                ui,
                &mut self.city_light_hue,
                0.0..=1.0,
                Param::advanced(
                    "Light color",
                    "Night light color: 0 = warm amber (sodium), 0.5 = white (LED), 1.0 = cool blue (alien/futuristic)",
                    0.0,
                )
                .with(2, ""),
            )
        {
            self.needs_render = true;
        }

        widgets::section_header(ui, "planetary rings");
        if widgets::slider_row(
            ui,
            &mut self.ring_inner,
            0.0..=3.0,
            Param::new(
                "Inner radius",
                "Ring inner radius in planet radii. 0 = rings disabled. Dense rings sit inside the Roche limit, ~2.4 radii for ice (Saturn 1.24-2.27)",
                0.0,
            )
            .with(2, " R"),
        ) {
            self.needs_render = true;
        }
        if widgets::slider_row(
            ui,
            &mut self.ring_outer,
            0.0..=4.0,
            Param::new("Outer radius", "Ring outer radius in planet radii", 0.0).with(2, " R"),
        ) {
            if self.ring_outer < self.ring_inner {
                self.ring_outer = self.ring_inner;
            }
            self.needs_render = true;
        }
        if widgets::slider_row(
            ui,
            &mut self.ring_opacity,
            0.0..=2.0,
            Param::advanced(
                "Ring density",
                "Optical depth of the rings relative to Saturn's (1 = dense B ring, translucent C ring and Cassini Division). Rings lie in the equatorial plane, so the axial tilt opens them",
                0.7,
            )
            .with(2, ""),
        ) {
            self.needs_render = true;
        }

        widgets::section_header(ui, "tectonic glow");
        if widgets::slider_row(
            ui,
            &mut self.lava_glow,
            0.0..=1.0,
            Param::new(
                "Lava glow",
                "Tectonic emission intensity along boundaries and young terrain",
                0.0,
            )
            .with(2, ""),
        ) {
            self.needs_render = true;
        }
    }

    fn tab_render_layers(&mut self, ui: &mut egui::Ui) {
        widgets::section_header(ui, "surface");
        for (flag, label, tip) in [
            (
                &mut self.show_water,
                "Water / ocean",
                "Ocean surface with depth shading and specular",
            ),
            (
                &mut self.show_ice,
                "Ice caps",
                "Polar and altitude ice rendering",
            ),
            (
                &mut self.show_biomes,
                "Biome colors",
                "Temperature/moisture-driven biome coloring",
            ),
            (
                &mut self.show_ao,
                "Ambient occlusion",
                "Valley darkening for depth perception",
            ),
        ] {
            if widgets::toggle_row(ui, flag, label, tip) {
                self.needs_render = true;
            }
        }

        widgets::section_header(ui, "sky");
        for (flag, label, tip) in [
            (
                &mut self.show_clouds,
                "Clouds",
                "Volumetric cloud layer rendering",
            ),
            (
                &mut self.show_cloud_shadows,
                "Cloud shadows",
                "Cloud shadows cast on the planet surface",
            ),
            (
                &mut self.show_atmosphere,
                "Atmosphere",
                "Atmospheric scattering (blue limb glow, red sunsets)",
            ),
        ] {
            if widgets::toggle_row(ui, flag, label, tip) {
                self.needs_render = true;
            }
        }

        widgets::section_header(ui, "night");
        if widgets::toggle_row(
            ui,
            &mut self.show_cities,
            "City lights",
            "Night-side city lights and day-side urban patches",
        ) {
            self.needs_render = true;
        }

        let changed = self.preview_resolution != crate::preview::DEFAULT_PREVIEW_SIZE;
        if widgets::leave_out(ui, changed) {
            return;
        }
        widgets::section_header(ui, "preview quality");
        if let Some(size) = widgets::chip_bar(ui, &PREVIEW_QUALITIES, self.preview_resolution)
            && size != self.preview_resolution
        {
            self.preview_resolution = size;
            self.needs_terrain = true;
        }
        ui.add_space(2.0);
        widgets::dim(
            ui,
            "How finely terrain and winds are worked out. LOW is quicker on a slow graphics card and looks nearly the same. Zooming in is sharp at every step, and exports do not depend on it.",
        );
    }

    fn viewport_header(&mut self, ctx: &egui::Context) {
        egui::TopBottomPanel::top("viewport_bar").show(ctx, |ui| {
            // Tight enough that each row of chips fits the default window.
            ui.spacing_mut().button_padding.x = 7.0;
            let mut picked = None;
            let group_label = |ui: &mut egui::Ui, t: &str| {
                ui.label(RichText::new(t).small().color(theme::TEXT_FAINT));
            };
            // The buttons take their width first; the chips wrap in the rest.
            ui.allocate_ui_with_layout(
                egui::vec2(ui.available_width(), 0.0),
                egui::Layout::right_to_left(egui::Align::Min),
                |ui| {
                    if ui
                        .small_button(RichText::new("RESET VIEW").color(theme::TEXT_DIM))
                        .on_hover_text("Reset rotation, zoom and pan (R)")
                        .clicked()
                    {
                        self.reset_preview();
                    }
                    if ui
                        .add_enabled(
                            self.can_save_image(),
                            egui::Button::new(RichText::new("SAVE IMAGE").color(theme::TEXT_DIM))
                                .small(),
                        )
                        .on_hover_text("Save this view as a PNG (P)")
                        .clicked()
                    {
                        self.save_image(ctx);
                    }
                    ui.with_layout(
                        egui::Layout::left_to_right(egui::Align::Center).with_main_wrap(true),
                        |ui| {
                            group_label(ui, "SHADE");
                            let shaded = view_opts(ViewGroup::Shaded);
                            picked = widgets::chips(ui, &shaded, self.view_mode);
                            group_label(ui, "MAPS");
                            let maps = view_opts(ViewGroup::Maps);
                            picked = picked.or(widgets::chips(ui, &maps, self.view_mode));
                        },
                    );
                },
            );
            // A debug view stays reachable while it is the one shown.
            let shows_debug = matches!(view_mode_info(self.view_mode).group, ViewGroup::Debug);
            if self.advanced_controls || shows_debug {
            ui.horizontal_wrapped(|ui| {
                group_label(ui, "DEBUG");
                let debug = view_opts(ViewGroup::Debug);
                picked = picked.or(widgets::chips(ui, &debug, self.view_mode));
            });
            }
            if let Some(id) = picked {
                self.view_mode = id;
                self.needs_render = true;
            }
            match self.view_mode {
                20 => widgets::dim(
                    ui,
                    "Cloud density: black = clear, white = optically thick. Export stores optical depth.",
                ),
                21 => widgets::dim(
                    ui,
                    "Cloud top: black = clear / 0 km, white = 20 km. Export: Y = top 0–1, height_km = midpoint, base_km, top_km.",
                ),
                _ => {}
            }
        });
    }

    fn inspector_panel(&mut self, ctx: &egui::Context) {
        egui::SidePanel::right("inspector")
            .resizable(true)
            .default_width(272.0)
            .show(ctx, |ui| {
                egui::ScrollArea::vertical()
                    .auto_shrink([false, false])
                    .show(ui, |ui| {
                        widgets::section_header(ui, "derived properties");
                        widgets::instrument_row(
                            ui,
                            "TYPE",
                            format!("{:?}", self.derived.planet_type),
                        );
if self.advanced_controls {                        widgets::instrument_row(
                            ui,
                            "TECTONICS",
                            format!(
                                "{:?} {:.0}%",
                                self.derived.tectonic_regime,
                                self.derived.tectonics_factor * 100.0
                            ),
                        );
}
                        widgets::instrument_row(
                            ui,
                            "ATMOSPHERE",
                            format!(
                                "{:?} {:.0}%",
                                self.derived.atmosphere_type,
                                self.derived.atmosphere_strength * 100.0
                            ),
                        );
                        widgets::instrument_row(
                            ui,
                            "PRESSURE",
                            format_pressure(self.derived.surface_pressure_bar),
                        );
                        widgets::instrument_row(
                            ui,
                            "GRAVITY",
                            format!("{:.2} m/s²", self.derived.surface_gravity),
                        );
                        if self.advanced_controls && self.derived.crater_age_gyr > 0.0 {
                            widgets::instrument_row(
                                ui,
                                "CRATER AGE",
                                format!("{:.1} Gyr", self.derived.crater_age_gyr),
                            );
                        }
                        widgets::instrument_row(
                            ui,
                            "BASE TEMP",
                            format!("{:.1} °C", self.derived.base_temperature_c),
                        );
                        let ocean = self.measured_ocean_coverage.map_or_else(
                            || "generating…".to_owned(),
                            |coverage| format!("{:.0}% surface", coverage * 100.0),
                        );
                        widgets::instrument_row(ui, "OCEAN", ocean);
if self.advanced_controls {                        widgets::instrument_row(
                            ui,
                            "WATER BUDGET",
                            format!(
                                "{:.0}%",
                                self.derived.ocean_fraction * (1.0 - self.water_loss) * 100.0
                            ),
                        );
                        widgets::instrument_row(
                            ui,
                            "FROST LINE",
                            format!("{:.1} AU", self.derived.frost_line_au),
                        );
                        widgets::instrument_row(
                            ui,
                            "ISOLATION M",
                            format!("{:.2} M⊕", self.derived.isolation_mass),
                        );

                        if self.params.mass_earth > self.derived.isolation_mass * 15.0 {
                            ui.add_space(6.0);
                            widgets::callout(
                                ui,
                                "NOTICE",
                                &format!(
                                    "Mass {:.1} M⊕ exceeds isolation mass {:.2} M⊕ — requires migration.",
                                    self.params.mass_earth, self.derived.isolation_mass
                                ),
                                theme::ACCENT,
                            );
                        }}

                        widgets::section_header(ui, "export");
                        ui.label(RichText::new("NAME").small().color(theme::TEXT_FAINT));
                        ui.add(
                            egui::TextEdit::singleline(&mut self.planet_name)
                                .desired_width(f32::INFINITY),
                        );

                        self.export_controls(ui);
                        self.turntable_controls(ui);
                    });
            });
    }

    /// Where exports go: a folder of the user's choice.
    #[cfg(not(target_arch = "wasm32"))]
    fn export_folder_controls(&mut self, ui: &mut egui::Ui) {
        widgets::section_header(ui, "folder");
        ui.horizontal(|ui| {
            let is_exporting = self.export_handle.is_some();
            if ui
                .add_enabled(!is_exporting, egui::Button::new("Choose…"))
                .on_hover_text("Pick the folder exports are written into")
                .clicked()
            {
                self.pick_export_dir();
            }
            if self.export_dir.is_some()
                && ui
                    .add_enabled(!is_exporting, egui::Button::new("Reset"))
                    .on_hover_text("Export to ./output again")
                    .clicked()
            {
                self.export_dir = None;
            }
        });
        let root = self.export_root();
        ui.label(
            RichText::new(root.join(&self.planet_name).display().to_string())
                .monospace()
                .size(10.5)
                .color(theme::TEXT_FAINT),
        )
        .on_hover_text(root.display().to_string());
    }

    /// Browsers save exports as one download; larger maps than 2K need more
    /// memory than a browser tab gets.
    #[cfg(target_arch = "wasm32")]
    fn export_folder_controls(&mut self, ui: &mut egui::Ui) {
        ui.label(
            RichText::new(format!("Downloads as {}.zip", self.planet_name))
                .small()
                .color(theme::TEXT_FAINT),
        );
        // A new tab, because leaving the page would lose the current planet.
        ui.add(
            egui::Hyperlink::from_label_and_url(
                RichText::new("4K to 16K: use the desktop app").small(),
                "https://github.com/ra100/planet-gen/releases/latest",
            )
            .open_in_new_tab(true),
        );
    }

    /// Folder, resolution, layers and the export button.
    fn export_controls(&mut self, ui: &mut egui::Ui) {
        self.export_folder_controls(ui);

        widgets::section_header(ui, "resolution");
        let res_opts: Vec<(u32, &'static str)> = if cfg!(target_arch = "wasm32") {
            vec![(1024, "1K"), (2048, "2K")]
        } else {
            vec![(2048, "2K"), (4096, "4K"), (8192, "8K"), (16384, "16K")]
        };
        if let Some(res) = widgets::chip_bar(ui, &res_opts, self.export_resolution) {
            self.export_resolution = res;
        }
        ui.label(
            RichText::new(format!(
                "{} × {} pixels",
                self.export_resolution * 2,
                self.export_resolution,
            ))
            .small()
            .color(theme::TEXT_FAINT),
        );

        widgets::section_header(ui, "layers");
        {
            let flags = [
                &mut self.export_albedo,
                &mut self.export_ao,
                &mut self.export_roughness,
                &mut self.export_clouds,
                &mut self.export_height,
                &mut self.export_emission,
                &mut self.export_water_mask,
                &mut self.export_normals,
            ];
            for (flag, (label, file)) in flags.into_iter().zip(EXPORT_LAYERS) {
                ui.horizontal(|ui| {
                    ui.checkbox(flag, RichText::new(*label).color(theme::TEXT));
                    ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
                        ui.label(
                            RichText::new(*file)
                                .monospace()
                                .size(10.5)
                                .color(theme::TEXT_FAINT),
                        );
                    });
                });
            }
        }
        if self.export_albedo && (self.advanced_controls || self.export_bake_ao) {
            ui.indent("albedo_extras", |ui| {
                ui.checkbox(
                    &mut self.export_bake_ao,
                    RichText::new("Bake AO into albedo").color(theme::TEXT),
                )
                .on_hover_text(
                    "Darken albedo.png in valleys and basins using the smooth, hill-scale AO",
                );
                if self.export_bake_ao {
                    widgets::slider_row(
                        ui,
                        &mut self.export_bake_ao_strength,
                        0.0..=1.0,
                        Param::new(
                            "AO strength",
                            "How strongly the AO darkens albedo. 1 multiplies albedo by the full AO",
                            0.6,
                        )
                        .with(2, ""),
                    );
                }
            });
        }
        let cloud_extras = self.export_cloud_reconstruction || self.export_cloud_drivers;
        if self.export_clouds && (self.advanced_controls || cloud_extras) {
            ui.indent("cloud_extras", |ui| {
                ui.checkbox(
                    &mut self.export_cloud_reconstruction,
                    RichText::new("Reconstruction (clouds.exr)").color(theme::TEXT),
                );
                ui.checkbox(
                    &mut self.export_cloud_drivers,
                    RichText::new("Cloud + climate drivers").color(theme::TEXT),
                );
            });
        }
        if self.advanced_controls {
            widgets::dim(
                ui,
                "Clouds export: cloud_density.exr (optical depth), cloud_height.exr (0–1 + km) and wind_drivers.exr; clouds.exr and the cloud/climate drivers are optional.",
            );
        }

        let is_exporting = self.export_handle.is_some();
        let has_layers = self.export_layer_flags().iter().any(|f| *f);
        ui.add_space(6.0);
        if is_exporting {
            let elapsed = self
                .export_started
                .map(|started| export::format_duration(started.elapsed()))
                .unwrap_or_default();
            ui.add(
                egui::ProgressBar::new(self.export_progress).text(
                    RichText::new(format!(
                        "{:.0}% · {} · {elapsed} elapsed",
                        self.export_progress * 100.0,
                        self.export_eta_text()
                    ))
                    .small(),
                ),
            );
            ui.label(
                RichText::new(&self.export_status)
                    .small()
                    .color(theme::TEXT_DIM),
            );
            self.export_step_list(ui);
            if ui.button("Cancel export").clicked()
                && let Some(ref handle) = self.export_handle
            {
                handle
                    .cancel
                    .store(true, std::sync::atomic::Ordering::Relaxed);
                self.export_status = format!(
                    "Cancelling export to {} (layers: {}).",
                    self.export_destination, self.export_layers
                );
            }
        } else {
            let recording = self.turntable.is_some();
            let button = widgets::primary_button(ui, "EXPORT TEXTURES", has_layers && !recording);
            let clicked = button.clicked();
            if recording {
                button.on_disabled_hover_text("Wait for the turntable to finish");
            } else if !has_layers {
                button.on_disabled_hover_text("Select at least one export layer");
            } else if clicked {
                self.start_export();
            }
            if self.export_done_ok {
                ui.add_space(4.0);
                widgets::callout(
                    ui,
                    "DONE",
                    &format!("Export complete: {}", self.export_destination),
                    theme::OK,
                );
            }
        }
    }

    /// A full turn of the planet as numbered pictures.
    fn turntable_controls(&mut self, ui: &mut egui::Ui) {
        widgets::section_header(ui, "turntable");
        if let Some(turntable) = &self.turntable {
            let left =
                export::estimate_remaining(turntable.started.elapsed(), turntable.fraction())
                    .map(|left| format!(" · ~{} left", export::format_duration(left)))
                    .unwrap_or_default();
            ui.add(
                egui::ProgressBar::new(turntable.fraction()).text(
                    RichText::new(format!(
                        "frame {} of {}{left}",
                        turntable.written, turntable.frames
                    ))
                    .small(),
                ),
            );
            widgets::dim(ui, "Changing the planet stops the turntable.");
            if ui.button("Cancel turntable").clicked() {
                self.stop_turntable("cancelled, no frames kept.");
            }
            return;
        }

        ui.label(RichText::new("FRAMES").small().color(theme::TEXT_FAINT));
        let frames = [(60, "60"), (120, "120"), (240, "240"), (480, "480")];
        if let Some(frames) = widgets::chip_bar(ui, &frames, self.turntable_frames) {
            self.turntable_frames = frames;
        }
        ui.label(RichText::new("SIZE").small().color(theme::TEXT_FAINT));
        // Browsers hold every frame in memory until the download.
        let sizes: &[(u32, &'static str)] = if cfg!(target_arch = "wasm32") {
            &[(512, "512"), (1024, "1K")]
        } else {
            &[(512, "512"), (1024, "1K"), (2048, "2K")]
        };
        if let Some(size) = widgets::chip_bar(ui, sizes, self.turntable_size) {
            self.turntable_size = size;
        }
        widgets::dim(
            ui,
            &format!(
                "One full turn of the current view as PNG frames that loop: {} seconds at {} fps.",
                self.turntable_frames as f32 / turntable::FRAMES_PER_SECOND as f32,
                turntable::FRAMES_PER_SECOND,
            ),
        );
        ui.add_space(6.0);
        let button = widgets::primary_button(ui, "SAVE TURNTABLE", self.can_start_turntable());
        if button.clicked() {
            self.start_turntable(ui.ctx());
        }
        button.on_disabled_hover_text("Wait until the planet is ready and no export is running");
        if let Some((ok, text)) = &self.turntable_result {
            ui.add_space(4.0);
            let (glyph, color) = if *ok {
                ("DONE", theme::OK)
            } else {
                ("NOTICE", theme::ACCENT)
            };
            widgets::callout(ui, glyph, text, color);
        }
    }

    /// Todo-style list of the export's steps: done, running (with its own
    /// percentage), and pending.
    fn export_step_list(&self, ui: &mut egui::Ui) {
        ui.add_space(2.0);
        for (index, label) in self.export_steps.iter().enumerate() {
            let (glyph, color, detail) = match index.cmp(&self.export_step) {
                std::cmp::Ordering::Less => ("✔", theme::OK, String::new()),
                std::cmp::Ordering::Equal => (
                    "●",
                    theme::ACCENT,
                    format!("  {:.0}%", self.export_step_fraction * 100.0),
                ),
                std::cmp::Ordering::Greater => ("●", theme::EDGE_STRONG, String::new()),
            };
            let text_color = if index == self.export_step {
                theme::TEXT
            } else {
                theme::TEXT_DIM
            };
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = 6.0;
                ui.label(RichText::new(glyph).small().color(color));
                ui.label(
                    RichText::new(format!("{label}{detail}"))
                        .small()
                        .color(text_color),
                );
            });
        }
    }

    fn hud_overlay(&self, ctx: &egui::Context) {
        // Anchor to the canvas captured this frame; skip until it exists.
        if !self.hud_rect.is_finite() {
            return;
        }
        let mode = view_mode_info(self.view_mode);
        let group = match mode.group {
            ViewGroup::Shaded => "SHADING",
            ViewGroup::Maps => "EXPORT MAP",
            ViewGroup::Debug => "DEBUG",
        };
        widgets::hud_chip(
            ctx,
            egui::Id::new("hud_mode"),
            self.hud_rect,
            egui::Align2::LEFT_TOP,
            16.0,
            |ui| {
                ui.label(
                    RichText::new(format!("{group} · {}", mode.label))
                        .monospace()
                        .size(10.5)
                        .color(theme::TEXT_DIM),
                );
            },
        );
        if self.compiled != Compiled::Everything {
            let text = match self.compiled {
                Compiled::WithoutClouds => "COMPILING CLOUDS",
                _ => "COMPILING SHADERS",
            };
            widgets::hud_chip(
                ctx,
                egui::Id::new("hud_compiling"),
                self.hud_rect,
                egui::Align2::LEFT_BOTTOM,
                16.0,
                |ui| {
                    ui.horizontal(|ui| {
                        ui.spinner();
                        ui.label(
                            RichText::new(text)
                                .monospace()
                                .size(10.5)
                                .color(theme::TEXT),
                        );
                    });
                },
            );
        }
        widgets::hud_chip(
            ctx,
            egui::Id::new("hud_zoom"),
            self.hud_rect,
            egui::Align2::RIGHT_BOTTOM,
            16.0,
            |ui| {
                ui.label(
                    RichText::new(format!("ZOOM {:.0}%", self.zoom * 100.0))
                        .monospace()
                        .size(10.5)
                        .color(theme::TEXT_DIM),
                );
            },
        );
    }

    fn help_window(&mut self, ctx: &egui::Context) {
        if !self.show_help {
            return;
        }
        egui::Window::new("SHORTCUTS")
            .open(&mut self.show_help)
            .default_pos([520.0, 160.0])
            .resizable(false)
            .show(ctx, |ui| {
                let rows: &[(&str, &str)] = &[
                    ("N", "Randomize seed"),
                    ("R", "Reset view"),
                    ("S", "Save as… dialog (remembers folder)"),
                    ("Ctrl/⌘ S", "Save: overwrite current file"),
                    ("Ctrl/⌘ ⇧ S", "Save next version (abc.001 → abc.002)"),
                    ("L", "Load… dialog (last folder), or drop a file"),
                    ("P", "Save the viewport as a PNG"),
                    ("C", "Copy a link to this planet"),
                    ("Ctrl/⌘ Z", "Undo"),
                    ("Ctrl/⌘ ⇧ Z", "Redo (also Ctrl/⌘ Y)"),
                    ("← → ↑ ↓", "Rotate planet"),
                    ("+ / −", "Zoom in / out"),
                    ("Drag", "Rotate planet"),
                    ("Scroll", "Zoom toward cursor"),
                    ("Middle-drag", "Pan viewport"),
                    ("Double-click", "Reset zoom & pan"),
                    ("Drag a number", "Change it in small steps"),
                    ("Ctrl-drag a number", "Change it in finer steps"),
                    ("Click a number", "Type a value"),
                    ("Double-click a slider", "Back to its default"),
                    ("F1 / ?", "Toggle this help"),
                    ("Esc", "Close help"),
                ];
                for (key, desc) in rows {
                    ui.horizontal(|ui| {
                        widgets::key_cap(ui, key);
                        ui.label(RichText::new(*desc).color(theme::TEXT_DIM));
                    });
                }
            });
    }
}

impl eframe::App for PlanetGenApp {
    fn raw_input_hook(&mut self, _ctx: &egui::Context, raw_input: &mut egui::RawInput) {
        // A slow frame batches the release with later cursor moves; end the
        // batch at the release so sliders don't jump to the final cursor.
        if !self.deferred_input.is_empty() {
            let new_events = std::mem::take(&mut raw_input.events);
            raw_input.events = std::mem::take(&mut self.deferred_input);
            raw_input.events.extend(new_events);
        }
        crate::ui::input::split_at_pointer_release(&mut raw_input.events, &mut self.deferred_input);
    }

    fn save(&mut self, storage: &mut dyn eframe::Storage) {
        let dir = self
            .export_dir
            .as_ref()
            .map(|dir| dir.display().to_string());
        storage.set_string(EXPORT_DIR_KEY, dir.unwrap_or_default());
        storage.set_string(ADVANCED_CONTROLS_KEY, self.advanced_controls.to_string());
    }

    fn persist_egui_memory(&self) -> bool {
        false
    }

    fn update(&mut self, ctx: &egui::Context, _frame: &mut eframe::Frame) {
        // Expire transient save/load feedback.
        if let Some((_, _, until)) = &self.file_msg {
            let left = until.saturating_duration_since(web_time::Instant::now());
            if left.is_zero() {
                self.file_msg = None;
            } else {
                // An idle app draws no frames; wake it to clear the message.
                ctx.request_repaint_after(left);
            }
        }
        if !self.deferred_input.is_empty() {
            ctx.request_repaint();
        }
        // Browser GPU work finishes between frames; pick up its results.
        self.poll_terrain_job();
        self.poll_erosion_job();
        self.poll_rivers_job();
        self.poll_planet_file_pick();
        self.poll_image_job();
        self.open_dropped_file(ctx);
        if let Some(error) = self
            .uncaptured_error
            .lock()
            .ok()
            .and_then(|mut slot| slot.take())
        {
            self.gpu_error = Some(error);
        }
        self.handle_keyboard_shortcuts(ctx);
        self.sync_window_title(ctx);

        // One-shot response to a fatal GPU error: the device is lost, so stop
        // all GPU work (cancel any running export, drop pending generation)
        // and keep the UI alive with an explanatory banner.
        if self.gpu_failed.load(Ordering::Relaxed) && !self.gpu_device_lost {
            self.gpu_device_lost = true;
            if let Some(handle) = self.export_handle.take() {
                handle.cancel.store(true, Ordering::Relaxed);
            }
            self.stop_turntable("the GPU device was lost.");
            self.needs_terrain = false;
            self.terrain_pending = false;
            self.terrain_job = None;
            self.erosion_job = None;
            self.rivers_due = false;
            self.rivers_job = None;
            self.erosion_remaining = 0;
            self.needs_render = false;
            self.gpu_error = Some(
                "GPU out of memory — device lost. Free VRAM (close other GPU apps) and restart the app."
                    .into(),
            );
        }

        if self.export_handle.is_some() {
            self.poll_export();
            ctx.request_repaint();
        }

        // GPU error banner (declared first => sits above everything else).
        let mut dismiss_error = false;
        if let Some(ref err) = self.gpu_error.clone() {
            egui::TopBottomPanel::top("gpu_error").show(ctx, |ui| {
                ui.horizontal(|ui| {
                    widgets::callout(ui, "ERROR", &format!("GPU error: {err}"), theme::DANGER);
                    if ui
                        .small_button(RichText::new("DISMISS").color(theme::TEXT_DIM))
                        .clicked()
                    {
                        dismiss_error = true;
                    }
                });
            });
        }
        if dismiss_error {
            self.gpu_error = None;
        }

        self.top_bar(ctx);
        self.status_bar(ctx);
        self.controls_panel(ctx);
        self.inspector_panel(ctx);
        self.viewport_header(ctx);

        egui::CentralPanel::default()
            .frame(egui::Frame::new().fill(theme::BG_DEEP).inner_margin(14.0))
            .show(ctx, |ui| {
                // Square canvas region (also the anchor rect for HUD chips).
                let all = ui.available_rect_before_wrap();
                let side = all.width().min(all.height()).max(64.0);
                let rect = egui::Rect::from_center_size(all.center(), egui::vec2(side, side));
                self.hud_rect = rect;
                let render_size = ((side * ctx.pixels_per_point()).ceil() as u32).clamp(
                    64,
                    self.gpu.device.limits().max_texture_dimension_2d.min(4096),
                );
                if self.viewport_render_size != render_size {
                    self.viewport_render_size = render_size;
                    self.needs_render = true;
                }

                if self.cached_cubemap_view.is_some() {
                    let response = ui.allocate_rect(rect, egui::Sense::click_and_drag());

                    ui.painter().image(
                        self.texture_id,
                        rect,
                        egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                        egui::Color32::WHITE,
                    );

                    // Left-drag: rotate planet.
                    if response.dragged_by(egui::PointerButton::Primary) {
                        let delta = response.drag_delta();
                        self.apply_view_rotation(-delta.y * 0.01, delta.x * 0.01);
                        self.needs_render = true;
                    }

                    // Middle-drag: pan viewport.
                    if response.dragged_by(egui::PointerButton::Middle) {
                        let delta = response.drag_delta();
                        let ndc_per_pixel = 2.0 / (0.85 * side);
                        self.pan[0] += delta.x * ndc_per_pixel;
                        self.pan[1] += delta.y * ndc_per_pixel;
                        self.needs_render = true;
                    }

                    // Scroll: zoom toward cursor position.
                    if response.hovered() {
                        let scroll = ui.input(|i| i.smooth_scroll_delta.y);
                        if scroll != 0.0 {
                            let zoom_old = self.zoom;
                            let zoom_new = (zoom_old * (1.0 + scroll * 0.005)).clamp(0.1, 20.0);
                            if let Some(cursor_pos) = response.hover_pos() {
                                let cx = (cursor_pos.x - rect.min.x) / rect.width() - 0.5;
                                let cy = (cursor_pos.y - rect.min.y) / rect.height() - 0.5;
                                let sndc_x = cx * 2.0 / 0.85;
                                let sndc_y = cy * 2.0 / 0.85;
                                let ratio = zoom_new / zoom_old;
                                self.pan[0] = sndc_x - (sndc_x - self.pan[0]) * ratio;
                                self.pan[1] = sndc_y - (sndc_y - self.pan[1]) * ratio;
                            }
                            self.zoom = zoom_new;
                            self.needs_render = true;
                        }
                    }

                    // Double-click: reset zoom and pan.
                    if response.double_clicked() {
                        self.zoom = 1.0;
                        self.pan = [0.0, 0.0];
                        self.needs_render = true;
                    }
                } else {
                    let row = egui::Rect::from_center_size(rect.center(), egui::vec2(side, 48.0));
                    ui.scope_builder(egui::UiBuilder::new().max_rect(row), |ui| {
                        ui.vertical_centered(|ui| {
                            ui.spinner();
                            ui.label(
                                RichText::new("GENERATING TERRAIN")
                                    .monospace()
                                    .size(10.5)
                                    .color(theme::TEXT_FAINT),
                            );
                        });
                    });
                }

                // Loading scrim — only after 1s so quick edits never flash.
                if self.terrain_notice_is_due() {
                    ui.painter().rect_filled(
                        ui.max_rect(),
                        0.0,
                        egui::Color32::from_black_alpha(70),
                    );
                }
            });

        // Loading pill floats over the scrim (elevated, instrument style).
        if self.terrain_notice_is_due() {
            let (text, share) = self.terrain_notice();
            widgets::hud_chip(
                ctx,
                egui::Id::new("hud_loading"),
                self.hud_rect,
                egui::Align2::CENTER_CENTER,
                0.0,
                |ui| widgets::progress_notice(ui, text, share),
            );
        }

        self.hud_overlay(ctx);
        if ctx.input(|input| !input.raw.hovered_files.is_empty()) {
            widgets::hud_chip(
                ctx,
                egui::Id::new("hud_drop"),
                self.hud_rect,
                egui::Align2::CENTER_CENTER,
                0.0,
                |ui| {
                    ui.label(
                        RichText::new("DROP TO LOAD PLANET")
                            .monospace()
                            .size(11.0)
                            .color(theme::TEXT),
                    );
                },
            );
        }
        self.help_window(ctx);

        // Two-frame terrain generation:
        // Frame 1: needs_terrain=true → set terrain_pending, paint overlay, request repaint
        // Frame 2: terrain_pending=true → do the actual blocking work
        // This ensures the overlay is visible before the UI freezes.
        if self.needs_terrain && !self.terrain_pending {
            self.terrain_pending = true;
            self.needs_terrain = false;
            self.terrain_start = Some(web_time::Instant::now());
            ctx.request_repaint();
        } else if self.terrain_pending
            && self.export_handle.is_none()
            && !self.gpu_job_in_flight()
            && !self.gpu_failed.load(Ordering::Relaxed)
        {
            self.terrain_pending = false;
            self.regenerate_terrain();
        }
        // Progressive erosion: apply one batch per frame, but skip when mouse is
        // pressed to avoid blocking input processing (prevents slider sticking)
        let mouse_busy = ctx.input(|i| i.pointer.any_pressed() || i.pointer.any_down());
        if self.rivers_due {
            if self.export_handle.is_none() && !mouse_busy {
                self.start_rivers();
            }
            ctx.request_repaint();
        } else if self.erosion_remaining > 0
            && self.rivers_job.is_none()
            && self.export_handle.is_none()
            && !self.gpu_job_in_flight()
            && !mouse_busy
            && !self.gpu_failed.load(Ordering::Relaxed)
        {
            self.erode_batch();
            ctx.request_repaint();
        } else if self.erosion_remaining > 0 && self.rivers_job.is_none() {
            ctx.request_repaint(); // retry next frame when mouse released
        }
        if self.terrain_is_coming() {
            // The notice has to appear and its bar to grow while nobody moves the mouse.
            const NOTICE_REFRESH: std::time::Duration = std::time::Duration::from_millis(100);
            ctx.request_repaint_after(NOTICE_REFRESH);
        }
        // Weather spinup is paused while an export runs: start_export released
        // the weather cubemaps, and restore_preview_after_export re-requests them.
        let weather_busy =
            if self.gpu_failed.load(Ordering::Relaxed) || self.export_handle.is_some() {
                false
            } else {
                self.poll_weather()
            };
        self.weather_busy = weather_busy;
        if weather_busy {
            ctx.request_repaint();
        }
        if self.export_handle.is_none() && !self.gpu_failed.load(Ordering::Relaxed) {
            self.draw_viewport(ctx);
        }
        self.poll_turntable(ctx);
        // A drag or typed edit becomes one undo step when it ends.
        if !mouse_busy && !ctx.wants_keyboard_input() {
            let settings = self.collect_settings();
            self.history.record(&settings);
        }
    }

    #[cfg(target_arch = "wasm32")]
    fn on_exit(&mut self) {
        self.render_state
            .renderer
            .write()
            .free_texture(&self.texture_id);
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn on_exit(&mut self, _gl: Option<&eframe::glow::Context>) {
        self.render_state
            .renderer
            .write()
            .free_texture(&self.texture_id);
    }
}
/// Incremental view-space rotation Rx(pitch)·Ry(yaw): tilt about the viewer's
/// horizontal axis and yaw about the viewer's vertical axis, independent of
/// the orientation accumulated so far.
fn rot3_view_delta(pitch: f32, yaw: f32) -> [[f32; 3]; 3] {
    let (sp, cp) = pitch.sin_cos();
    let (sy, cy) = yaw.sin_cos();
    [
        [cy, 0.0, sy],
        [sp * sy, cp, -sp * cy],
        [-cp * sy, sp, cp * cy],
    ]
}

/// Identity orientation for the view-space rotation accumulator.
const IDENTITY3: [[f32; 3]; 3] = [[1.0, 0.0, 0.0], [0.0, 1.0, 0.0], [0.0, 0.0, 1.0]];

/// Row-major 3×3 matrix product.
/// The view that has the planet's point `center` (unit vector) in the middle,
/// with the planet's axis of zero tilt upright.
fn rot3_facing([x, y, z]: [f32; 3]) -> [[f32; 3]; 3] {
    let flat = x.hypot(z);
    // Over a pole any direction may point right.
    let (sin, cos) = if flat > 1e-4 {
        (x / flat, z / flat)
    } else {
        (0.0, 1.0)
    };
    [[cos, 0.0, -sin], [-y * sin, flat, -y * cos], [x, y, z]]
}

fn rot3_mul(a: &[[f32; 3]; 3], b: &[[f32; 3]; 3]) -> [[f32; 3]; 3] {
    let mut out = [[0.0f32; 3]; 3];
    for i in 0..3 {
        for j in 0..3 {
            out[i][j] = a[i][0] * b[0][j] + a[i][1] * b[1][j] + a[i][2] * b[2][j];
        }
    }
    out
}

/// Re-orthonormalize rows via Gram–Schmidt so float drift never accumulates
/// into skew/scale in the orientation matrix.
fn rot3_orthonormalize(m: &[[f32; 3]; 3]) -> [[f32; 3]; 3] {
    fn dot(a: [f32; 3], b: [f32; 3]) -> f32 {
        a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
    }
    fn norm(v: [f32; 3]) -> Option<[f32; 3]> {
        let len = dot(v, v).sqrt();
        (len > 1e-6).then(|| [v[0] / len, v[1] / len, v[2] / len])
    }
    fn cross(a: [f32; 3], b: [f32; 3]) -> [f32; 3] {
        [
            a[1] * b[2] - a[2] * b[1],
            a[2] * b[0] - a[0] * b[2],
            a[0] * b[1] - a[1] * b[0],
        ]
    }
    let Some(r0) = norm(m[0]) else {
        return IDENTITY3;
    };
    let r1_raw = [
        m[1][0] - r0[0] * dot(m[1], r0),
        m[1][1] - r0[1] * dot(m[1], r0),
        m[1][2] - r0[2] * dot(m[1], r0),
    ];
    let Some(r1) = norm(r1_raw) else {
        return IDENTITY3;
    };
    // Keep right-handed: derive the third row from the first two.
    [r0, r1, cross(r0, r1)]
}

/// Saves a file: natively to `path`, in the browser as a download of type
/// `mime` named after its file name.
fn store_file(path: &std::path::Path, mime: &str, bytes: &[u8]) -> Result<(), String> {
    #[cfg(target_arch = "wasm32")]
    {
        let name = path.file_name().map_or_else(
            || "planet.json".to_owned(),
            |n| n.to_string_lossy().into_owned(),
        );
        crate::web::download_bytes(&name, mime, bytes)
    }
    #[cfg(not(target_arch = "wasm32"))]
    {
        let _ = mime;
        write_atomically(path, bytes).map_err(|e| e.to_string())
    }
}

/// Encodes square, display-encoded RGBA rows as an opaque PNG.
fn encode_png(rgba: &[u8], size: u32) -> Result<Vec<u8>, String> {
    let rgb: Vec<u8> = rgba
        .chunks_exact(4)
        .flat_map(|pixel| [pixel[0], pixel[1], pixel[2]])
        .collect();
    let mut png = std::io::Cursor::new(Vec::new());
    image::write_buffer_with_format(
        &mut png,
        &rgb,
        size,
        size,
        image::ExtendedColorType::Rgb8,
        image::ImageFormat::Png,
    )
    .map_err(|e| e.to_string())?;
    Ok(png.into_inner())
}

/// Write `bytes` to `path` via a temporary file in the same folder and a
/// rename, so a failed or interrupted save never leaves a truncated file.
#[cfg(not(target_arch = "wasm32"))]
fn write_atomically(path: &std::path::Path, bytes: &[u8]) -> std::io::Result<()> {
    let name = path
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_default();
    let tmp = path.with_file_name(format!(".{name}.tmp"));
    let result = std::fs::write(&tmp, bytes).and_then(|()| std::fs::rename(&tmp, path));
    if result.is_err() {
        let _ = std::fs::remove_file(&tmp);
    }
    result
}

/// Terrain resolution the app starts with. In the browser `?preview=low` lets
/// slower GPUs start smaller. Sizes in pixels work too: 256 is for tests.
fn initial_preview_resolution() -> u32 {
    #[cfg(target_arch = "wasm32")]
    if let Some(resolution) = crate::web::query_param("preview")
        .as_deref()
        .and_then(preview_size)
    {
        return resolution;
    }
    crate::preview::DEFAULT_PREVIEW_SIZE
}

/// The preview size that `?preview=` names: a quality or a size in pixels.
#[cfg(any(target_arch = "wasm32", test))]
fn preview_size(value: &str) -> Option<u32> {
    let quality = PREVIEW_QUALITIES
        .iter()
        .find(|(_, label)| label.eq_ignore_ascii_case(value))
        .map(|(size, _)| *size);
    quality.or_else(|| {
        value
            .parse()
            .ok()
            .filter(|size| [256, 512, 768, 1024, 2048].contains(size))
    })
}

/// A new seed below one billion, taken from the clock. Browsers only offer
/// milliseconds, so the whole time is mixed rather than its sub-second part,
/// which would leave them 1000 possible seeds.
fn rand_seed() -> u32 {
    use web_time::{SystemTime, UNIX_EPOCH};
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_nanos();
    seed_from_nanos(nanos as u64)
}

/// The SplitMix64 finalizer, so neighbouring times give unrelated seeds.
fn seed_from_nanos(nanos: u64) -> u32 {
    let mut mixed = (nanos ^ (nanos >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
    mixed = (mixed ^ (mixed >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
    ((mixed ^ (mixed >> 31)) % 1_000_000_000) as u32
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::export::{ExportConfig, ExportLayers, run_export};
    use crate::scene::derive_terrain_params;

    #[test]
    fn the_address_names_a_preview_quality_or_size() {
        assert_eq!(preview_size("low"), Some(512));
        assert_eq!(preview_size("HIGH"), Some(1024));
        assert_eq!(preview_size("256"), Some(256));
        assert_eq!(preview_size("300"), None);
    }

    #[test]
    fn millisecond_clocks_give_distinct_seeds() {
        let start = 1_798_000_000_000_u64;
        let seeds: std::collections::HashSet<u32> = (start..start + 5000)
            .map(|millis| seed_from_nanos(millis * 1_000_000))
            .collect();
        assert!(seeds.len() > 4990, "only {} distinct seeds", seeds.len());
    }

    #[test]
    fn atomic_write_replaces_file_and_leaves_no_temp() {
        let dir = std::env::temp_dir().join(format!("planet-gen-save-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let path = dir.join("abc.001.json");
        write_atomically(&path, b"first").unwrap();
        write_atomically(&path, b"second").unwrap();
        assert_eq!(std::fs::read(&path).unwrap(), b"second");
        let names: Vec<_> = std::fs::read_dir(&dir)
            .unwrap()
            .map(|e| e.unwrap().file_name())
            .collect();
        assert_eq!(names, vec![std::ffi::OsString::from("abc.001.json")]);
        std::fs::remove_dir_all(&dir).unwrap();
    }

    fn apply_vec(m: &[[f32; 3]; 3], v: [f32; 3]) -> [f32; 3] {
        let mut out = [0.0f32; 3];
        for (i, o) in out.iter_mut().enumerate() {
            *o = m[i][0] * v[0] + m[i][1] * v[1] + m[i][2] * v[2];
        }
        out
    }

    fn transpose3(m: &[[f32; 3]; 3]) -> [[f32; 3]; 3] {
        [
            [m[0][0], m[1][0], m[2][0]],
            [m[0][1], m[1][1], m[2][1]],
            [m[0][2], m[1][2], m[2][2]],
        ]
    }

    /// The core regression: a vertical drag must move surface features along
    /// the screen's vertical axis *no matter what yaw was applied first*.
    /// With the old Euler accumulation (Ry·Rx) this failed at yaw = 90°,
    /// where "pitch" rotated about a planet axis swung into depth.
    #[test]
    fn vertical_drag_tilts_about_viewer_axis_after_any_yaw() {
        let center_ray = [0.0f32, 0.0, 1.0];
        for yaw_deg in [0i32, 45, 90, 135, 180] {
            let yaw = yaw_deg as f32 * std::f32::consts::PI / 180.0;
            let s1 = rot3_view_delta(0.0, yaw);
            // Feature visible at screen center: Sᵀ·v = p.
            let p = apply_vec(&transpose3(&s1), center_ray);
            let s2 = rot3_mul(&rot3_view_delta(0.25, 0.0), &s1);
            let v_new = apply_vec(&s2, p);
            let disp = [v_new[0] - center_ray[0], v_new[1] - center_ray[1]];
            assert!(
                disp[0].abs() < 1e-5,
                "yaw {yaw_deg}°: horizontal drift {}",
                disp[0]
            );
            assert!(disp[1].abs() > 1e-3, "yaw {yaw_deg}°: pitch did nothing");
        }
    }

    /// Symmetric guarantee: a horizontal drag spins about the viewer's
    /// vertical axis regardless of any tilt applied first.
    #[test]
    fn horizontal_drag_yaws_about_viewer_axis_after_any_pitch() {
        let center_ray = [0.0f32, 0.0, 1.0];
        for pitch_deg in [0i32, 40, 80, -60] {
            let pitch = pitch_deg as f32 * std::f32::consts::PI / 180.0;
            let s1 = rot3_view_delta(pitch, 0.0);
            let p = apply_vec(&transpose3(&s1), center_ray);
            let s2 = rot3_mul(&rot3_view_delta(0.0, 0.25), &s1);
            let v_new = apply_vec(&s2, p);
            let disp = [v_new[0] - center_ray[0], v_new[1] - center_ray[1]];
            assert!(
                disp[1].abs() < 1e-5,
                "pitch {pitch_deg}°: vertical drift {}",
                disp[1]
            );
            assert!(disp[0].abs() > 1e-3, "pitch {pitch_deg}°: yaw did nothing");
        }
    }

    /// The accumulator must stay a proper rotation under long drag sessions.
    #[test]
    fn facing_a_point_puts_it_in_the_middle_of_the_view() {
        for center in [[0.48, 0.6, 0.64], [-0.8, -0.6, 0.0], [0.0, 1.0, 0.0]] {
            let rot = rot3_facing(center);
            let seen = rot.map(|row| row.iter().zip(center).map(|(a, b)| a * b).sum::<f32>());
            for (seen, middle) in seen.iter().zip([0.0, 0.0, 1.0]) {
                assert!((seen - middle).abs() < 1e-5, "{center:?} seen at {seen}");
            }
            for (row, fixed) in rot.iter().zip(rot3_orthonormalize(&rot)) {
                for (a, b) in row.iter().zip(fixed) {
                    assert!((a - b).abs() < 1e-5);
                }
            }
        }
    }

    #[test]
    fn rotation_stays_orthonormal_under_many_updates() {
        let mut s = IDENTITY3;
        let mut x = 0x1234_5678u32;
        for _ in 0..5000 {
            x = x.wrapping_mul(1_664_525).wrapping_add(1_013_904_223);
            let a = ((x >> 8) as f32 / u32::MAX as f32 - 0.5) * 0.4;
            let b = ((x >> 20) as f32 / u32::MAX as f32 - 0.5) * 0.4;
            s = rot3_orthonormalize(&rot3_mul(&rot3_view_delta(a, b), &s));
        }
        for (i, row) in s.iter().enumerate() {
            let len: f32 = row.iter().map(|v| v * v).sum::<f32>().sqrt();
            assert!((len - 1.0).abs() < 1e-4, "row {i} length {len}");
        }
        for i in 0..3 {
            for j in 0..3 {
                let d: f32 = (0..3).map(|k| s[i][k] * s[j][k]).sum();
                assert!(
                    (d - if i == j { 1.0 } else { 0.0 }).abs() < 1e-4,
                    "rows {i},{j} dot {d}"
                );
            }
        }
    }

    #[test]
    fn zero_delta_is_a_no_op() {
        let d = rot3_view_delta(0.0, 0.0);
        assert_eq!(d, IDENTITY3);
    }

    fn export_config(output_dir: std::path::PathBuf, planet_name: &str) -> ExportConfig {
        ExportConfig {
            face_resolution: 32,
            tile_size: 16,
            output_dir,
            planet_name: planet_name.into(),
            erosion_iterations: 0,
            river_valleys: 0.0,
            glaciers: 0.0,
            layers: ExportLayers {
                height: true,
                albedo: false,
                ao: false,
                normals: false,
                roughness: false,
                water_mask: false,
                clouds: false,
                emission: false,
                cloud_reconstruction: false,
                cloud_drivers: false,
            },
            weather: WeatherSnapshot::default(),
            night_lights: 0.0,
            albedo_ao: None,
            cloud_thin_lift: 0.0,
            cloud_synthesis: 0.0,
            storm_intensity: crate::cloud_synthesis::DEFAULT_STORM_INTENSITY,
            lava_glow: 0.0,
            star_direction: [0.0, 0.0, 1.0],
        }
    }

    #[test]
    fn preview_export_v1_preset_preserves_non_default_plate_controls() {
        let params = PlanetParams {
            seed: 42,
            ..PlanetParams::default()
        };
        let derived = DerivedProperties::from_params(&params);
        let preview = derive_terrain_params(
            &params,
            &derived,
            1.2,
            1.3,
            0.08,
            0.7,
            0.9,
            Some(0.6),
            13,
            7,
            0.8,
            900.0,
            true,
        );
        assert_eq!(preview.num_plates_override, 13);
        assert_eq!(preview.geologic_time_myr, 900.0);
        assert!(preview.mantle_flow);
        assert_eq!(preview.num_continents, 7);
        assert_eq!(preview.continent_size_variety, 0.8);

        let gpu = GpuContext::new().expect("GPU init failed");
        let root = std::env::temp_dir().join(format!("planet-gen-parity-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (progress, _progress_rx) = std::sync::mpsc::channel();
        let exported = run_export(
            &gpu,
            &export_config(root.clone(), "preview"),
            &params,
            &derived,
            preview.continental_scale,
            0.0,
            preview,
            &progress,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("preview export failed");
        let altered = TerrainGenerationParams {
            num_plates_override: 4,
            num_continents: 1,
            continent_size_variety: 0.0,
            ..preview
        };
        let exported_altered = run_export(
            &gpu,
            &export_config(root.clone(), "altered"),
            &params,
            &derived,
            altered.continental_scale,
            0.0,
            altered,
            &progress,
            &std::sync::atomic::AtomicBool::new(false),
        )
        .expect("altered export failed");

        assert_ne!(
            std::fs::read(exported.join("height.exr")).unwrap(),
            std::fs::read(exported_altered.join("height.exr")).unwrap(),
        );
        let _ = std::fs::remove_dir_all(root);
    }
}
