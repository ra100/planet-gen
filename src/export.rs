use std::cell::RefCell;
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use bytemuck::{Pod, Zeroable};
use half::f16;
use thiserror::Error;
use web_time::Instant;
use wgpu::util::DeviceExt;

use crate::cloud_synthesis::{CloudSynthesisGpu, weather_systems_with_storms};
use crate::export_staging::{
    EquirectStage, ExportStage, StageMetadata, StagedCubemapSampler, StagedEquirectRowGenerator,
    StagedSamplerDiagnostics,
};
use crate::gpu::{GpuContext, GpuWaitError, wait_for_callback, wait_for_callback_counted};
use crate::gullies::add_gullies;
use crate::openexr_writer::AtomicScanlineExrWriter;
use crate::planet::{DerivedProperties, PlanetParams};
use crate::plates::{PlateGenParams, PlateGpu};
use crate::png_writer::{AtomicScanlinePngWriter, PngRowFormat};
use crate::preview::{GiantUniforms, PreviewUniforms, RockyUniforms, plate_motion_bytes};
use crate::rivers::{MeshCache, RiverMap, RiverNetwork};
use crate::storage;
use crate::task::Pacer;
use crate::tectonic_history::{planet_records, plate_count};
use crate::terrain_ao::{BroadAoField, albedo_bake_factor};
use crate::terrain_compute::{
    ErosionClimate, ErosionPipeline, TectonicTerrain, TerrainComputePipeline, TerrainGenParams,
    TerrainGenerationParams, WindFieldPipeline, earth_relative_rotation_rate,
};
use crate::weather::{
    WeatherFieldPipeline, WeatherSnapshot, WeatherTextures, transport_resolution,
};

// ============ Constants ============

pub const DEFAULT_EXPORT_RESOLUTION: u32 = 4096;
pub const TILE_SIZE: u32 = 1024;
pub const MAX_AO_STENCIL_RADIUS: u32 = 6;
pub const MIN_EMISSION_STENCIL_RADIUS: u32 = 3;
pub const MAX_8K_OWNED_LIVE_BYTES: u64 = 4 * 1024 * 1024 * 1024;
pub const MAX_16K_OWNED_LIVE_BYTES: u64 = 12 * 1024 * 1024 * 1024;
pub const MAX_OWNED_LIVE_BYTES: u64 = MAX_8K_OWNED_LIVE_BYTES;
pub const MESO_EROSION_RESOLUTION: u32 = 2048;
const MAX_EXPORT_WEATHER_RESOLUTION: u32 = 384;

pub const fn erosion_resolution_for_export(face_resolution: u32) -> u32 {
    if face_resolution >= 8192 {
        MESO_EROSION_RESOLUTION
    } else {
        face_resolution
    }
}

pub const fn export_weather_resolution(face_resolution: u32) -> u32 {
    if face_resolution < MAX_EXPORT_WEATHER_RESOLUTION {
        face_resolution
    } else {
        MAX_EXPORT_WEATHER_RESOLUTION
    }
}
const STAGED_SAMPLE_REGION_SIDE: u32 = 512;
/// One equirect row sweeps at most ~84 distinct 512px regions across the six
/// faces (measured at 8K). The per-worker cache must hold a full row's working
/// set or every region is re-read from disk once per row (~270x traffic).
const STAGED_SAMPLE_CACHE_REGIONS: usize = 128;
const MATERIALIZATION_CHECKPOINT_ROW_INTERVAL: u32 = 1024;
const MAX_EQUIRECT_ROW_WORKERS: usize = 8;
const ROW_QUEUE_PER_WORKER: usize = 2;
const WORKER_POLL_INTERVAL: Duration = Duration::from_millis(10);

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum QuantizedLayer {
    Albedo,
    Roughness,
    AmbientOcclusion,
    WaterMask,
}

impl QuantizedLayer {
    fn png_format(self) -> PngRowFormat {
        match self {
            Self::Albedo => PngRowFormat::Rgba8,
            Self::Roughness | Self::AmbientOcclusion => PngRowFormat::Gray16,
            Self::WaterMask => PngRowFormat::Gray8,
        }
    }

    fn channels(self) -> u32 {
        match self {
            Self::Albedo => 4,
            Self::Roughness | Self::AmbientOcclusion | Self::WaterMask => 1,
        }
    }
}

pub const fn emission_stencil_radius(face_resolution: u32) -> u32 {
    let radius = face_resolution / 100;
    if radius > MIN_EMISSION_STENCIL_RADIUS {
        radius
    } else {
        MIN_EMISSION_STENCIL_RADIUS
    }
}

pub const fn max_map_stencil_radius(face_resolution: u32) -> u32 {
    let emission = emission_stencil_radius(face_resolution);
    if MAX_AO_STENCIL_RADIUS > emission {
        MAX_AO_STENCIL_RADIUS
    } else {
        emission
    }
}

// ============ Config ============

pub struct ExportLayers {
    pub height: bool,
    pub albedo: bool,
    pub ao: bool,
    pub normals: bool,
    pub roughness: bool,
    pub water_mask: bool,
    pub clouds: bool,
    pub emission: bool,
    /// `clouds.exr`, the six-channel reconstruction export (optical depth plus
    /// geometry). Large and only needed to rebuild the solver's clouds elsewhere;
    /// `cloud_density.exr`, `cloud_height.exr` and `wind_drivers.exr` are written
    /// with `clouds` regardless.
    pub cloud_reconstruction: bool,
    /// `cloud_drivers.exr` and `climate_drivers.exr`, the per-family cloud mass
    /// and climate fields. The Blender bridge only needs `wind_drivers.exr`.
    pub cloud_drivers: bool,
}

impl Default for ExportLayers {
    fn default() -> Self {
        Self {
            height: true,
            albedo: true,
            ao: true,
            normals: true,
            roughness: true,
            water_mask: true,
            clouds: true,
            emission: true,
            cloud_reconstruction: false,
            cloud_drivers: false,
        }
    }
}

pub struct ExportConfig {
    pub face_resolution: u32,
    pub tile_size: u32,
    pub output_dir: PathBuf,
    pub planet_name: String,
    pub erosion_iterations: u32,
    /// Depth of river valleys, as in the preview (0 = none).
    pub river_valleys: f32,
    /// Depth of glacier troughs, fjords and lakes (0 = none).
    pub glaciers: f32,
    pub layers: ExportLayers,
    /// Copied at export start so UI changes cannot alter the queued weather inputs.
    pub weather: WeatherSnapshot,
    pub night_lights: f32,
    /// Bake the broad AO into `albedo.png` at this strength (0–1); `None`
    /// leaves albedo unshaded.
    pub albedo_ao: Option<f32>,
    /// Thin cloud lift (0-1) applied to the exported cloud density, as in the preview.
    pub cloud_thin_lift: f32,
    /// Cloud synthesis strength (0-1): 0 exports the weather solver's field,
    /// 1 the synthesized weather systems and cloud regimes, as in the preview.
    pub cloud_synthesis: f32,
    /// Storms > Intensity (0-1) for the synthesized tropical cyclones.
    pub storm_intensity: f32,
    /// Lava along plate boundaries (0-1), for the emission map.
    pub lava_glow: f32,
    /// Unit vector from the planet to its star in planet space
    /// (`scene::star_direction`); the magma ocean of a molten world lies below it.
    pub star_direction: [f32; 3],
}

pub const CLOUD_EXR_CHANNELS: [&str; 6] = [
    "Y",
    "coverage",
    "base_km",
    "thickness_km",
    "character",
    "cirrus",
];
/// `cloud_height.exr`: `Y` cloud top / 20 km (what PCO-style layers read as the column
/// top), `height_km` the layer midpoint, and the layer's `base_km` / `top_km`. Heights
/// follow each cloud system's layer mix rather than the pixel's, and clear texels carry
/// the heights of the cloud around them (zero far from any cloud), so the map can be
/// interpolated across cloud edges.
pub const CLOUD_HEIGHT_EXR_CHANNELS: [&str; 4] = ["Y", "height_km", "base_km", "top_km"];
pub const CLOUD_HEIGHT_SCALE_KM: f32 = 20.0;

// ============ Progress ============

/// One row of the export's step list, sent once when the export starts.
#[derive(Clone, Debug, PartialEq)]
pub struct ExportStepInfo {
    pub label: String,
}

#[derive(Clone, Debug)]
pub enum ExportProgress {
    /// The ordered steps this export will run; later `Progress` events index into it.
    Plan(Vec<ExportStepInfo>),
    /// `fraction` is the whole export in [0, 1] and never decreases; `step` is
    /// the running step's index into the plan and `step_fraction` its own progress.
    Progress {
        message: String,
        fraction: f32,
        step: usize,
        step_fraction: f32,
    },
    Complete,
    Error(String),
}

/// Remaining time from linear extrapolation of the weighted export fraction.
/// `None` until enough work is done for the estimate to mean something.
pub fn estimate_remaining(elapsed: Duration, fraction: f32) -> Option<Duration> {
    if !(0.02..1.0).contains(&fraction) || elapsed < Duration::from_secs(2) {
        return None;
    }
    let fraction = f64::from(fraction);
    Some(elapsed.mul_f64((1.0 - fraction) / fraction))
}

/// Compact `1h 02m`, `3m 05s` or `42s` duration text.
pub fn format_duration(duration: Duration) -> String {
    let seconds = duration.as_secs();
    match (seconds / 3600, seconds / 60 % 60, seconds % 60) {
        (0, 0, s) => format!("{s}s"),
        (0, m, s) => format!("{m}m {s:02}s"),
        (h, m, _) => format!("{h}h {m:02}m"),
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct ExportTimings {
    /// Wall-clock time spent generating terrain tiles; excludes plate generation.
    pub terrain_tiles_wall_ms: f64,
    /// Wall-clock time spent submitting and reading back all selected map tile batches.
    pub map_dispatch_readback_wall_ms: f64,
    /// Wall-clock time spent materializing weather inputs and completing export weather GPU work.
    pub export_weather_wall_ms: f64,
    /// Wall-clock time spent dispatching, reading back, and staging cloud tiles.
    pub cloud_tile_dispatch_readback_wall_ms: f64,
    /// Wall-clock time spent materializing staged cubemap layers into equirectangular rows.
    pub staged_equirect_materialization_wall_ms: f64,
    /// Wall-clock time spent writing final output scanlines, including row encoding.
    pub writer_output_wall_ms: f64,
    /// Wall-clock time spent finishing final output writers.
    pub writer_finish_wall_ms: f64,
    /// Wall-clock time for the complete export invocation.
    pub total_wall_ms: f64,
    pub generation_inclusive_ms: f64,
    pub erosion_inclusive_ms: f64,
    pub export_inclusive_ms: f64,
    pub generation_completed: bool,
    pub erosion_completed: bool,
    pub export_completed: bool,
    pub map_batch_metrics: MapBatchMetrics,
    pub meso_erosion_resolution: Option<u32>,
    pub meso_erosion_ms: f64,
    pub meso_erosion_completed: bool,
    pub delta_reconstruction_ms: f64,
    pub delta_reconstruction_completed: bool,
    pub staged_io_metrics: StagedIoMetrics,
    pub staged_io_completed: bool,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct StagedIoMetrics {
    pub cache_hits: u64,
    pub region_reads: u64,
    pub rows_generated: u64,
    pub row_values: u64,
    pub peak_cached_values: usize,
    pub cache_capacity_values: usize,
    /// Wall-clock time for row materialization and intermediate staging.
    pub row_generation_wall_ms: f64,
    /// Sum of worker wall-clock intervals. This can exceed wall time when workers overlap; it is not CPU time.
    pub worker_row_generation_wall_sum_ms: f64,
    pub output_write_ms: f64,
    pub output_finish_ms: f64,
    pub output_write_bytes: u64,
    pub published_file_bytes: u64,
    pub intermediate_write_ms: f64,
    pub intermediate_write_bytes: u64,
}

impl StagedIoMetrics {
    pub fn peak_cached_bytes(&self) -> u64 {
        u64::try_from(self.peak_cached_values)
            .unwrap_or(u64::MAX)
            .saturating_mul(std::mem::size_of::<f32>() as u64)
    }

    pub fn cache_capacity_bytes(&self) -> u64 {
        u64::try_from(self.cache_capacity_values)
            .unwrap_or(u64::MAX)
            .saturating_mul(std::mem::size_of::<f32>() as u64)
    }

    pub fn stage_wall_elapsed_ms(&self) -> f64 {
        // Direct EXR sinks write while row workers are still producing. The row
        // materialization timer already covers that overlap.
        let write_ms = if self.intermediate_write_bytes == 0 {
            0.0
        } else {
            self.output_write_ms
        };
        self.row_generation_wall_ms + write_ms + self.output_finish_ms
    }

    fn record(&mut self, metrics: Self) {
        self.cache_hits += metrics.cache_hits;
        self.region_reads += metrics.region_reads;
        self.rows_generated += metrics.rows_generated;
        self.row_values += metrics.row_values;
        self.peak_cached_values = self.peak_cached_values.max(metrics.peak_cached_values);
        self.cache_capacity_values = self
            .cache_capacity_values
            .max(metrics.cache_capacity_values);
        self.row_generation_wall_ms += metrics.row_generation_wall_ms;
        self.worker_row_generation_wall_sum_ms += metrics.worker_row_generation_wall_sum_ms;
        self.output_write_ms += metrics.output_write_ms;
        self.output_finish_ms += metrics.output_finish_ms;
        self.output_write_bytes += metrics.output_write_bytes;
        self.published_file_bytes += metrics.published_file_bytes;
        self.intermediate_write_ms += metrics.intermediate_write_ms;
        self.intermediate_write_bytes += metrics.intermediate_write_bytes;
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct LayerMaterializationCheckpoint {
    pub layer: &'static str,
    pub rows_completed: u32,
    pub rows_total: u32,
    pub cache_hits: u64,
    pub cache_misses: u64,
    pub region_reads: u64,
    pub peak_cached_bytes: u64,
    pub cache_capacity_bytes: u64,
    pub intermediate_write_ms: f64,
    pub intermediate_write_bytes: u64,
    pub completed: bool,
    pub reason: Option<String>,
}

pub type LayerMaterializationCheckpointSink =
    dyn for<'a> FnMut(&'a LayerMaterializationCheckpoint) -> Result<(), String>;

fn discard_layer_materialization_checkpoint(
    _: &LayerMaterializationCheckpoint,
) -> Result<(), String> {
    Ok(())
}

fn record_sampler_diagnostics(
    metrics: &mut StagedIoMetrics,
    diagnostics: crate::export_staging::StagedSamplerDiagnostics,
) {
    metrics.cache_hits += diagnostics.cache_hits;
    metrics.region_reads += diagnostics.region_reads;
    metrics.rows_generated += diagnostics.rows_generated;
    metrics.row_values += diagnostics.row_values;
}

fn sampler_diagnostics_delta(
    before: crate::export_staging::StagedSamplerDiagnostics,
    after: crate::export_staging::StagedSamplerDiagnostics,
) -> crate::export_staging::StagedSamplerDiagnostics {
    crate::export_staging::StagedSamplerDiagnostics {
        cache_hits: after.cache_hits - before.cache_hits,
        region_reads: after.region_reads - before.region_reads,
        rows_generated: after.rows_generated - before.rows_generated,
        row_values: after.row_values - before.row_values,
        peak_cached_values: after.peak_cached_values,
        ..Default::default()
    }
}

fn merge_worker_cache_peaks(metrics: &mut StagedIoMetrics, worker_peaks: &Mutex<Vec<usize>>) {
    if let Ok(worker_peaks) = worker_peaks.lock() {
        metrics.peak_cached_values = worker_peaks.iter().copied().sum();
    }
}

struct ParallelRow {
    y: Option<u32>,
    result: Result<Vec<f32>, String>,
    diagnostics: crate::export_staging::StagedSamplerDiagnostics,
    elapsed: Duration,
}

impl ParallelRow {
    fn failure(message: String) -> Self {
        Self {
            y: None,
            result: Err(message),
            diagnostics: Default::default(),
            elapsed: Duration::ZERO,
        }
    }
}

#[derive(Debug)]
struct StagedExportFailure {
    message: String,
    metrics: StagedIoMetrics,
}

fn merge_staged_export(
    timings: &mut ExportTimings,
    result: Result<StagedIoMetrics, StagedExportFailure>,
) -> Result<(), String> {
    match result {
        Ok(metrics) => {
            timings.staged_io_metrics.record(metrics);
            Ok(())
        }
        Err(failure) => {
            timings.staged_io_metrics.record(failure.metrics);
            Err(failure.message)
        }
    }
}

// ============ Tile Coordinator ============

pub struct TileCoordinator {
    pub face_resolution: u32,
    pub tile_size: u32,
    pub tiles_per_axis: u32,
    pub stencil_radius: u32,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct TileRegion {
    pub origin_x: u32,
    pub origin_y: u32,
    pub width: u32,
    pub height: u32,
    pub crop_x: u32,
    pub crop_y: u32,
    pub crop_width: u32,
    pub crop_height: u32,
}

impl TileCoordinator {
    pub fn new(face_resolution: u32, tile_size: u32) -> Self {
        Self::try_new(face_resolution, tile_size).expect("invalid tile coordinator")
    }

    pub fn try_new(face_resolution: u32, tile_size: u32) -> Result<Self, String> {
        if tile_size == 0 {
            return Err("tile size must be greater than zero".into());
        }
        if !face_resolution.is_multiple_of(tile_size) {
            return Err("face resolution must be a multiple of tile size".into());
        }
        Ok(Self {
            face_resolution,
            tile_size,
            tiles_per_axis: face_resolution / tile_size,
            stencil_radius: max_map_stencil_radius(face_resolution),
        })
    }

    pub fn total_tiles(&self) -> u32 {
        6 * self.tiles_per_axis * self.tiles_per_axis
    }

    pub fn tiles_per_face(&self) -> u32 {
        self.tiles_per_axis * self.tiles_per_axis
    }

    pub fn region(&self, tile_x: u32, tile_y: u32) -> TileRegion {
        let core_x = tile_x * self.tile_size;
        let core_y = tile_y * self.tile_size;
        let origin_x = core_x.saturating_sub(self.stencil_radius);
        let origin_y = core_y.saturating_sub(self.stencil_radius);
        let end_x = (core_x + self.tile_size + self.stencil_radius).min(self.face_resolution);
        let end_y = (core_y + self.tile_size + self.stencil_radius).min(self.face_resolution);
        TileRegion {
            origin_x,
            origin_y,
            width: end_x - origin_x,
            height: end_y - origin_y,
            crop_x: core_x - origin_x,
            crop_y: core_y - origin_y,
            crop_width: self.tile_size,
            crop_height: self.tile_size,
        }
    }

    fn tile_fits_device_limits(&self, limits: &wgpu::Limits, output_element_bytes: u32) -> bool {
        let side = self.tile_size + 2 * self.stencil_radius;
        let pixels = u64::from(side) * u64::from(side);
        let tile_bytes = pixels * (4 + 2 * u64::from(output_element_bytes));
        let binding_limit = u64::from(limits.max_storage_buffer_binding_size);
        tile_bytes <= limits.max_buffer_size && tile_bytes <= binding_limit
    }
}

pub fn select_tile_size(
    face_resolution: u32,
    requested_tile_size: u32,
    limits: &wgpu::Limits,
    output_element_bytes: u32,
) -> Result<u32, String> {
    if requested_tile_size == 0 || !face_resolution.is_multiple_of(requested_tile_size) {
        return Err("requested tile size must divide the face resolution".into());
    }
    let mut tile_size = requested_tile_size;
    loop {
        let coordinator = TileCoordinator::try_new(face_resolution, tile_size)?;
        if coordinator.tile_fits_device_limits(limits, output_element_bytes) {
            return Ok(tile_size);
        }
        if tile_size == 1 {
            return Err("correctness halo exceeds device storage limits".into());
        }
        tile_size /= 2;
        while !face_resolution.is_multiple_of(tile_size) {
            tile_size -= 1;
        }
    }
}

pub fn estimated_peak_streaming_bytes(face_resolution: u32, output_element_bytes: u32) -> u64 {
    let pixels = u64::from(face_resolution) * u64::from(face_resolution);
    let terrain_faces = 6 * pixels * 4;
    let face_map = pixels * u64::from(output_element_bytes);
    let equirect_layer = 2 * pixels * u64::from(output_element_bytes);
    terrain_faces + face_map + equirect_layer
}

pub fn estimated_staged_equirect_bytes(face_resolution: u32, channels: u32) -> Result<u64, String> {
    if face_resolution <= 2 || channels == 0 {
        return Err(
            "staged equirect ledger requires positive face channels and resolution above 2".into(),
        );
    }
    let (region_side, cache_regions) = staged_sampler_config(face_resolution, channels)?;
    let row_values = u64::from(face_resolution)
        .checked_mul(2)
        .and_then(|value| value.checked_mul(u64::from(channels)))
        .ok_or("staged equirect row size overflows u64")?;
    let cache_values = u64::try_from(cache_regions)
        .map_err(|_| "staged equirect cache size exceeds u64")?
        .checked_mul(u64::from(region_side))
        .and_then(|value| value.checked_mul(u64::from(region_side)))
        .and_then(|value| value.checked_mul(u64::from(channels)))
        .ok_or("staged equirect cache size overflows u64")?;
    let rgba_row_values = u64::from(face_resolution)
        .checked_mul(2)
        .and_then(|value| value.checked_mul(4))
        .ok_or("staged equirect RGBA row size overflows u64")?;
    row_values
        .checked_add(cache_values)
        .and_then(|value| value.checked_add(rgba_row_values))
        .and_then(|value| value.checked_mul(std::mem::size_of::<f32>() as u64))
        .ok_or_else(|| "staged equirect live-byte ledger overflows u64".into())
}

fn staged_sampler_config(face_resolution: u32, channels: u32) -> Result<(u32, usize), String> {
    let region_side = STAGED_SAMPLE_REGION_SIDE.min(face_resolution - 1).max(2);
    let face_values = u64::from(face_resolution)
        .checked_mul(u64::from(face_resolution))
        .and_then(|value| value.checked_mul(u64::from(channels)))
        .ok_or("staged sampler face size overflows u64")?;
    let region_values = u64::from(region_side)
        .checked_mul(u64::from(region_side))
        .and_then(|value| value.checked_mul(u64::from(channels)))
        .ok_or("staged sampler region size overflows u64")?;
    let cache_regions = ((face_values - 1) / region_values)
        .min(u64::try_from(STAGED_SAMPLE_CACHE_REGIONS).unwrap_or(u64::MAX));
    let cache_regions =
        usize::try_from(cache_regions).map_err(|_| "staged sampler cache size exceeds usize")?;
    if cache_regions == 0 {
        return Err("staged sampler cache cannot remain smaller than one face".into());
    }
    Ok((region_side, cache_regions))
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct EquirectRowMaterializationConfig {
    workers: usize,
    queue_bound: usize,
    aggregate_cache_values: usize,
    resource_bytes: u64,
}

fn equirect_row_materialization_config(
    width: u32,
    height: u32,
    channels: u32,
    region_side: u32,
    cache_regions: usize,
    worker_cap: usize,
    store_intermediate: bool,
) -> Result<EquirectRowMaterializationConfig, String> {
    if worker_cap == 0 {
        return Err("parallel equirect worker count must be nonzero".into());
    }
    let intermediate_bytes = u64::from(width)
        .checked_mul(u64::from(height))
        .and_then(|value| value.checked_mul(u64::from(channels)))
        .and_then(|value| value.checked_mul(std::mem::size_of::<f32>() as u64))
        .ok_or("parallel equirect intermediate size overflows u64")?;
    let intermediate_bytes = if store_intermediate {
        intermediate_bytes
    } else {
        0
    };
    let cache_values_per_worker = u64::try_from(cache_regions)
        .map_err(|_| "parallel equirect cache count exceeds u64")?
        .checked_mul(u64::from(region_side))
        .and_then(|value| value.checked_mul(u64::from(region_side)))
        .and_then(|value| value.checked_mul(u64::from(channels)))
        .ok_or("parallel equirect cache size overflows u64")?;
    let cache_bytes_per_worker = cache_values_per_worker
        .checked_mul(std::mem::size_of::<f32>() as u64)
        .ok_or("parallel equirect cache size overflows u64")?;
    let row_bytes = u64::from(width)
        .checked_mul(u64::from(channels))
        .and_then(|value| value.checked_mul(std::mem::size_of::<f32>() as u64))
        .ok_or("parallel equirect row size overflows u64")?;
    let preferred_workers = worker_cap.min(MAX_EQUIRECT_ROW_WORKERS);
    for workers in (1..=preferred_workers).rev() {
        let queue_bound = workers
            .checked_mul(ROW_QUEUE_PER_WORKER)
            .ok_or("parallel equirect queue bound overflows usize")?;
        let worker_bytes = u64::try_from(workers)
            .map_err(|_| "parallel equirect worker count exceeds u64")?
            .checked_mul(cache_bytes_per_worker)
            .and_then(|value| value.checked_add(row_bytes))
            .and_then(|value| {
                value.checked_add(u64::try_from(queue_bound).ok()?.checked_mul(row_bytes)?)
            })
            .ok_or("parallel equirect worker resources overflow u64")?;
        let resource_bytes = intermediate_bytes
            .checked_add(worker_bytes)
            .ok_or("parallel equirect resource ledger overflows u64")?;
        if resource_bytes <= MAX_OWNED_LIVE_BYTES {
            let aggregate_cache_values = u64::try_from(workers)
                .map_err(|_| "parallel equirect worker count exceeds u64")?
                .checked_mul(cache_values_per_worker)
                .ok_or("parallel equirect aggregate cache size overflows u64")?;
            return Ok(EquirectRowMaterializationConfig {
                workers,
                queue_bound,
                aggregate_cache_values: usize::try_from(aggregate_cache_values)
                    .map_err(|_| "parallel equirect aggregate cache size exceeds usize")?,
                resource_bytes,
            });
        }
    }
    Err("parallel equirect rows exceed the 4 GiB resource budget".into())
}

pub fn estimated_staged_export_peak_bytes(
    face_resolution: u32,
    layers: &ExportLayers,
) -> Result<u64, String> {
    let terrain_faces = u64::from(face_resolution)
        .checked_mul(u64::from(face_resolution))
        .and_then(|value| value.checked_mul(6))
        .and_then(|value| value.checked_mul(std::mem::size_of::<f32>() as u64))
        .ok_or("staged authoritative terrain ledger overflows u64")?;
    let height = if layers.emission {
        estimated_staged_equirect_bytes(face_resolution, 4)?
    } else if layers.height {
        estimated_staged_equirect_bytes(face_resolution, 1)?
    } else {
        0
    };
    let normal = if layers.normals {
        estimated_staged_equirect_bytes(face_resolution, 4)?
    } else {
        0
    };
    let quantized = if layers.albedo {
        estimated_staged_equirect_bytes(face_resolution, 4)?
    } else if layers.ao || layers.roughness || layers.water_mask {
        estimated_staged_equirect_bytes(face_resolution, 1)?
    } else {
        0
    };
    let weather = if layers.clouds {
        estimated_export_weather_bytes(face_resolution)?
    } else {
        0
    };
    let stage_peak = height.max(normal).max(quantized).max(weather);
    // At 16K the full terrain remains resident while parallel row workers use
    // their separate 4 GiB resource budget.
    let stage_peak = if face_resolution >= 16384 {
        stage_peak.max(MAX_OWNED_LIVE_BYTES)
    } else {
        stage_peak
    };
    terrain_faces
        .checked_add(stage_peak)
        .ok_or_else(|| "staged authoritative live-byte ledger overflows u64".into())
}

/// Bounded transient allocations while deriving export weather from staged terrain.
pub fn estimated_export_weather_bytes(face_resolution: u32) -> Result<u64, String> {
    let resolution = export_weather_resolution(face_resolution);
    if face_resolution <= 2 || resolution <= 2 {
        return Err("export weather requires faces larger than 2 pixels".into());
    }
    // The sampler runs on the capped weather stage, so size it from that
    // resolution (matching materialize_staged_terrain_for_weather).
    let (region_side, cache_regions) = staged_sampler_config(resolution, 1)?;
    let face_values = u64::from(resolution)
        .checked_mul(u64::from(resolution))
        .and_then(|values| values.checked_mul(6))
        .ok_or("export weather face ledger overflows u64")?;
    let sampler_values = u64::try_from(cache_regions)
        .map_err(|_| "export weather sampler cache exceeds u64")?
        .checked_mul(u64::from(region_side))
        .and_then(|values| values.checked_mul(u64::from(region_side)))
        .ok_or("export weather sampler ledger overflows u64")?;
    // Terrain materialization, wind's five f32 fields, weather heights, and four RGBA16F fields.
    face_values
        .checked_mul(7)
        .and_then(|values| values.checked_add(sampler_values))
        .and_then(|values| values.checked_mul(std::mem::size_of::<f32>() as u64))
        .and_then(|values| values.checked_add(face_values.checked_mul(4 * 8)?))
        .ok_or_else(|| "export weather live-byte ledger overflows u64".into())
}

pub fn estimated_export_preflight_bytes(
    face_resolution: u32,
    layers: &ExportLayers,
) -> Result<u64, String> {
    estimated_staged_export_peak_bytes(face_resolution, layers)
}

pub fn estimated_export_preflight_bytes_with_erosion(
    face_resolution: u32,
    layers: &ExportLayers,
    erosion_iterations: u32,
    limits: &wgpu::Limits,
) -> Result<u64, String> {
    let staged_peak = estimated_export_preflight_bytes(face_resolution, layers)?;
    if erosion_iterations == 0 {
        return Ok(staged_peak);
    }
    let erosion_resolution = erosion_resolution_for_export(face_resolution);
    let terrain_faces = u64::from(face_resolution)
        .checked_mul(u64::from(face_resolution))
        .and_then(|pixels| pixels.checked_mul(6))
        .and_then(|values| values.checked_mul(std::mem::size_of::<f32>() as u64))
        .ok_or("erosion terrain ledger overflows u64")?;
    let erosion_peak = terrain_faces
        .checked_add(
            ErosionPipeline::aggregate_tiled_bytes(erosion_resolution, limits)
                .map_err(|error| error.to_string())?,
        )
        .ok_or("erosion aggregate ledger overflows u64")?;
    let reconstruction_peak = if face_resolution >= 8192 {
        let meso_faces = u64::from(MESO_EROSION_RESOLUTION)
            .checked_mul(u64::from(MESO_EROSION_RESOLUTION))
            .and_then(|pixels| pixels.checked_mul(6))
            .and_then(|values| values.checked_mul(std::mem::size_of::<f32>() as u64))
            .ok_or("meso reconstruction ledger overflows u64")?;
        erosion_peak
            .checked_add(
                meso_faces
                    .checked_mul(2)
                    .ok_or("meso reconstruction ledger overflows u64")?,
            )
            .ok_or("meso reconstruction aggregate ledger overflows u64")?
    } else {
        0
    };
    Ok(staged_peak.max(erosion_peak).max(reconstruction_peak))
}

pub fn validate_8k_owned_live_bytes(bytes: u64) -> Result<(), String> {
    if bytes > MAX_8K_OWNED_LIVE_BYTES {
        return Err(
            "current streaming and erosion buffers exceed the 8K owned live-byte budget".into(),
        );
    }
    Ok(())
}

pub fn validate_export_owned_live_bytes(face_resolution: u32, bytes: u64) -> Result<(), String> {
    if face_resolution >= 16384 {
        if bytes > MAX_16K_OWNED_LIVE_BYTES {
            return Err(
                "streaming and erosion buffers exceed the 16K owned live-byte budget".into(),
            );
        }
        Ok(())
    } else {
        validate_8k_owned_live_bytes(bytes)
    }
}

pub fn crop_region_bytes(region: TileRegion, data: &[u8], element_bytes: usize) -> Vec<u8> {
    let source_row_bytes = region.width as usize * element_bytes;
    let output_row_bytes = region.crop_width as usize * element_bytes;
    let mut output = vec![0; output_row_bytes * region.crop_height as usize];
    for row in 0..region.crop_height as usize {
        let source = (region.crop_y as usize + row) * source_row_bytes
            + region.crop_x as usize * element_bytes;
        let destination = row * output_row_bytes;
        output[destination..destination + output_row_bytes]
            .copy_from_slice(&data[source..source + output_row_bytes]);
    }
    output
}

fn surface_region(coordinator: &TileCoordinator, x: u32, y: u32) -> TileRegion {
    let halo = coordinator.stencil_radius;
    TileRegion {
        // GPU integer addition wraps these signed origins back to global
        // coordinates in the cropped core. Halo pixels themselves are discarded.
        origin_x: (x * coordinator.tile_size).wrapping_sub(halo),
        origin_y: (y * coordinator.tile_size).wrapping_sub(halo),
        width: coordinator.tile_size + 2 * halo,
        height: coordinator.tile_size + 2 * halo,
        crop_x: halo,
        crop_y: halo,
        crop_width: coordinator.tile_size,
        crop_height: coordinator.tile_size,
    }
}

fn surface_height_region(region: TileRegion, terrain: &TectonicTerrain, face: usize) -> Vec<f32> {
    let res = terrain.resolution as i32;
    let mut values = Vec::with_capacity((region.width * region.height) as usize);
    for local_y in 0..region.height as i32 {
        let y = region.origin_y as i32 + local_y;
        for local_x in 0..region.width as i32 {
            let x = region.origin_x as i32 + local_x;
            values.push(if (0..res).contains(&x) && (0..res).contains(&y) {
                terrain.faces[face][(y * res + x) as usize]
            } else {
                sample_cubemap_height(
                    terrain,
                    face_uv_to_direction(
                        face,
                        x as f32 / (res - 1) as f32,
                        y as f32 / (res - 1) as f32,
                    ),
                )
            });
        }
    }
    values
}

// ============ Map Pipeline Param Structs ============

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
pub struct IceMapClimate {
    pub base_temp_c: f32,
    pub ocean_level: f32,
    pub ocean_fraction: f32,
    pub axial_tilt_rad: f32,
    pub season: f32,
    pub seed: u32,
    pub face: u32,
    pub surface_pressure_bar: f32,
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
pub struct NormalMapParams {
    pub resolution: u32,
    pub height_scale: f32,
    pub tile_offset_x: u32,
    pub tile_offset_y: u32,
    pub full_resolution: u32,
    pub local_height: u32,
    pub _pad1: u32,
    pub _pad2: u32,
    pub ice: IceMapClimate,
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
pub struct RoughnessMapParams {
    pub face: u32,
    pub resolution: u32,
    pub seed: u32,
    pub base_temp_c: f32,
    pub ocean_level: f32,
    pub ocean_fraction: f32,
    pub tile_offset_x: u32,
    pub tile_offset_y: u32,
    pub full_resolution: u32,
    pub local_height: u32,
    pub axial_tilt_rad: f32,
    pub season: f32,
    /// Bare regolith share (worlds without liquid water): rough, matte.
    pub regolith: f32,
    /// Airless surface and frozen water inventory, for the polar frost mask.
    pub airless: f32,
    pub water_ice: f32,
    pub surface_pressure_bar: f32,
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
pub struct AlbedoMapParams {
    pub face: u32,
    pub resolution: u32,
    pub seed: u32,
    pub base_temp_c: f32,
    pub ocean_level: f32,
    pub ocean_fraction: f32,
    pub axial_tilt_rad: f32,
    pub season: f32,
    pub tile_offset_x: u32,
    pub tile_offset_y: u32,
    pub full_resolution: u32,
    pub local_height: u32,
    /// Rocky-world surface (rocky.wgsl), as in the preview.
    pub rocky: RockyUniforms,
    pub radius_km: f32,
    /// Giant-planet cloud deck (giant.wgsl), as in the preview.
    pub giant: GiantUniforms,
    pub surface_pressure_bar: f32,
    /// Relative to Earth.
    pub rotation_rate: f32,
    /// Storms > Storm size, for the vortices of giants.
    pub storm_size: f32,
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
pub struct EmissionMapParams {
    pub face: u32,
    pub resolution: u32,
    pub seed: u32,
    pub base_temp_c: f32,
    pub ocean_level: f32,
    pub night_lights: f32,
    pub axial_tilt_rad: f32,
    pub tile_offset_x: u32,
    pub tile_offset_y: u32,
    pub full_resolution: u32,
    pub local_height: u32,
    pub lava_glow: f32,
    pub star_direction: [f32; 3],
    /// Stellar flux relative to Earth's.
    pub insolation: f32,
    pub regolith: f32,
    /// 0 under a giant's cloud deck, 1 on a solid surface.
    pub solid: f32,
    pub surface_pressure_bar: f32,
    pub _pad: f32,
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct CloudExportParams {
    face: u32,
    tile_offset_x: u32,
    tile_offset_y: u32,
    tile_width: u32,
    tile_height: u32,
    full_resolution: u32,
    _pad0: u32,
    _pad1: u32,
}

const CLOUD_SYNTHESIS_WGSL: &str = include_str!("shaders/cloud_synthesis.wgsl");

struct CloudExportPipeline {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
}

impl CloudExportPipeline {
    fn new(gpu: &GpuContext) -> Self {
        Self::with_entry_point(
            gpu,
            include_str!("shaders/cloud_export_columns.wgsl"),
            "main",
            "cloud export",
            CLOUD_SYNTHESIS_WGSL,
        )
    }

    /// Cloud driver maps share the column pass bindings; only the output record differs.
    fn drivers(gpu: &GpuContext) -> Self {
        Self::with_entry_point(
            gpu,
            include_str!("shaders/cloud_drivers.wgsl"),
            "drivers",
            "cloud drivers",
            CLOUD_SYNTHESIS_WGSL,
        )
    }

    fn with_entry_point(
        gpu: &GpuContext,
        stage_source: &str,
        entry_point: &str,
        label: &str,
        synthesis_source: &str,
    ) -> Self {
        let layout = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("cloud export layout"),
                entries: &[
                    uniform_binding(0),
                    cube_texture_binding(1),
                    sampler_binding(2),
                    cube_texture_binding(3),
                    cube_texture_binding(4),
                    cube_texture_binding(5),
                    uniform_binding(6),
                    wgpu::BindGroupLayoutEntry {
                        binding: 7,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: false },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    uniform_binding(8),
                ],
            });
        // Shared sampling uses explicit LOD 0 in both stages: these cubemaps
        // have one mip level. No expression-specific shader rewriting is needed.
        let cloud_density = include_str!("shaders/cloud_density.wgsl");
        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(
                    format!(
                        "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
                        include_str!("shaders/cube_sphere.wgsl"),
                        include_str!("shaders/noise.wgsl"),
                        include_str!("shaders/climate.wgsl"),
                        cloud_density,
                        include_str!("shaders/cloud_wind_fallback.wgsl"),
                        include_str!("shaders/cloud_export.wgsl"),
                        synthesis_source,
                        stage_source,
                    )
                    .into(),
                ),
            });
        let pipeline_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("cloud export pipeline layout"),
                bind_group_layouts: &[&layout],
                push_constant_ranges: &[],
            });
        let pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some(entry_point),
                compilation_options: Default::default(),
                cache: None,
            });
        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("cloud export sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        Self {
            pipeline,
            layout,
            sampler,
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
    )]
    async fn dispatch_tile(
        &self,
        gpu: &GpuContext,
        uniforms: &PreviewUniforms,
        height: &wgpu::TextureView,
        dynamics: &crate::terrain_compute::DynamicsTextures,
        weather: &WeatherTextures,
        synthesis: &CloudSynthesisGpu,
        params: CloudExportParams,
        cancel: &AtomicBool,
    ) -> Result<Vec<f32>, String> {
        self.dispatch(
            gpu,
            uniforms,
            height,
            dynamics,
            weather,
            synthesis,
            params,
            CLOUD_EXR_CHANNELS.len(),
            cancel,
        )
        .await
    }

    /// Runs one `tile_width` x `tile_height` grid writing `components` floats per invocation.
    #[expect(
        clippy::too_many_arguments,
        reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
    )]
    async fn dispatch(
        &self,
        gpu: &GpuContext,
        uniforms: &PreviewUniforms,
        height: &wgpu::TextureView,
        dynamics: &crate::terrain_compute::DynamicsTextures,
        weather: &WeatherTextures,
        synthesis: &CloudSynthesisGpu,
        params: CloudExportParams,
        components: usize,
        cancel: &AtomicBool,
    ) -> Result<Vec<f32>, String> {
        let values = u64::from(params.tile_width)
            .checked_mul(u64::from(params.tile_height))
            .and_then(|pixels| pixels.checked_mul(components as u64))
            .ok_or("cloud export tile size overflows u64")?;
        let bytes = values
            .checked_mul(4)
            .ok_or("cloud export tile bytes overflow u64")?;
        let owned_bytes = bytes
            .checked_mul(2)
            .ok_or("cloud export tile owned-byte ledger overflows u64")?;
        let device_cap = u64::from(gpu.device.limits().max_storage_buffer_binding_size)
            .min(gpu.device.limits().max_buffer_size);
        if bytes > device_cap || owned_bytes > MAX_OWNED_LIVE_BYTES {
            return Err("cloud export tile exceeds the bounded storage budget".into());
        }
        let uniform = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("cloud export uniforms"),
                contents: bytemuck::bytes_of(uniforms),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let params_buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("cloud export params"),
                contents: bytemuck::bytes_of(&params),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let synthesis_buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("cloud export synthesis"),
                contents: bytemuck::bytes_of(synthesis),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let output = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cloud export output"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cloud export staging"),
            size: bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud export bind group"),
            layout: &self.layout,
            entries: &[
                buffer_entry(0, &uniform),
                texture_entry(1, height),
                sampler_entry(2, &self.sampler),
                texture_entry(3, &dynamics.wind_continentality),
                texture_entry(4, &weather.mass),
                texture_entry(5, &weather.geometry),
                buffer_entry(6, &params_buffer),
                buffer_entry(7, &output),
                buffer_entry(8, &synthesis_buffer),
            ],
        });
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("cloud export encoder"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("cloud export pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.dispatch_workgroups(
                params.tile_width.div_ceil(8),
                params.tile_height.div_ceil(8),
                1,
            );
        }
        encoder.copy_buffer_to_buffer(&output, 0, &staging, 0, bytes);
        gpu.queue.submit(Some(encoder.finish()));
        wait_for_readback(gpu, staging.slice(..), cancel).await?;
        let mapped = staging.slice(..).get_mapped_range();
        let values = bytemuck::cast_slice(&mapped).to_vec();
        drop(mapped);
        staging.unmap();
        Ok(values)
    }
}

fn uniform_binding(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}
fn cube_texture_binding(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::Cube,
            multisampled: false,
        },
        count: None,
    }
}
fn sampler_binding(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
        count: None,
    }
}
fn buffer_entry<'a>(binding: u32, buffer: &'a wgpu::Buffer) -> wgpu::BindGroupEntry<'a> {
    wgpu::BindGroupEntry {
        binding,
        resource: buffer.as_entire_binding(),
    }
}
fn texture_entry<'a>(binding: u32, view: &'a wgpu::TextureView) -> wgpu::BindGroupEntry<'a> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::TextureView(view),
    }
}
fn sampler_entry<'a>(binding: u32, sampler: &'a wgpu::Sampler) -> wgpu::BindGroupEntry<'a> {
    wgpu::BindGroupEntry {
        binding,
        resource: wgpu::BindingResource::Sampler(sampler),
    }
}

// ============ Generic Map Compute Pipeline ============

struct MapPipeline {
    pipeline: wgpu::ComputePipeline,
    bind_group_layout: wgpu::BindGroupLayout,
    /// River map for the albedo shader, plates for the emission shader; the
    /// other maps ignore it.
    extra: wgpu::Buffer,
    workgroup_size: u32,
}

pub const MAP_BATCH_SIZE: usize = 8;

pub fn map_batch_fits(current_bytes: u64, next_bytes: u64, cap_bytes: u64) -> bool {
    current_bytes
        .checked_add(next_bytes)
        .is_some_and(|total| total <= cap_bytes)
}

pub fn map_tile_owned_bytes(
    heightmap_bytes: u64,
    params_bytes: u64,
    tile_width: u32,
    tile_height: u32,
    output_element_bytes: usize,
) -> Result<u64, String> {
    let output_bytes = u64::from(tile_width)
        .checked_mul(u64::from(tile_height))
        .and_then(|pixels| pixels.checked_mul(output_element_bytes as u64))
        .ok_or("map tile output byte size overflows u64")?;
    heightmap_bytes
        .checked_add(params_bytes)
        .and_then(|bytes| bytes.checked_add(output_bytes))
        .and_then(|bytes| bytes.checked_add(output_bytes))
        .ok_or("map tile owned-byte ledger overflows u64".into())
}

pub fn map_tile_fits_device(
    heightmap_bytes: u64,
    output_bytes: u64,
    limits: &wgpu::Limits,
) -> Result<(), String> {
    let storage_cap = u64::from(limits.max_storage_buffer_binding_size).min(limits.max_buffer_size);
    if heightmap_bytes > storage_cap
        || output_bytes > storage_cap
        || output_bytes > limits.max_buffer_size
    {
        return Err("map tile allocation exceeds queried device buffer limits".into());
    }
    Ok(())
}

struct MapTileDispatch {
    _heightmap: wgpu::Buffer,
    _params: wgpu::Buffer,
    output: wgpu::Buffer,
    staging: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    output_size: u64,
    owned_bytes: u64,
    tile_width: u32,
    tile_height: u32,
}

struct MapTileBatch {
    tiles: Vec<MapTileDispatch>,
    owned_bytes: u64,
    reserved_bytes: u64,
    pending_reservations: usize,
    byte_cap: u64,
}

#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct MapBatchMetrics {
    pub reached: bool,
    pub failed: bool,
    pub completed: bool,
    pub elapsed_ms: f64,
    /// Wall-clock time spent submitting and reading back map tile batches.
    pub dispatch_readback_wall_ms: f64,
    pub submissions: u64,
    pub polls: u64,
    pub map_requests: u64,
    pub owned_bytes: u64,
    pub retained_bytes_after_consume: u64,
}

struct MapBatchRead {
    results: Vec<Vec<u8>>,
    metrics: MapBatchMetrics,
}

struct MapBatchFailure {
    message: String,
    metrics: MapBatchMetrics,
}

impl MapTileBatch {
    fn new(byte_cap: u64) -> Self {
        Self {
            tiles: Vec::with_capacity(MAP_BATCH_SIZE),
            owned_bytes: 0,
            reserved_bytes: 0,
            pending_reservations: 0,
            byte_cap,
        }
    }

    fn push_reserved(&mut self, tile: MapTileDispatch) -> Result<(), String> {
        self.consume_reservation(tile.owned_bytes)?;
        self.tiles.push(tile);
        Ok(())
    }

    fn consume_reservation(&mut self, tile_bytes: u64) -> Result<(), String> {
        if self.reserved_bytes < tile_bytes || self.pending_reservations == 0 {
            return Err("map tile was not reserved before insertion".into());
        }
        self.reserved_bytes -= tile_bytes;
        self.pending_reservations -= 1;
        Ok(())
    }

    #[cfg(test)]
    fn release_reservation(&mut self, tile_bytes: u64) -> Result<(), String> {
        if self.reserved_bytes < tile_bytes || self.pending_reservations == 0 {
            return Err("map tile reservation is not active".into());
        }
        self.reserved_bytes -= tile_bytes;
        self.owned_bytes -= tile_bytes;
        self.pending_reservations -= 1;
        Ok(())
    }

    fn reserve(&mut self, tile_bytes: u64) -> Result<(), String> {
        if self.tiles.len() + self.pending_reservations == MAP_BATCH_SIZE
            || !map_batch_fits(self.owned_bytes, tile_bytes, self.byte_cap)
        {
            return Err("map tile batch reached its resource cap; submit or flush before adding another tile".into());
        }
        self.owned_bytes = self
            .owned_bytes
            .checked_add(tile_bytes)
            .ok_or("map tile batch byte ledger overflows u64")?;
        self.reserved_bytes = self
            .reserved_bytes
            .checked_add(tile_bytes)
            .ok_or("map tile batch reservation ledger overflows u64")?;
        self.pending_reservations += 1;
        Ok(())
    }

    fn can_fit(&self, tile_bytes: u64) -> bool {
        self.tiles.len() + self.pending_reservations < MAP_BATCH_SIZE
            && map_batch_fits(self.owned_bytes, tile_bytes, self.byte_cap)
    }

    async fn submit_and_read(
        self,
        gpu: &GpuContext,
        pipeline: &MapPipeline,
        cancel: &AtomicBool,
    ) -> Result<MapBatchRead, MapBatchFailure> {
        if self.tiles.is_empty() {
            return Ok(MapBatchRead {
                results: Vec::new(),
                metrics: MapBatchMetrics::default(),
            });
        }
        let metrics = MapBatchMetrics {
            submissions: 1,
            map_requests: self.tiles.len() as u64,
            owned_bytes: self.owned_bytes,
            ..Default::default()
        };
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("map tile batch encoder"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("map tile batch pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&pipeline.pipeline);
            for tile in &self.tiles {
                pass.set_bind_group(0, &tile.bind_group, &[]);
                pass.dispatch_workgroups(
                    tile.tile_width.div_ceil(pipeline.workgroup_size),
                    tile.tile_height.div_ceil(pipeline.workgroup_size),
                    1,
                );
            }
        }
        for tile in &self.tiles {
            encoder.copy_buffer_to_buffer(&tile.output, 0, &tile.staging, 0, tile.output_size);
        }
        gpu.queue.submit(Some(encoder.finish()));

        // Request every tile's mapping before waiting on any of them.
        let mappings: Vec<_> = self
            .tiles
            .iter()
            .map(|tile| {
                let (sender, receiver) = futures_channel::oneshot::channel();
                tile.staging
                    .slice(..)
                    .map_async(wgpu::MapMode::Read, move |result| {
                        let _ = sender.send(result);
                    });
                receiver
            })
            .collect();
        let mut polls = 0;
        for receiver in mappings {
            let message =
                match wait_for_callback_counted(gpu, receiver, Some(cancel), &mut polls).await {
                    Ok(Ok(())) => continue,
                    Ok(Err(error)) => format!("GPU batch readback failed: {error}"),
                    Err(GpuWaitError::Cancelled) => {
                        "Cancelled while waiting for map batch readback".into()
                    }
                    Err(error) => format!("GPU batch readback: {error}"),
                };
            return Err(MapBatchFailure {
                message,
                metrics: MapBatchMetrics { polls, ..metrics },
            });
        }

        let results = self
            .tiles
            .iter()
            .map(|tile| {
                let mapped = tile.staging.slice(..).get_mapped_range();
                let bytes = mapped.to_vec();
                drop(mapped);
                tile.staging.unmap();
                bytes
            })
            .collect();
        Ok(MapBatchRead {
            results,
            metrics: MapBatchMetrics {
                polls,
                retained_bytes_after_consume: 0,
                ..metrics
            },
        })
    }
}

impl MapPipeline {
    fn begin_batch(&self, byte_cap: u64) -> MapTileBatch {
        MapTileBatch::new(byte_cap)
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
    )]
    fn prepare_owned_tile(
        &self,
        gpu: &GpuContext,
        heightmap: &[f32],
        params_bytes: &[u8],
        tile_width: u32,
        tile_height: u32,
        output_element_bytes: usize,
        batch: &mut MapTileBatch,
    ) -> Result<MapTileDispatch, String> {
        let output_size = u64::from(tile_width)
            .checked_mul(u64::from(tile_height))
            .and_then(|pixels| pixels.checked_mul(output_element_bytes as u64))
            .ok_or("map tile output byte size overflows u64")?;
        let heightmap_bytes = u64::try_from(heightmap.len())
            .ok()
            .and_then(|values| values.checked_mul(std::mem::size_of::<f32>() as u64))
            .ok_or("map tile heightmap byte size overflows u64")?;
        map_tile_fits_device(heightmap_bytes, output_size, &gpu.device.limits())?;
        let owned_bytes = map_tile_owned_bytes(
            heightmap_bytes,
            params_bytes.len() as u64,
            tile_width,
            tile_height,
            output_element_bytes,
        )?;
        batch.reserve(owned_bytes)?;
        let heightmap = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("batched map heightmap"),
                contents: bytemuck::cast_slice(heightmap),
                usage: wgpu::BufferUsages::STORAGE,
            });
        let params = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("batched map params"),
                contents: params_bytes,
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let output = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("batched map output"),
            size: output_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("batched map staging"),
            size: output_size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("batched map bind group"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: heightmap.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: output.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: params.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: self.extra.as_entire_binding(),
                },
            ],
        });
        Ok(MapTileDispatch {
            _heightmap: heightmap,
            _params: params,
            output,
            staging,
            bind_group,
            output_size,
            owned_bytes,
            tile_width,
            tile_height,
        })
    }

    /// Gives the shader a planet's rivers.
    fn with_rivers(mut self, gpu: &GpuContext, rivers: &RiverMap) -> Self {
        self.extra = river_buffer(gpu, &rivers.faces.concat());
        self
    }

    /// Gives the shader the plates that the terrain was built from.
    fn with_plates(
        mut self,
        gpu: &GpuContext,
        plates: &[PlateGpu],
        seed: u32,
        warp_strength: f32,
    ) -> Self {
        self.extra = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("map plate motion"),
                contents: &plate_motion_bytes(plates, seed, warp_strength),
                usage: wgpu::BufferUsages::STORAGE,
            });
        self
    }

    fn new(gpu: &GpuContext, shader_source: &str, label: &str, workgroup_size: u32) -> Self {
        let bind_group_layout =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some(label),
                    entries: &[
                        // binding 0: input heightmap (read-only)
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Storage { read_only: true },
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        // binding 1: output map (read-write)
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Storage { read_only: false },
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        // binding 2: params uniform
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        // binding 3: river map (read-only)
                        wgpu::BindGroupLayoutEntry {
                            binding: 3,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Storage { read_only: true },
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                    ],
                });

        let pipeline_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: &[&bind_group_layout],
                push_constant_ranges: &[],
            });

        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some(label),
                source: wgpu::ShaderSource::Wgsl(shader_source.into()),
            });

        let pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some(label),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });

        Self {
            pipeline,
            bind_group_layout,
            extra: river_buffer(gpu, &[[0; 4]]),
            workgroup_size,
        }
    }
}

fn river_buffer(gpu: &GpuContext, texels: &[[u8; 4]]) -> wgpu::Buffer {
    gpu.device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("export river map"),
            contents: bytemuck::cast_slice(texels),
            usage: wgpu::BufferUsages::STORAGE,
        })
}

async fn wait_for_readback(
    gpu: &GpuContext,
    slice: wgpu::BufferSlice<'_>,
    cancel: &AtomicBool,
) -> Result<(), String> {
    crate::gpu::map_read(gpu, slice, Some(cancel))
        .await
        .map_err(|error| format!("GPU readback: {error}"))
}

// ============ Tiled Terrain Generation ============

#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
async fn generate_terrain_tiled(
    gpu: &GpuContext,
    terrain_pipeline: &TerrainComputePipeline,
    plates_buffer: &wgpu::Buffer,
    coordinator: &TileCoordinator,
    num_plates: u32,
    terrain_params: &TerrainGenerationParams,
    progress: &mut ProgressTracker<'_>,
    cancel: &AtomicBool,
) -> Result<TectonicTerrain, String> {
    let res = coordinator.face_resolution;
    let tile_size = coordinator.tile_size;
    let tiles_per_axis = coordinator.tiles_per_axis;

    let mut faces: [Vec<f32>; 6] = Default::default();

    for face_idx in 0..6u32 {
        let mut face_data = vec![0.0f32; (res * res) as usize];

        for ty in 0..tiles_per_axis {
            for tx in 0..tiles_per_axis {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Cancelled".into());
                }

                let offset_x = tx * tile_size;
                let offset_y = ty * tile_size;

                let params = TerrainGenParams::for_tile(
                    terrain_params,
                    face_idx,
                    tile_size,
                    num_plates,
                    offset_x,
                    offset_y,
                    res,
                );

                let tile_data = terrain_pipeline
                    .dispatch_tile(gpu, plates_buffer, &params, cancel)
                    .await?;

                // Copy tile into face
                for row in 0..tile_size {
                    let src_start = (row * tile_size) as usize;
                    let dst_start = ((offset_y + row) * res + offset_x) as usize;
                    face_data[dst_start..dst_start + tile_size as usize]
                        .copy_from_slice(&tile_data[src_start..src_start + tile_size as usize]);
                }

                progress.advance(&format!("Generating terrain face {face_idx}"));
            }
        }

        faces[face_idx as usize] = face_data;
    }

    Ok(TectonicTerrain {
        faces,
        resolution: res,
    })
}

// ============ Tiled Map Generation ============

#[cfg(test)]
#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
fn generate_map_tiled<P: Pod>(
    gpu: &GpuContext,
    pipeline: &MapPipeline,
    heightmap: &[f32],
    coordinator: &TileCoordinator,
    make_params: impl Fn(TileRegion) -> P,
    output_element_bytes: usize,
    progress: &mut ProgressTracker<'_>,
    map_name: &str,
    face: u32,
    cancel: &AtomicBool,
) -> Result<Vec<u8>, String> {
    let full_res = coordinator.face_resolution;
    let tile_size = coordinator.tile_size;
    let tiles_per_axis = coordinator.tiles_per_axis;
    let row_bytes = full_res as usize * output_element_bytes;
    let mut face_data = vec![0u8; full_res as usize * full_res as usize * output_element_bytes];
    let batch_cap = MAX_OWNED_LIVE_BYTES.min(gpu.device.limits().max_buffer_size);
    let mut batch = pipeline.begin_batch(batch_cap);
    let mut batch_regions = Vec::with_capacity(MAP_BATCH_SIZE);

    let mut consume = |batch: MapTileBatch, regions: Vec<TileRegion>| -> Result<(), String> {
        let read = match pollster::block_on(batch.submit_and_read(gpu, pipeline, cancel)) {
            Ok(read) => read,
            Err(failure) => return Err(failure.message),
        };
        for (region, tile_data) in regions.into_iter().zip(read.results) {
            let tile_row_bytes = tile_size as usize * output_element_bytes;
            let cropped = crop_region_bytes(region, &tile_data, output_element_bytes);
            for row in 0..region.crop_height as usize {
                let src_start = row * tile_row_bytes;
                let dst_row = region.origin_y as usize + region.crop_y as usize + row;
                let dst_start = dst_row * row_bytes
                    + (region.origin_x as usize + region.crop_x as usize) * output_element_bytes;
                face_data[dst_start..dst_start + tile_row_bytes]
                    .copy_from_slice(&cropped[src_start..src_start + tile_row_bytes]);
            }
            progress.advance(&format!("{map_name} face {face}"));
        }
        Ok(())
    };

    for ty in 0..tiles_per_axis {
        for tx in 0..tiles_per_axis {
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled".into());
            }

            let region = coordinator.region(tx, ty);
            let params = make_params(region);
            let height_tile: Vec<f32> = (region.origin_y..region.origin_y + region.height)
                .flat_map(|y| {
                    let start = (y * full_res + region.origin_x) as usize;
                    heightmap[start..start + region.width as usize]
                        .iter()
                        .copied()
                })
                .collect();
            let tile_bytes = map_tile_owned_bytes(
                (height_tile.len() * std::mem::size_of::<f32>()) as u64,
                bytemuck::bytes_of(&params).len() as u64,
                region.width,
                region.height,
                output_element_bytes,
            )?;
            if !batch.tiles.is_empty() && !batch.can_fit(tile_bytes) {
                consume(batch, batch_regions)?;
                batch = pipeline.begin_batch(batch_cap);
                batch_regions = Vec::with_capacity(MAP_BATCH_SIZE);
            }
            let tile = pipeline.prepare_owned_tile(
                gpu,
                &height_tile,
                bytemuck::bytes_of(&params),
                region.width,
                region.height,
                output_element_bytes,
                &mut batch,
            )?;
            batch.push_reserved(tile)?;
            batch_regions.push(region);
            if batch.tiles.len() == MAP_BATCH_SIZE {
                consume(batch, batch_regions)?;
                batch = pipeline.begin_batch(batch_cap);
                batch_regions = Vec::with_capacity(MAP_BATCH_SIZE);
            }
        }
    }

    if !batch.tiles.is_empty() {
        consume(batch, batch_regions)?;
    }

    Ok(face_data)
}

fn stage_terrain_faces(
    output_dir: &Path,
    terrain: &TectonicTerrain,
    coordinator: &TileCoordinator,
    cancel: &AtomicBool,
) -> Result<ExportStage, String> {
    let stage = ExportStage::create(
        output_dir,
        StageMetadata {
            face_resolution: coordinator.face_resolution,
            components: 1,
            halo: 0,
        },
    )?;
    for face in 0..6u32 {
        for tile_y in 0..coordinator.tiles_per_axis {
            for tile_x in 0..coordinator.tiles_per_axis {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Cancelled".into());
                }
                let origin_x = tile_x * coordinator.tile_size;
                let origin_y = tile_y * coordinator.tile_size;
                let mut values =
                    Vec::with_capacity((coordinator.tile_size * coordinator.tile_size) as usize);
                for y in origin_y..origin_y + coordinator.tile_size {
                    let start = (y * coordinator.face_resolution + origin_x) as usize;
                    values.extend_from_slice(
                        &terrain.faces[face as usize]
                            [start..start + coordinator.tile_size as usize],
                    );
                }
                stage.write_tile(
                    face,
                    origin_x,
                    origin_y,
                    coordinator.tile_size,
                    coordinator.tile_size,
                    &values,
                )?;
            }
        }
    }
    Ok(stage)
}

fn export_weather_snapshot(snapshot: WeatherSnapshot, resolution: u32) -> WeatherSnapshot {
    WeatherSnapshot {
        resolution,
        ..snapshot
    }
}

fn materialize_staged_terrain_for_weather(
    stage: &ExportStage,
    resolution: u32,
    cancel: &AtomicBool,
) -> Result<TectonicTerrain, String> {
    if resolution <= 2 {
        return Err("export weather requires faces larger than 2 pixels".into());
    }
    let (region_side, cache_regions) = staged_sampler_config(stage.metadata().face_resolution, 1)?;
    let mut sampler = StagedCubemapSampler::new(stage, region_side, cache_regions)?;
    let mut faces: [Vec<f32>; 6] = Default::default();
    for (face_index, face) in faces.iter_mut().enumerate() {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled while materializing export weather terrain".into());
        }
        let values = (resolution as usize)
            .checked_mul(resolution as usize)
            .ok_or("export weather terrain resolution overflows usize")?;
        *face = Vec::with_capacity(values);
        for y in 0..resolution {
            if cancel.load(Ordering::Relaxed) {
                return Err("Cancelled while materializing export weather terrain".into());
            }
            for x in 0..resolution {
                let direction = face_uv_to_direction(
                    face_index,
                    x as f32 / (resolution - 1) as f32,
                    y as f32 / (resolution - 1) as f32,
                );
                face.push(sampler.sample_direction(direction[0], direction[1], direction[2], 0)?);
            }
        }
    }
    Ok(TectonicTerrain { faces, resolution })
}

async fn wait_for_gpu_completion(gpu: &GpuContext, cancel: &AtomicBool) -> Result<(), String> {
    let (sender, receiver) = futures_channel::oneshot::channel();
    gpu.queue.on_submitted_work_done(move || {
        let _ = sender.send(());
    });
    wait_for_callback(gpu, receiver, Some(cancel))
        .await
        .map_err(|error| format!("export weather GPU work: {error}"))
}

fn cloud_export_uniforms(snapshot: WeatherSnapshot, cloud_thin_lift: f32) -> PreviewUniforms {
    PreviewUniforms {
        rotation: [
            [1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, 1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ],
        light_dir: [0.0; 3],
        ocean_level: snapshot.ocean_level,
        base_temp_c: snapshot.base_temp_c,
        ocean_fraction: 0.0,
        axial_tilt_rad: snapshot.axial_tilt_rad,
        view_mode: 0,
        season: snapshot.season,
        atmosphere_density: 0.0,
        atmosphere_height: 0.0,
        height_scale: 0.0,
        zoom: 1.0,
        pan_x: 0.0,
        pan_y: 0.0,
        cloud_coverage: snapshot.coverage,
        cloud_seed: snapshot.seed,
        night_lights: 0.0,
        star_radius: 0.004_65,
        city_light_hue: 0.0,
        show_ao: 0.0,
        show_water: 0.0,
        show_ice: 0.0,
        show_biomes: 0.0,
        show_clouds: 1.0,
        show_atmosphere_layer: 0.0,
        show_cities: 0.0,
        cloud_opacity: 1.0,
        cloud_advection: if snapshot.wind_scale > 0.0 { 1.0 } else { 0.0 },
        rotation_rate: snapshot.rotation_rate_rad_s / (std::f32::consts::TAU / 86_400.0),
        atm_pressure: snapshot.surface_pressure_bar,
        cloud_detail: 0.0,
        lava_glow: 0.0,
        ring_inner: 0.0,
        ring_outer: 0.0,
        storm_size: 1.0,
        ring_opacity: 0.0,
        planet_radius_km: snapshot.radius_km,
        show_cloud_shadows: 0.0,
        surface_seed: 0,
        cloud_thin_lift,
        rocky: Default::default(),
        giant: Default::default(),
        haze: 0.0,
        haze_tint: 0.0,
        ozone: 0.0,
        rayleigh: 1.0,
        methane: 0.0,
        aurora: crate::aurora::AuroraUniforms::default(),
        cloud_column_margin: 0.0,
        camera_distance: 0.0,
        star_red: 1.0,
        star_green: 0.98,
        star_blue: 0.96,
        air_refraction: 0.0,
        star_glare: 0.0,
        high_layers: Default::default(),
    }
}

fn create_cloud_export_height_texture(
    gpu: &GpuContext,
    terrain: &TectonicTerrain,
) -> Result<(wgpu::Texture, wgpu::TextureView), String> {
    let resolution = terrain.resolution;
    let row_bytes = resolution
        .checked_mul(8)
        .ok_or("cloud export height row overflows u32")?;
    let padded_row_bytes = row_bytes.div_ceil(256) * 256;
    let total = usize::try_from(u64::from(padded_row_bytes) * u64::from(resolution) * 6)
        .map_err(|_| "cloud export height upload exceeds usize")?;
    let mut data = vec![0u8; total];
    for (face, values) in terrain.faces.iter().enumerate() {
        for y in 0..resolution as usize {
            let destination = &mut data
                [(face * resolution as usize + y) * padded_row_bytes as usize..]
                [..row_bytes as usize];
            for (height, pixel) in values[y * resolution as usize..(y + 1) * resolution as usize]
                .iter()
                .zip(destination.chunks_exact_mut(8))
            {
                let encoded = f16::from_f32(*height).to_bits().to_le_bytes();
                for channel in pixel.chunks_exact_mut(2) {
                    channel.copy_from_slice(&encoded);
                }
            }
        }
    }
    let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("cloud export height cubemap"),
        size: wgpu::Extent3d {
            width: resolution,
            height: resolution,
            depth_or_array_layers: 6,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Rgba16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    gpu.queue.write_texture(
        texture.as_image_copy(),
        &data,
        wgpu::TexelCopyBufferLayout {
            offset: 0,
            bytes_per_row: Some(padded_row_bytes),
            rows_per_image: Some(resolution),
        },
        wgpu::Extent3d {
            width: resolution,
            height: resolution,
            depth_or_array_layers: 6,
        },
    );
    let view = texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::Cube),
        ..Default::default()
    });
    Ok((texture, view))
}

#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
async fn stage_cloud_faces(
    gpu: &GpuContext,
    output_dir: &Path,
    terrain: &TectonicTerrain,
    dynamics: &crate::terrain_compute::DynamicsTextures,
    weather: &WeatherTextures,
    snapshot: WeatherSnapshot,
    cloud_thin_lift: f32,
    synthesis: &CloudSynthesisGpu,
    coordinator: &TileCoordinator,
    progress: &mut ProgressTracker<'_>,
    cancel: &AtomicBool,
) -> Result<ExportStage, String> {
    let stage = ExportStage::create(
        output_dir,
        StageMetadata {
            face_resolution: coordinator.face_resolution,
            components: CLOUD_EXR_CHANNELS.len() as u32,
            halo: 0,
        },
    )?;
    let (_height_texture, height_view) = create_cloud_export_height_texture(gpu, terrain)?;
    let pipeline = CloudExportPipeline::new(gpu);
    let uniforms = cloud_export_uniforms(snapshot, cloud_thin_lift);
    for face in 0..6 {
        for tile_y in 0..coordinator.tiles_per_axis {
            for tile_x in 0..coordinator.tiles_per_axis {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Cancelled".into());
                }
                let region = coordinator.region(tile_x, tile_y);
                let values = pipeline
                    .dispatch_tile(
                        gpu,
                        &uniforms,
                        &height_view,
                        dynamics,
                        weather,
                        synthesis,
                        CloudExportParams {
                            face,
                            tile_offset_x: region.origin_x + region.crop_x,
                            tile_offset_y: region.origin_y + region.crop_y,
                            tile_width: region.crop_width,
                            tile_height: region.crop_height,
                            full_resolution: coordinator.face_resolution,
                            _pad0: 0,
                            _pad1: 0,
                        },
                        cancel,
                    )
                    .await?;
                stage.write_tile(
                    face,
                    region.origin_x + region.crop_x,
                    region.origin_y + region.crop_y,
                    region.crop_width,
                    region.crop_height,
                    &values,
                )?;
                progress.advance(&format!("Cloud face {face}"));
            }
        }
    }
    Ok(stage)
}

/// Water, with the lakes of the river map.
fn stage_ocean_mask_faces(
    output_dir: &Path,
    terrain: &TectonicTerrain,
    coordinator: &TileCoordinator,
    ocean_level: f32,
    rivers: Option<&RiverMap>,
    cancel: &AtomicBool,
) -> Result<ExportStage, String> {
    let place = |index: u32| index as f32 / (coordinator.face_resolution - 1) as f32;
    let stage = ExportStage::create(
        output_dir,
        StageMetadata {
            face_resolution: coordinator.face_resolution,
            components: 1,
            halo: 0,
        },
    )?;
    for face in 0..6u32 {
        for tile_y in 0..coordinator.tiles_per_axis {
            for tile_x in 0..coordinator.tiles_per_axis {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Cancelled".into());
                }
                let origin_x = tile_x * coordinator.tile_size;
                let origin_y = tile_y * coordinator.tile_size;
                let mut values =
                    Vec::with_capacity((coordinator.tile_size * coordinator.tile_size) as usize);
                for y in origin_y..origin_y + coordinator.tile_size {
                    let start = (y * coordinator.face_resolution + origin_x) as usize;
                    values.extend(
                        terrain.faces[face as usize][start..start + coordinator.tile_size as usize]
                            .iter()
                            .zip(origin_x..)
                            .map(|(height, x)| {
                                if *height < ocean_level {
                                    return 1.0;
                                }
                                rivers.map_or(0.0, |rivers| {
                                    rivers.lake_at(
                                        face as usize,
                                        place(x),
                                        place(y),
                                        coordinator.face_resolution,
                                    )
                                })
                            }),
                    );
                }
                stage.write_tile(
                    face,
                    origin_x,
                    origin_y,
                    coordinator.tile_size,
                    coordinator.tile_size,
                    &values,
                )?;
            }
        }
    }
    Ok(stage)
}

/// Broad AO at one full-resolution face pixel; open water is never occluded.
fn broad_ao_at(
    field: &BroadAoField,
    terrain: &TectonicTerrain,
    ocean_level: f32,
    face: u32,
    x: u32,
    y: u32,
) -> f32 {
    let resolution = terrain.resolution;
    if terrain.faces[face as usize][(y * resolution + x) as usize] < ocean_level {
        return 1.0;
    }
    let scale = 1.0 / (resolution - 1) as f32;
    field.sample(face as usize, x as f32 * scale, y as f32 * scale)
}

fn stage_broad_ao(
    field: &BroadAoField,
    terrain: &TectonicTerrain,
    coordinator: &TileCoordinator,
    ocean_level: f32,
    progress: &mut ProgressTracker<'_>,
    cancel: &AtomicBool,
    output_dir: &Path,
) -> Result<ExportStage, String> {
    let stage = ExportStage::create(
        output_dir,
        StageMetadata {
            face_resolution: coordinator.face_resolution,
            components: 1,
            halo: 0,
        },
    )?;
    let tile = coordinator.tile_size;
    for face in 0..6u32 {
        for tile_y in 0..coordinator.tiles_per_axis {
            for tile_x in 0..coordinator.tiles_per_axis {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Cancelled".into());
                }
                let origin_x = tile_x * tile;
                let origin_y = tile_y * tile;
                let mut values = Vec::with_capacity((tile * tile) as usize);
                for y in origin_y..origin_y + tile {
                    values.extend(
                        (origin_x..origin_x + tile)
                            .map(|x| broad_ao_at(field, terrain, ocean_level, face, x, y)),
                    );
                }
                stage.write_tile(face, origin_x, origin_y, tile, tile, &values)?;
                progress.advance(&format!("AO face {face}"));
            }
        }
    }
    Ok(stage)
}

/// Darkens one cropped RGBA albedo tile by the broad AO at `strength`.
/// `tile` is face, global origin x/y, width and height.
fn bake_ao_into_albedo_tile(
    field: &BroadAoField,
    terrain: &TectonicTerrain,
    ocean_level: f32,
    strength: f32,
    tile: [u32; 5],
    values: &mut [f32],
) {
    let [face, origin_x, origin_y, width, height] = tile;
    for row in 0..height {
        for column in 0..width {
            let ao = broad_ao_at(
                field,
                terrain,
                ocean_level,
                face,
                origin_x + column,
                origin_y + row,
            );
            let factor = albedo_bake_factor(ao, strength);
            let pixel = ((row * width + column) * 4) as usize;
            for channel in &mut values[pixel..pixel + 3] {
                *channel *= factor;
            }
        }
    }
}

#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
async fn stage_map_layer<P: Pod>(
    gpu: &GpuContext,
    pipeline: &MapPipeline,
    terrain: &TectonicTerrain,
    coordinator: &TileCoordinator,
    make_params: impl Fn(u32, TileRegion) -> P,
    output_element_bytes: usize,
    progress: &mut ProgressTracker<'_>,
    map_name: &str,
    cancel: &AtomicBool,
    output_dir: &Path,
    metrics: &mut MapBatchMetrics,
) -> Result<ExportStage, String> {
    stage_map_layer_with(
        gpu,
        pipeline,
        terrain,
        coordinator,
        make_params,
        output_element_bytes,
        progress,
        map_name,
        cancel,
        output_dir,
        metrics,
        None,
    )
    .await
}

/// Adjusts one cropped tile in place before it is staged: face, global
/// origin x/y, width, height and the tile's f32 components.
type TilePostprocess<'a> = &'a dyn Fn(u32, u32, u32, u32, u32, &mut [f32]);

#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
async fn stage_map_layer_with<P: Pod>(
    gpu: &GpuContext,
    pipeline: &MapPipeline,
    terrain: &TectonicTerrain,
    coordinator: &TileCoordinator,
    make_params: impl Fn(u32, TileRegion) -> P,
    output_element_bytes: usize,
    progress: &mut ProgressTracker<'_>,
    map_name: &str,
    cancel: &AtomicBool,
    output_dir: &Path,
    metrics: &mut MapBatchMetrics,
    postprocess: Option<TilePostprocess<'_>>,
) -> Result<ExportStage, String> {
    let components = u32::try_from(output_element_bytes / std::mem::size_of::<f32>())
        .map_err(|_| "staged map component count exceeds u32")?;
    if components == 0 || !output_element_bytes.is_multiple_of(std::mem::size_of::<f32>()) {
        return Err("staged map output must contain f32 components".into());
    }
    let stage = ExportStage::create(
        output_dir,
        StageMetadata {
            face_resolution: coordinator.face_resolution,
            components,
            halo: coordinator.stencil_radius,
        },
    )?;
    let batch_cap = MAX_OWNED_LIVE_BYTES.min(gpu.device.limits().max_buffer_size);
    let mut batch = pipeline.begin_batch(batch_cap);
    let mut batch_regions = Vec::with_capacity(MAP_BATCH_SIZE);
    let mut consume =
        async |batch: MapTileBatch, regions: Vec<(u32, TileRegion)>| -> Result<(), String> {
            metrics.reached = true;
            let started = Instant::now();
            let read = match batch.submit_and_read(gpu, pipeline, cancel).await {
                Ok(read) => read,
                Err(failure) => {
                    metrics.failed = true;
                    metrics.submissions += failure.metrics.submissions;
                    metrics.polls += failure.metrics.polls;
                    metrics.map_requests += failure.metrics.map_requests;
                    metrics.owned_bytes = metrics.owned_bytes.max(failure.metrics.owned_bytes);
                    metrics.retained_bytes_after_consume +=
                        failure.metrics.retained_bytes_after_consume;
                    let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
                    metrics.elapsed_ms += elapsed_ms;
                    metrics.dispatch_readback_wall_ms += elapsed_ms;
                    return Err(failure.message);
                }
            };
            metrics.submissions += read.metrics.submissions;
            metrics.polls += read.metrics.polls;
            metrics.map_requests += read.metrics.map_requests;
            metrics.owned_bytes = metrics.owned_bytes.max(read.metrics.owned_bytes);
            metrics.retained_bytes_after_consume += read.metrics.retained_bytes_after_consume;
            let elapsed_ms = started.elapsed().as_secs_f64() * 1000.0;
            metrics.elapsed_ms += elapsed_ms;
            metrics.dispatch_readback_wall_ms += elapsed_ms;
            for ((face, region), tile_data) in regions.into_iter().zip(read.results) {
                let cropped = crop_region_bytes(region, &tile_data, output_element_bytes);
                let values: &[f32] = bytemuck::try_cast_slice(&cropped)
                    .map_err(|_| "staged map output is not aligned f32 data")?;
                let origin_x = region.origin_x.wrapping_add(region.crop_x);
                let origin_y = region.origin_y.wrapping_add(region.crop_y);
                let adjusted;
                let values = match postprocess {
                    Some(postprocess) => {
                        let mut owned = values.to_vec();
                        postprocess(
                            face,
                            origin_x,
                            origin_y,
                            region.crop_width,
                            region.crop_height,
                            &mut owned,
                        );
                        adjusted = owned;
                        &adjusted[..]
                    }
                    None => values,
                };
                stage.write_tile(
                    face,
                    origin_x,
                    origin_y,
                    region.crop_width,
                    region.crop_height,
                    values,
                )?;
                progress.advance(&format!("{map_name} face {face}"));
            }
            Ok(())
        };
    for face in 0..6u32 {
        for tile_y in 0..coordinator.tiles_per_axis {
            for tile_x in 0..coordinator.tiles_per_axis {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Cancelled".into());
                }
                let region = surface_region(coordinator, tile_x, tile_y);
                let params = make_params(face, region);
                let height_tile = surface_height_region(region, terrain, face as usize);
                let tile_bytes = map_tile_owned_bytes(
                    (height_tile.len() * std::mem::size_of::<f32>()) as u64,
                    bytemuck::bytes_of(&params).len() as u64,
                    region.width,
                    region.height,
                    output_element_bytes,
                )?;
                if !batch.tiles.is_empty() && !batch.can_fit(tile_bytes) {
                    consume(batch, batch_regions).await?;
                    batch = pipeline.begin_batch(batch_cap);
                    batch_regions = Vec::with_capacity(MAP_BATCH_SIZE);
                }
                let tile = pipeline.prepare_owned_tile(
                    gpu,
                    &height_tile,
                    bytemuck::bytes_of(&params),
                    region.width,
                    region.height,
                    output_element_bytes,
                    &mut batch,
                )?;
                batch.push_reserved(tile)?;
                batch_regions.push((face, region));
                if batch.tiles.len() == MAP_BATCH_SIZE {
                    consume(batch, batch_regions).await?;
                    batch = pipeline.begin_batch(batch_cap);
                    batch_regions = Vec::with_capacity(MAP_BATCH_SIZE);
                }
            }
        }
    }
    if !batch.tiles.is_empty() {
        consume(batch, batch_regions).await?;
    }
    Ok(stage)
}

// ============ Progress Tracker ============

/// A planned export step: `units` ticks of `advance` complete it, and
/// `weight` is its rough share of wall time relative to the other steps.
struct PlannedStep {
    id: &'static str,
    label: String,
    units: u32,
    weight: f32,
}

struct ProgressTracker<'a> {
    tx: &'a Sender<ExportProgress>,
    steps: Vec<PlannedStep>,
    current: usize,
    done_units: u32,
    step_fraction: f32,
    last_fraction: f32,
}

impl<'a> ProgressTracker<'a> {
    /// A single unnamed step of `total` units, for callers without a plan.
    #[cfg(test)]
    fn new(tx: &'a Sender<ExportProgress>, total: u32) -> Self {
        Self::with_steps(
            tx,
            vec![PlannedStep {
                id: "work",
                label: String::new(),
                units: total,
                weight: 1.0,
            }],
        )
    }

    fn with_steps(tx: &'a Sender<ExportProgress>, steps: Vec<PlannedStep>) -> Self {
        Self {
            tx,
            steps,
            current: 0,
            done_units: 0,
            step_fraction: 0.0,
            last_fraction: 0.0,
        }
    }

    /// Publishes the step list so the UI can show it before work starts.
    fn send_plan(&self) {
        let plan = self
            .steps
            .iter()
            .map(|step| ExportStepInfo {
                label: step.label.clone(),
            })
            .collect();
        let _ = self.tx.send(ExportProgress::Plan(plan));
    }

    /// Starts step `id`; every earlier step counts as done.
    fn begin(&mut self, id: &str) {
        let Some(index) = self.steps.iter().position(|step| step.id == id) else {
            debug_assert!(false, "export step {id} is not planned");
            return;
        };
        self.current = index.max(self.current);
        self.done_units = 0;
        self.step_fraction = 0.0;
        let label = self.steps[self.current].label.clone();
        self.send(label);
    }

    /// Ticks one unit of the running step.
    fn advance(&mut self, message: &str) {
        let Some(step) = self.steps.get(self.current) else {
            return;
        };
        self.done_units = (self.done_units + 1).min(step.units);
        self.step_fraction = self.done_units as f32 / step.units.max(1) as f32;
        self.send(message.to_string());
    }

    /// Sets the running step's own progress directly, e.g. from written rows.
    fn set_step_fraction(&mut self, fraction: f32, message: String) {
        self.step_fraction = fraction.clamp(0.0, 1.0).max(self.step_fraction);
        self.send(message);
    }

    /// Marks every step done.
    fn finish(&mut self) {
        self.current = self.steps.len();
        self.step_fraction = 0.0;
        self.send("Export complete".into());
    }

    fn fraction(&self) -> f32 {
        let total: f32 = self.steps.iter().map(|step| step.weight).sum();
        if total <= 0.0 {
            return 0.0;
        }
        let done: f32 = self.steps[..self.current.min(self.steps.len())]
            .iter()
            .map(|step| step.weight)
            .sum();
        let running = self
            .steps
            .get(self.current)
            .map_or(0.0, |step| step.weight * self.step_fraction);
        ((done + running) / total).clamp(0.0, 1.0)
    }

    fn send(&mut self, message: String) {
        self.last_fraction = self.fraction().max(self.last_fraction);
        let _ = self.tx.send(ExportProgress::Progress {
            message,
            fraction: self.last_fraction,
            step: self.current,
            step_fraction: self.step_fraction,
        });
    }
}

/// Forwards materialization checkpoints and reports their written rows as the
/// running step's progress.
fn tracked_checkpoints<'p, 'c: 'p>(
    progress: &'p mut ProgressTracker<'_>,
    checkpoints: &'p mut (
                dyn for<'a> FnMut(&'a LayerMaterializationCheckpoint) -> Result<(), String> + 'c
            ),
) -> impl for<'a> FnMut(&'a LayerMaterializationCheckpoint) -> Result<(), String> + 'p {
    move |checkpoint| {
        if checkpoint.rows_total > 0 {
            let label = progress
                .steps
                .get(progress.current)
                .map_or("Writing", |step| step.label.as_str());
            let message = format!(
                "{label}: {}/{} rows",
                checkpoint.rows_completed, checkpoint.rows_total
            );
            progress.set_step_fraction(
                checkpoint.rows_completed as f32 / checkpoint.rows_total as f32,
                message,
            );
        }
        checkpoints(checkpoint)
    }
}

fn planned_step(id: &'static str, label: &str, units: u32, weight: f32) -> PlannedStep {
    PlannedStep {
        id,
        label: label.to_string(),
        units,
        weight,
    }
}

/// Builds the export's step list from the selected layers, in run order.
/// Weights are rough relative wall-time shares; they only shape the bar and ETA.
fn plan_export_steps(
    config: &ExportConfig,
    coordinator: &TileCoordinator,
    meso_tiles: Option<u32>,
) -> Vec<PlannedStep> {
    let layers = &config.layers;
    let face_tiles = 6 * coordinator.tiles_per_face();
    let map_layer = |steps: &mut Vec<PlannedStep>, ids: [&'static str; 2], name, file, weight| {
        steps.push(planned_step(
            ids[0],
            &format!("Render {name} tiles"),
            face_tiles,
            weight,
        ));
        steps.push(planned_step(ids[1], &format!("Write {file}"), 1, 1.0));
    };
    let mut steps = vec![planned_step(
        "terrain",
        "Generate terrain",
        coordinator.total_tiles(),
        1.0,
    )];
    if let Some(tiles) = meso_tiles {
        steps.push(planned_step(
            "meso_terrain",
            "Generate erosion terrain",
            tiles,
            0.1,
        ));
    }
    if config.erosion_iterations > 0 {
        steps.push(planned_step("erosion", "Erode terrain", 1, 1.5));
    }
    if layers.ao || (layers.albedo && config.albedo_ao.is_some()) {
        steps.push(planned_step("broad_ao", "Compute broad AO", 1, 0.5));
    }
    if layers.height {
        map_layer(
            &mut steps,
            ["height", "height_write"],
            "height",
            "height.exr",
            0.5,
        );
    }
    if layers.normals {
        map_layer(
            &mut steps,
            ["normals", "normals_write"],
            "normal",
            "normal.exr",
            1.0,
        );
    }
    if layers.roughness {
        map_layer(
            &mut steps,
            ["roughness", "roughness_write"],
            "roughness",
            "roughness.png",
            0.8,
        );
    }
    if layers.albedo {
        map_layer(
            &mut steps,
            ["albedo", "albedo_write"],
            "albedo",
            "albedo.png",
            1.5,
        );
    }
    if layers.ao {
        map_layer(&mut steps, ["ao", "ao_write"], "AO", "ao.png", 0.5);
    }
    if layers.water_mask {
        steps.push(planned_step(
            "water_mask_write",
            "Write water_mask.png",
            1,
            0.8,
        ));
    }
    if layers.clouds {
        steps.push(planned_step("weather", "Simulate export weather", 1, 0.5));
        steps.push(planned_step(
            "clouds",
            "Render cloud tiles",
            face_tiles,
            2.0,
        ));
        steps.push(planned_step("clouds_write", "Write cloud EXRs", 1, 1.5));
        steps.push(planned_step("cloud_drivers", "Write cloud drivers", 1, 0.3));
    }
    if layers.emission {
        map_layer(
            &mut steps,
            ["emission", "emission_write"],
            "emission",
            "emission.exr",
            0.5,
        );
    }
    steps
}

// ============ Equirectangular Export Functions ============

/// Inverse of cube_to_sphere: given a 3D direction, find which cube face and UV.
pub(crate) fn direction_to_face_uv(dx: f32, dy: f32, dz: f32) -> (usize, f32, f32) {
    let ax = dx.abs();
    let ay = dy.abs();
    let az = dz.abs();

    let (face, s, t) = if ax >= ay && ax >= az {
        if dx > 0.0 {
            (0, -dz / ax, -dy / ax) // +X
        } else {
            (1, dz / ax, -dy / ax) // -X
        }
    } else if ay >= ax && ay >= az {
        if dy > 0.0 {
            (2, dx / ay, dz / ay) // +Y
        } else {
            (3, dx / ay, -dz / ay) // -Y
        }
    } else if dz > 0.0 {
        (4, dx / az, -dy / az) // +Z
    } else {
        (5, -dx / az, -dy / az) // -Z
    };

    let u = ((s + 1.0) * 0.5).clamp(0.0, 1.0);
    let v = ((t + 1.0) * 0.5).clamp(0.0, 1.0);
    (face, u, v)
}

pub(crate) fn equirect_pixel_to_direction(
    x: usize,
    y: usize,
    width: usize,
    height: usize,
) -> [f32; 3] {
    let lat = std::f32::consts::PI * (0.5 - y as f32 / (height - 1).max(1) as f32);
    let lon = 2.0 * std::f32::consts::PI * (x as f32 / width as f32) - std::f32::consts::PI;
    [lat.cos() * lon.sin(), lat.sin(), lat.cos() * lon.cos()]
}

/// Convert 6 cubemap faces to a single equirectangular image with bilinear interpolation.
/// `channels` is 1 for grayscale, 4 for RGBA.
#[cfg(test)]
pub(crate) fn cubemap_to_equirect(
    faces: &[Vec<f32>; 6],
    face_res: u32,
    channels: usize,
) -> (Vec<f32>, u32, u32) {
    let eq_w = (face_res * 2) as usize;
    let eq_h = face_res as usize;
    let res = face_res as usize;
    let mut result = vec![0.0f32; eq_w * eq_h * channels];

    for y in 0..eq_h {
        for x in 0..eq_w {
            let [dx, dy, dz] = equirect_pixel_to_direction(x, y, eq_w, eq_h);

            let (face, u, v) = direction_to_face_uv(dx, dy, dz);

            // Bilinear interpolation
            let fx = u * (res - 1) as f32;
            let fy = v * (res - 1) as f32;
            let ix = (fx as usize).min(res - 2);
            let iy = (fy as usize).min(res - 2);
            let frac_x = fx - ix as f32;
            let frac_y = fy - iy as f32;

            let fd = &faces[face];
            for c in 0..channels {
                let tl = fd[(iy * res + ix) * channels + c];
                let tr = fd[(iy * res + ix + 1) * channels + c];
                let bl = fd[((iy + 1) * res + ix) * channels + c];
                let br = fd[((iy + 1) * res + ix + 1) * channels + c];

                let top = tl + (tr - tl) * frac_x;
                let bot = bl + (br - bl) * frac_x;
                result[(y * eq_w + x) * channels + c] = top + (bot - top) * frac_y;
            }
        }
    }

    (result, eq_w as u32, eq_h as u32)
}

/// Write RGBA EXR with DWAB compression (lossy, ~80% quality).
#[cfg(test)]
fn export_equirect_exr_rgba(
    data: &[f32],
    width: u32,
    height: u32,
    path: &Path,
) -> Result<(), String> {
    use exr::prelude::*;
    let w = width as usize;
    let h = height as usize;

    let channels = SpecificChannels::rgba(|Vec2(x, y)| {
        let idx = (y * w + x) * 4;
        (data[idx], data[idx + 1], data[idx + 2], data[idx + 3])
    });

    Image::from_encoded_channels(
        (w, h),
        Encoding {
            compression: Compression::ZIP16,
            blocks: Blocks::ScanLines,
            line_order: LineOrder::Increasing,
        },
        channels,
    )
    .write()
    .to_file(path)
    .map_err(|e| format!("EXR write error: {e}"))
}

/// Write single-channel EXR as RGB (all same value) with DWAB compression.
#[cfg(test)]
fn export_equirect_exr_gray(
    data: &[f32],
    width: u32,
    height: u32,
    path: &Path,
) -> Result<(), String> {
    use exr::prelude::*;
    let w = width as usize;
    let h = height as usize;

    let channels = SpecificChannels::rgba(|Vec2(x, y)| {
        let v = data[y * w + x];
        (v, v, v, 1.0)
    });

    Image::from_encoded_channels(
        (w, h),
        Encoding {
            compression: Compression::ZIP16,
            blocks: Blocks::ScanLines,
            line_order: LineOrder::Increasing,
        },
        channels,
    )
    .write()
    .to_file(path)
    .map_err(|e| format!("EXR write error: {e}"))
}

#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
async fn materialize_staged_equirect<F>(
    layer: &'static str,
    stage: &ExportStage,
    width: u32,
    height: u32,
    channels: u32,
    output_dir: &Path,
    cancel: &AtomicBool,
    checkpoints: &mut (
             dyn for<'a> FnMut(&'a LayerMaterializationCheckpoint) -> Result<(), String> + '_
         ),
    finish: F,
) -> Result<(EquirectStage, StagedIoMetrics), StagedExportFailure>
where
    F: FnOnce(&mut EquirectStage) -> Result<(), String>,
{
    let worker_cap = std::thread::available_parallelism()
        .map_or(1, std::num::NonZeroUsize::get)
        .min(MAX_EQUIRECT_ROW_WORKERS);
    materialize_staged_equirect_with_worker_cap(
        layer,
        stage,
        width,
        height,
        channels,
        output_dir,
        cancel,
        checkpoints,
        worker_cap,
        finish,
    )
    .await
}

#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
async fn materialize_staged_equirect_with_worker_cap<F>(
    layer: &'static str,
    stage: &ExportStage,
    width: u32,
    height: u32,
    channels: u32,
    output_dir: &Path,
    cancel: &AtomicBool,
    checkpoints: &mut (
             dyn for<'a> FnMut(&'a LayerMaterializationCheckpoint) -> Result<(), String> + '_
         ),
    worker_cap: usize,
    finish: F,
) -> Result<(EquirectStage, StagedIoMetrics), StagedExportFailure>
where
    F: FnOnce(&mut EquirectStage) -> Result<(), String>,
{
    let intermediate = RefCell::new(Some(
        EquirectStage::create(output_dir, width, height, channels).map_err(|message| {
            StagedExportFailure {
                message,
                metrics: StagedIoMetrics::default(),
            }
        })?,
    ));
    let metrics = consume_staged_equirect_rows_with_worker_cap(
        layer,
        stage,
        width,
        height,
        channels,
        cancel,
        checkpoints,
        worker_cap,
        true,
        std::mem::size_of::<f32>() as u64,
        |values| {
            intermediate
                .borrow_mut()
                .as_mut()
                .ok_or_else(|| "staged equirect intermediate is already finalized".to_owned())?
                .write_row(values)
        },
        || {
            let mut intermediate = intermediate.borrow_mut();
            let stage = intermediate
                .as_mut()
                .ok_or_else(|| "staged equirect intermediate is already finalized".to_owned())?;
            finish(stage)
        },
    )
    .await?;
    let intermediate = intermediate
        .into_inner()
        .ok_or_else(|| StagedExportFailure {
            message: "staged equirect intermediate is already finalized".into(),
            metrics,
        })?;
    Ok((intermediate, metrics))
}

#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
async fn consume_staged_equirect_rows_with_worker_cap<F, G>(
    layer: &'static str,
    stage: &ExportStage,
    width: u32,
    height: u32,
    channels: u32,
    cancel: &AtomicBool,
    checkpoints: &mut (
             dyn for<'a> FnMut(&'a LayerMaterializationCheckpoint) -> Result<(), String> + '_
         ),
    worker_cap: usize,
    store_intermediate: bool,
    bytes_per_value: u64,
    mut consume_row: F,
    finish: G,
) -> Result<StagedIoMetrics, StagedExportFailure>
where
    F: FnMut(&[f32]) -> Result<(), String>,
    G: FnOnce() -> Result<(), String>,
{
    if store_intermediate
        && estimated_staged_equirect_bytes(stage.metadata().face_resolution, channels).map_err(
            |message| StagedExportFailure {
                message,
                metrics: StagedIoMetrics::default(),
            },
        )? > MAX_OWNED_LIVE_BYTES
    {
        return Err(StagedExportFailure {
            message: "staged equirect rows exceed the owned live-byte budget".into(),
            metrics: StagedIoMetrics::default(),
        });
    }
    let (region_side, cache_regions) =
        staged_sampler_config(stage.metadata().face_resolution, channels).map_err(|message| {
            StagedExportFailure {
                message,
                metrics: StagedIoMetrics::default(),
            }
        })?;
    let row_config = equirect_row_materialization_config(
        width,
        height,
        channels,
        region_side,
        cache_regions,
        worker_cap,
        store_intermediate,
    )
    .map_err(|message| StagedExportFailure {
        message,
        metrics: StagedIoMetrics::default(),
    })?;
    let materialization_started = Instant::now();
    let mut metrics = StagedIoMetrics {
        cache_capacity_values: row_config.aggregate_cache_values,
        ..Default::default()
    };
    let mut rows_written = 0;
    let worker_peaks = Arc::new(Mutex::new(vec![0; row_config.workers]));
    let record_row_write = |metrics: &mut StagedIoMetrics, started: Instant, values: &[f32]| {
        let write_ms = started.elapsed().as_secs_f64() * 1000.0;
        let write_bytes = values.len() as u64 * bytes_per_value;
        if store_intermediate {
            metrics.intermediate_write_ms += write_ms;
            metrics.intermediate_write_bytes += write_bytes;
        } else {
            metrics.output_write_ms += write_ms;
            metrics.output_write_bytes += write_bytes;
        }
    };
    let parallel_result = if cfg!(target_arch = "wasm32") {
        // Browsers cannot start threads here: sample the rows in order.
        generate_rows_in_order(
            stage,
            (width, height, channels),
            (region_side, cache_regions),
            cancel,
            |y, values, elapsed, diagnostics| {
                metrics.worker_row_generation_wall_sum_ms += elapsed.as_secs_f64() * 1000.0;
                record_sampler_diagnostics(&mut metrics, diagnostics);
                if let Ok(mut peaks) = worker_peaks.lock() {
                    peaks[0] = peaks[0].max(diagnostics.peak_cached_values);
                }
                let write_started = Instant::now();
                consume_row(&values)?;
                record_row_write(&mut metrics, write_started, &values);
                rows_written = y + 1;
                if rows_written.is_multiple_of(MATERIALIZATION_CHECKPOINT_ROW_INTERVAL)
                    || rows_written == height
                {
                    emit_materialization_checkpoint(
                        checkpoints,
                        layer,
                        &metrics,
                        rows_written,
                        height,
                        false,
                        None,
                    )
                    .map_err(|failure| failure.message)?;
                }
                Ok(())
            },
        )
        .await
    } else {
        std::thread::scope(|scope| {
            let (job_tx, job_rx) = mpsc::sync_channel(row_config.queue_bound);
            let job_rx = Arc::new(Mutex::new(job_rx));
            let (row_tx, row_rx) = mpsc::channel();
            let stop = Arc::new(AtomicBool::new(false));

            for worker in 0..row_config.workers {
                let job_rx = Arc::clone(&job_rx);
                let row_tx = row_tx.clone();
                let stop = Arc::clone(&stop);
                let worker_peaks = Arc::clone(&worker_peaks);
                scope.spawn(move || {
                    let sampler = match StagedCubemapSampler::new(stage, region_side, cache_regions)
                    {
                        Ok(sampler) => sampler,
                        Err(message) => {
                            stop.store(true, Ordering::Relaxed);
                            let _ = row_tx.send(ParallelRow::failure(message));
                            return;
                        }
                    };
                    let mut generator =
                        match StagedEquirectRowGenerator::new(sampler, width, height, channels) {
                            Ok(generator) => generator,
                            Err(message) => {
                                stop.store(true, Ordering::Relaxed);
                                let _ = row_tx.send(ParallelRow::failure(message));
                                return;
                            }
                        };
                    loop {
                        if cancel.load(Ordering::Relaxed) || stop.load(Ordering::Relaxed) {
                            return;
                        }
                        let next_job = job_rx
                            .lock()
                            .map_err(|_| "parallel equirect job queue lock poisoned")
                            .and_then(|receiver| {
                                receiver
                                    .recv_timeout(WORKER_POLL_INTERVAL)
                                    .map_err(|error| match error {
                                        mpsc::RecvTimeoutError::Timeout => {
                                            "parallel equirect job queue timed out"
                                        }
                                        mpsc::RecvTimeoutError::Disconnected => {
                                            "parallel equirect job queue closed"
                                        }
                                    })
                            });
                        let y = match next_job {
                            Ok(y) => y,
                            Err("parallel equirect job queue timed out") => continue,
                            Err("parallel equirect job queue closed") => return,
                            Err(message) => {
                                stop.store(true, Ordering::Relaxed);
                                let _ = row_tx.send(ParallelRow::failure(message.to_string()));
                                return;
                            }
                        };
                        let before = generator.sampler_diagnostics();
                        let started = Instant::now();
                        let result = generator.generate_row_with_cancel(y, cancel);
                        let diagnostics =
                            sampler_diagnostics_delta(before, generator.sampler_diagnostics());
                        if let Ok(mut peaks) = worker_peaks.lock() {
                            peaks[worker] = peaks[worker].max(diagnostics.peak_cached_values);
                        }
                        if result.is_err() {
                            stop.store(true, Ordering::Relaxed);
                        }
                        if row_tx
                            .send(ParallelRow {
                                y: Some(y),
                                result,
                                diagnostics,
                                elapsed: started.elapsed(),
                            })
                            .is_err()
                        {
                            return;
                        }
                        if stop.load(Ordering::Relaxed) {
                            return;
                        }
                    }
                });
            }
            drop(row_tx);

            let mut job_tx = Some(job_tx);
            let mut rows_submitted = 0;
            let mut pending = BTreeMap::new();
            loop {
                if cancel.load(Ordering::Relaxed) {
                    stop.store(true, Ordering::Relaxed);
                    drop(job_tx.take());
                    return Err("Cancelled".into());
                }
                while rows_submitted < height
                    && rows_submitted - rows_written < row_config.queue_bound as u32
                    && !stop.load(Ordering::Relaxed)
                {
                    job_tx
                        .as_ref()
                        .ok_or("parallel equirect job queue closed")?
                        .send(rows_submitted)
                        .map_err(|_| "parallel equirect workers stopped before completing rows")?;
                    rows_submitted += 1;
                }
                if rows_submitted == height {
                    drop(job_tx.take());
                }
                if rows_written == height {
                    return Ok(());
                }
                let row = match row_rx.recv_timeout(WORKER_POLL_INTERVAL) {
                    Ok(row) => row,
                    Err(mpsc::RecvTimeoutError::Timeout) if cancel.load(Ordering::Relaxed) => {
                        return Err("Cancelled".into());
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) if stop.load(Ordering::Relaxed) => {
                        return Err(
                            "parallel equirect worker stopped before completing rows".into()
                        );
                    }
                    Err(mpsc::RecvTimeoutError::Timeout) => continue,
                    Err(mpsc::RecvTimeoutError::Disconnected) => {
                        return Err(
                            "parallel equirect workers stopped before completing rows".into()
                        );
                    }
                };
                metrics.worker_row_generation_wall_sum_ms += row.elapsed.as_secs_f64() * 1000.0;
                record_sampler_diagnostics(&mut metrics, row.diagnostics);
                merge_worker_cache_peaks(&mut metrics, &worker_peaks);
                let y = row
                    .y
                    .ok_or("parallel equirect worker failed before selecting a row")?;
                let values = match row.result {
                    Ok(values) => values,
                    Err(message) => {
                        stop.store(true, Ordering::Relaxed);
                        drop(job_tx.take());
                        return Err(message);
                    }
                };
                pending.insert(y, values);
                while let Some(values) = pending.remove(&rows_written) {
                    let write_started = Instant::now();
                    consume_row(&values)?;
                    record_row_write(&mut metrics, write_started, &values);
                    rows_written += 1;
                    if rows_written.is_multiple_of(MATERIALIZATION_CHECKPOINT_ROW_INTERVAL)
                        || rows_written == height
                    {
                        emit_materialization_checkpoint(
                            checkpoints,
                            layer,
                            &metrics,
                            rows_written,
                            height,
                            false,
                            None,
                        )
                        .map_err(|failure| failure.message)?;
                    }
                }
            }
        })
    };
    merge_worker_cache_peaks(&mut metrics, &worker_peaks);
    metrics.row_generation_wall_ms = materialization_started.elapsed().as_secs_f64() * 1000.0;
    if let Err(message) = parallel_result {
        let reason = if cancel.load(Ordering::Relaxed) {
            "Cancelled"
        } else {
            &message
        };
        emit_materialization_checkpoint(
            checkpoints,
            layer,
            &metrics,
            rows_written,
            height,
            false,
            Some(reason),
        )?;
        return Err(StagedExportFailure {
            message: reason.into(),
            metrics,
        });
    }
    if let Err(message) = finish() {
        emit_materialization_checkpoint(
            checkpoints,
            layer,
            &metrics,
            height,
            height,
            false,
            Some(&message),
        )?;
        return Err(StagedExportFailure { message, metrics });
    }
    emit_materialization_checkpoint(checkpoints, layer, &metrics, height, height, true, None)?;
    Ok(metrics)
}

/// Samples every row on this thread and hands it to `consume` (row index,
/// values, sampling time, cache statistics). Gives the browser regular chances
/// to draw, so the page stays responsive during an export.
async fn generate_rows_in_order(
    stage: &ExportStage,
    (width, height, channels): (u32, u32, u32),
    (region_side, cache_regions): (u32, usize),
    cancel: &AtomicBool,
    mut consume: impl FnMut(u32, Vec<f32>, Duration, StagedSamplerDiagnostics) -> Result<(), String>,
) -> Result<(), String> {
    let sampler = StagedCubemapSampler::new(stage, region_side, cache_regions)?;
    let mut generator = StagedEquirectRowGenerator::new(sampler, width, height, channels)?;
    let mut pacer = Pacer::default();
    for y in 0..height {
        pacer.pause_if_due().await;
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled".into());
        }
        let before = generator.sampler_diagnostics();
        let started = Instant::now();
        let values = generator.generate_row_with_cancel(y, cancel)?;
        let elapsed = started.elapsed();
        let diagnostics = sampler_diagnostics_delta(before, generator.sampler_diagnostics());
        consume(y, values, elapsed, diagnostics)?;
    }
    Ok(())
}

fn emit_materialization_checkpoint(
    checkpoints: &mut (
             dyn for<'a> FnMut(&'a LayerMaterializationCheckpoint) -> Result<(), String> + '_
         ),
    layer: &'static str,
    metrics: &StagedIoMetrics,
    rows_completed: u32,
    rows_total: u32,
    completed: bool,
    reason: Option<&str>,
) -> Result<(), StagedExportFailure> {
    checkpoints(&LayerMaterializationCheckpoint {
        layer,
        rows_completed,
        rows_total,
        cache_hits: metrics.cache_hits,
        cache_misses: metrics.region_reads,
        region_reads: metrics.region_reads,
        peak_cached_bytes: metrics.peak_cached_bytes(),
        cache_capacity_bytes: metrics.cache_capacity_bytes(),
        intermediate_write_ms: metrics.intermediate_write_ms,
        intermediate_write_bytes: metrics.intermediate_write_bytes,
        completed,
        reason: reason.map(str::to_owned),
    })
    .map_err(|message| StagedExportFailure {
        message,
        metrics: *metrics,
    })
}

#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
async fn export_staged_equirect_exr(
    layer: &'static str,
    stage: &ExportStage,
    width: u32,
    height: u32,
    channels: u32,
    path: &Path,
    cancel: &AtomicBool,
    checkpoints: &mut (
             dyn for<'a> FnMut(&'a LayerMaterializationCheckpoint) -> Result<(), String> + '_
         ),
) -> Result<StagedIoMetrics, StagedExportFailure> {
    if channels != 1 && channels != 4 {
        return Err(StagedExportFailure {
            message: "staged EXR export supports grayscale or RGBA maps".into(),
            metrics: StagedIoMetrics::default(),
        });
    }
    let writer = RefCell::new(Some(
        AtomicScanlineExrWriter::create(path, width, height, &["R", "G", "B", "A"]).map_err(
            |message| StagedExportFailure {
                message,
                metrics: StagedIoMetrics::default(),
            },
        )?,
    ));
    let finish_elapsed = RefCell::new(Duration::ZERO);
    let mut rgba = vec![0.0; width as usize * 4];
    let mut metrics = consume_staged_equirect_rows_with_worker_cap(
        layer,
        stage,
        width,
        height,
        channels,
        cancel,
        checkpoints,
        std::thread::available_parallelism()
            .map_or(1, std::num::NonZeroUsize::get)
            .min(MAX_EQUIRECT_ROW_WORKERS),
        false,
        u64::from(4 * std::mem::size_of::<f32>() as u32 / channels),
        |row| {
            let mut writer = writer.borrow_mut();
            let writer = writer
                .as_mut()
                .ok_or_else(|| "EXR writer is already finalized".to_owned())?;
            if channels == 4 {
                writer.write_scanline(row)
            } else {
                for (pixel, value) in rgba.chunks_exact_mut(4).zip(row) {
                    pixel.copy_from_slice(&[*value, *value, *value, 1.0]);
                }
                writer.write_scanline(&rgba)
            }
        },
        || {
            let started = Instant::now();
            let writer = writer
                .borrow_mut()
                .take()
                .ok_or_else(|| "EXR writer is already finalized".to_owned())?;
            let result = writer.finish();
            *finish_elapsed.borrow_mut() = started.elapsed();
            result
        },
    )
    .await?;
    // `consume_*` includes direct scanline writes in its wall interval; only finish is separate.
    metrics.output_finish_ms = finish_elapsed.borrow().as_secs_f64() * 1000.0;
    metrics.published_file_bytes = storage::metadata(path)
        .map_err(|error| StagedExportFailure {
            message: format!("published EXR metadata failed: {error}"),
            metrics,
        })?
        .len();
    Ok(metrics)
}

#[cfg(test)]
async fn export_staged_cloud_exr(
    stage: &ExportStage,
    path: &Path,
    width: u32,
    height: u32,
    cancel: &AtomicBool,
    checkpoints: &mut (
             dyn for<'a> FnMut(&'a LayerMaterializationCheckpoint) -> Result<(), String> + '_
         ),
) -> Result<StagedIoMetrics, Box<StagedExportFailure>> {
    export_staged_cloud_maps(stage, path, width, height, true, cancel, checkpoints).await
}

/// Writes `cloud_density.exr` and `cloud_height.exr` next to `path`, and `path`
/// itself (`clouds.exr`, the reconstruction channels) only when `reconstruction`.
async fn export_staged_cloud_maps(
    stage: &ExportStage,
    path: &Path,
    width: u32,
    height: u32,
    reconstruction: bool,
    cancel: &AtomicBool,
    checkpoints: &mut (
             dyn for<'a> FnMut(&'a LayerMaterializationCheckpoint) -> Result<(), String> + '_
         ),
) -> Result<StagedIoMetrics, Box<StagedExportFailure>> {
    let density_path = path.with_file_name("cloud_density.exr");
    let height_path = path.with_file_name("cloud_height.exr");
    let create_texture = |path: &Path, channels: &[&str]| {
        AtomicScanlineExrWriter::create(path, width, height, channels).map_err(|message| {
            Box::new(StagedExportFailure {
                message,
                metrics: StagedIoMetrics::default(),
            })
        })
    };
    let density_writer = RefCell::new(Some(create_texture(&density_path, &["Y"])?));
    let height_writer = RefCell::new(Some(create_texture(
        &height_path,
        &CLOUD_HEIGHT_EXR_CHANNELS,
    )?));
    let density_row = RefCell::new(vec![0.0; width as usize]);
    let height_row = RefCell::new(vec![0.0; width as usize * CLOUD_HEIGHT_EXR_CHANNELS.len()]);
    let writer = RefCell::new(if reconstruction {
        Some(
            AtomicScanlineExrWriter::create(path, width, height, &CLOUD_EXR_CHANNELS).map_err(
                |message| {
                    Box::new(StagedExportFailure {
                        message,
                        metrics: StagedIoMetrics::default(),
                    })
                },
            )?,
        )
    } else {
        None
    });
    let finish_elapsed = RefCell::new(Duration::ZERO);
    let mut metrics = consume_staged_equirect_rows_with_worker_cap(
        "clouds",
        stage,
        width,
        height,
        CLOUD_EXR_CHANNELS.len() as u32,
        cancel,
        checkpoints,
        std::thread::available_parallelism()
            .map_or(1, std::num::NonZeroUsize::get)
            .min(MAX_EQUIRECT_ROW_WORKERS),
        false,
        std::mem::size_of::<f32>() as u64,
        |row| {
            let mut density = density_row.borrow_mut();
            let mut altitude = height_row.borrow_mut();
            for ((density, altitude), column) in density
                .iter_mut()
                .zip(altitude.chunks_exact_mut(CLOUD_HEIGHT_EXR_CHANNELS.len()))
                .zip(row.chunks_exact(CLOUD_EXR_CHANNELS.len()))
            {
                *density = column[0];
                let (base_km, thickness_km) = (column[2], column[3]);
                let top_km = base_km + thickness_km;
                altitude[0] = (top_km / CLOUD_HEIGHT_SCALE_KM).clamp(0.0, 1.0);
                altitude[1] = base_km + 0.5 * thickness_km;
                altitude[2] = base_km;
                altitude[3] = top_km;
            }
            density_writer
                .borrow_mut()
                .as_mut()
                .ok_or_else(|| "density EXR writer is already finalized".to_owned())?
                .write_scanline(&density)?;
            height_writer
                .borrow_mut()
                .as_mut()
                .ok_or_else(|| "height EXR writer is already finalized".to_owned())?
                .write_scanline(&altitude)?;
            if !reconstruction {
                return Ok(());
            }
            writer
                .borrow_mut()
                .as_mut()
                .ok_or_else(|| "EXR writer is already finalized".to_owned())?
                .write_scanline(row)
        },
        || {
            let started = Instant::now();
            density_writer
                .borrow_mut()
                .take()
                .ok_or_else(|| "density EXR writer is already finalized".to_owned())?
                .finish()?;
            height_writer
                .borrow_mut()
                .take()
                .ok_or_else(|| "height EXR writer is already finalized".to_owned())?
                .finish()?;
            let result = if reconstruction {
                writer
                    .borrow_mut()
                    .take()
                    .ok_or_else(|| "EXR writer is already finalized".to_owned())?
                    .finish()
            } else {
                Ok(())
            };
            *finish_elapsed.borrow_mut() = started.elapsed();
            result
        },
    )
    .await
    .map_err(Box::new)?;
    metrics.output_write_bytes += u64::from(width) * u64::from(height) * 3 * 4;
    if !reconstruction {
        // The row consumer counted the reconstruction channels it no longer writes.
        metrics.output_write_bytes -=
            u64::from(width) * u64::from(height) * CLOUD_EXR_CHANNELS.len() as u64 * 4;
    }
    metrics.output_finish_ms = finish_elapsed.borrow().as_secs_f64() * 1000.0;
    metrics.published_file_bytes = if reconstruction {
        storage::metadata(path)
            .map_err(|error| {
                Box::new(StagedExportFailure {
                    message: format!("published EXR metadata failed: {error}"),
                    metrics,
                })
            })?
            .len()
    } else {
        0
    };
    for path in [&density_path, &height_path] {
        metrics.published_file_bytes += storage::metadata(path)
            .map_err(|error| {
                Box::new(StagedExportFailure {
                    message: format!("published cloud texture metadata failed: {error}"),
                    metrics,
                })
            })?
            .len();
    }
    Ok(metrics)
}

/// Driver maps written next to `clouds.exr`, each RGBA in one equirectangular frame.
/// `wind_drivers.exr` is always written with the clouds layer; the other two only
/// with `ExportLayers::cloud_drivers`.
pub const CLOUD_DRIVER_FILES: [&str; 3] = [
    "cloud_drivers.exr",
    "climate_drivers.exr",
    "wind_drivers.exr",
];
const CLOUD_DRIVER_COMPONENTS: usize = 4 * CLOUD_DRIVER_FILES.len();
const CLOUD_DRIVER_BAND_BYTES: u64 = 16 * 1024 * 1024;

/// Driver maps stay at weather resolution: twice the face size in height covers
/// the 90-degree face span without undersampling, independent of export size.
pub const fn cloud_driver_dimensions(weather_resolution: u32) -> (u32, u32) {
    let height = weather_resolution * 2;
    (height * 2, height)
}

/// Writes the weather solver's low-frequency cloud, climate and wind fields so a
/// renderer can place its own high-frequency cloud detail without a full-size export.
#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
async fn export_cloud_drivers(
    gpu: &GpuContext,
    output_dir: &Path,
    terrain: &TectonicTerrain,
    dynamics: &crate::terrain_compute::DynamicsTextures,
    weather: &WeatherTextures,
    snapshot: WeatherSnapshot,
    all_drivers: bool,
    cancel: &AtomicBool,
) -> Result<(), String> {
    // Indices into CLOUD_DRIVER_FILES that get written; the pass computes all three.
    let selected: Vec<usize> = if all_drivers {
        (0..CLOUD_DRIVER_FILES.len()).collect()
    } else {
        vec![CLOUD_DRIVER_FILES.len() - 1]
    };
    let (width, height) = cloud_driver_dimensions(weather.resolution);
    let (_height_texture, height_view) = create_cloud_export_height_texture(gpu, terrain)?;
    let pipeline = CloudExportPipeline::drivers(gpu);
    // Drivers are the solver's own fields: no thin cloud lift.
    let uniforms = cloud_export_uniforms(snapshot, 0.0);
    let mut writers = selected
        .iter()
        .map(|&index| {
            AtomicScanlineExrWriter::create(
                &output_dir.join(CLOUD_DRIVER_FILES[index]),
                width,
                height,
                &["R", "G", "B", "A"],
            )
        })
        .collect::<Result<Vec<_>, _>>()?;
    let row_bytes = u64::from(width) * (CLOUD_DRIVER_COMPONENTS * 4) as u64;
    let band_rows = u32::try_from((CLOUD_DRIVER_BAND_BYTES / row_bytes).max(1))
        .unwrap_or(height)
        .min(height);
    let mut rows = vec![vec![0.0f32; width as usize * 4]; CLOUD_DRIVER_FILES.len()];
    let mut band_start = 0;
    while band_start < height {
        if cancel.load(Ordering::Relaxed) {
            return Err("Cancelled while exporting cloud drivers".into());
        }
        let band_height = band_rows.min(height - band_start);
        let values = pipeline
            .dispatch(
                gpu,
                &uniforms,
                &height_view,
                dynamics,
                weather,
                // Drivers are the solver's own fields: no synthesis.
                &CloudSynthesisGpu::disabled(),
                CloudExportParams {
                    face: 0,
                    tile_offset_x: 0,
                    tile_offset_y: band_start,
                    tile_width: width,
                    tile_height: band_height,
                    full_resolution: height,
                    _pad0: 0,
                    _pad1: 0,
                },
                CLOUD_DRIVER_COMPONENTS,
                cancel,
            )
            .await?;
        for texel_row in values.chunks_exact(width as usize * CLOUD_DRIVER_COMPONENTS) {
            for (x, texel) in texel_row.chunks_exact(CLOUD_DRIVER_COMPONENTS).enumerate() {
                for (row, rgba) in rows.iter_mut().zip(texel.chunks_exact(4)) {
                    row[x * 4..x * 4 + 4].copy_from_slice(rgba);
                }
            }
            for (writer, &index) in writers.iter_mut().zip(&selected) {
                writer.write_scanline(&rows[index])?;
            }
        }
        band_start += band_height;
    }
    for writer in writers {
        writer.finish()?;
    }
    Ok(())
}

/// Evaluates the exported cloud column (`CLOUD_EXR_CHANNELS` per pixel) on a
/// `width` x `width / 2` equirectangular grid, for inspection tools. Same
/// shader and weather inputs as `cloud_density.exr`, without cube staging.
/// `synthesis_source` replaces the built-in `cloud_synthesis.wgsl` so tools
/// can iterate on it without a rebuild.
#[cfg(not(target_arch = "wasm32"))]
#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
pub fn render_cloud_columns_equirect(
    gpu: &GpuContext,
    terrain: &TectonicTerrain,
    dynamics: &crate::terrain_compute::DynamicsTextures,
    weather: &WeatherTextures,
    snapshot: WeatherSnapshot,
    cloud_thin_lift: f32,
    synthesis: &CloudSynthesisGpu,
    synthesis_source: Option<&str>,
    width: u32,
    rows: Option<(u32, u32)>,
) -> Result<Vec<f32>, String> {
    let height = width / 2;
    let (_height_texture, height_view) = create_cloud_export_height_texture(gpu, terrain)?;
    let pipeline = CloudExportPipeline::with_entry_point(
        gpu,
        include_str!("shaders/cloud_export_columns.wgsl"),
        "equirect",
        "cloud equirect columns",
        synthesis_source.unwrap_or(CLOUD_SYNTHESIS_WGSL),
    );
    let (first_row, row_count) = rows.unwrap_or((0, height));
    let end_row = (first_row + row_count).min(height);
    let uniforms = cloud_export_uniforms(snapshot, cloud_thin_lift);
    let row_bytes = u64::from(width) * (CLOUD_EXR_CHANNELS.len() * 4) as u64;
    let band_rows = u32::try_from((CLOUD_DRIVER_BAND_BYTES / row_bytes).max(1))
        .unwrap_or(height)
        .min(height);
    let cancel = AtomicBool::new(false);
    let mut values = Vec::with_capacity(
        (width * end_row.saturating_sub(first_row)) as usize * CLOUD_EXR_CHANNELS.len(),
    );
    let mut band_start = first_row;
    while band_start < end_row {
        let band_height = band_rows.min(end_row - band_start);
        values.extend(pollster::block_on(pipeline.dispatch(
            gpu,
            &uniforms,
            &height_view,
            dynamics,
            weather,
            synthesis,
            CloudExportParams {
                face: 0,
                tile_offset_x: 0,
                tile_offset_y: band_start,
                tile_width: width,
                tile_height: band_height,
                full_resolution: height,
                _pad0: 0,
                _pad1: 0,
            },
            CLOUD_EXR_CHANNELS.len(),
            &cancel,
        ))?);
        band_start += band_height;
    }
    Ok(values)
}

fn quantize_unit(value: f32, max: u32) -> Result<u32, String> {
    if !value.is_finite() || !(0.0..=1.0).contains(&value) {
        return Err("quantized PNG source value must be finite and within [0, 1]".into());
    }
    Ok((value * max as f32).round() as u32)
}

fn albedo_srgb(value: f32) -> f32 {
    if value <= 0.003_130_8 {
        value * 12.92
    } else {
        1.055 * value.powf(1.0 / 2.4) - 0.055
    }
}

fn encode_quantized_png_row(
    format: PngRowFormat,
    row: &[f32],
    encoded: &mut [u8],
) -> Result<(), String> {
    match format {
        PngRowFormat::Gray8 => {
            for (output, value) in encoded.iter_mut().zip(row) {
                *output = quantize_unit(*value, u8::MAX as u32)? as u8;
            }
        }
        PngRowFormat::Gray16 => {
            for (output, value) in encoded.chunks_exact_mut(2).zip(row) {
                output.copy_from_slice(
                    &(quantize_unit(*value, u16::MAX as u32)? as u16).to_be_bytes(),
                );
            }
        }
        PngRowFormat::Rgba8 => {
            for (output, pixel) in encoded.chunks_exact_mut(4).zip(row.chunks_exact(4)) {
                for channel in 0..4 {
                    let value = if channel < 3 {
                        albedo_srgb(pixel[channel])
                    } else {
                        pixel[channel]
                    };
                    output[channel] = quantize_unit(value, u8::MAX as u32)? as u8;
                }
            }
        }
    }
    Ok(())
}

#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
async fn export_staged_equirect_png_direct(
    layer: &'static str,
    stage: &ExportStage,
    width: u32,
    height: u32,
    output_layer: QuantizedLayer,
    path: &Path,
    cancel: &AtomicBool,
    checkpoints: &mut (
             dyn for<'a> FnMut(&'a LayerMaterializationCheckpoint) -> Result<(), String> + '_
         ),
) -> Result<StagedIoMetrics, StagedExportFailure> {
    let format = output_layer.png_format();
    let bytes_per_value = match format {
        PngRowFormat::Gray16 => 2,
        _ => 1,
    };
    let writer = RefCell::new(Some(
        AtomicScanlinePngWriter::create(path, width, height, format).map_err(|message| {
            StagedExportFailure {
                message,
                metrics: StagedIoMetrics::default(),
            }
        })?,
    ));
    let mut encoded = vec![0; width as usize * output_layer.channels() as usize * bytes_per_value];
    let finish_elapsed = RefCell::new(Duration::ZERO);
    let mut metrics = consume_staged_equirect_rows_with_worker_cap(
        layer,
        stage,
        width,
        height,
        output_layer.channels(),
        cancel,
        checkpoints,
        std::thread::available_parallelism()
            .map_or(1, std::num::NonZeroUsize::get)
            .min(MAX_EQUIRECT_ROW_WORKERS),
        false,
        bytes_per_value as u64,
        |row| {
            encode_quantized_png_row(format, row, &mut encoded)?;
            writer
                .borrow_mut()
                .as_mut()
                .ok_or("PNG writer is already finalized")?
                .write_scanline(&encoded)
        },
        || {
            let started = Instant::now();
            let result = writer
                .borrow_mut()
                .take()
                .ok_or("PNG writer is already finalized")?
                .finish();
            *finish_elapsed.borrow_mut() = started.elapsed();
            result
        },
    )
    .await?;
    metrics.output_finish_ms = finish_elapsed.borrow().as_secs_f64() * 1000.0;
    metrics.published_file_bytes = storage::metadata(path)
        .map_err(|error| StagedExportFailure {
            message: format!("published PNG metadata failed: {error}"),
            metrics,
        })?
        .len();
    Ok(metrics)
}

#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
async fn export_staged_equirect_png(
    layer: &'static str,
    stage: &ExportStage,
    width: u32,
    height: u32,
    output_layer: QuantizedLayer,
    path: &Path,
    cancel: &AtomicBool,
    checkpoints: &mut (
             dyn for<'a> FnMut(&'a LayerMaterializationCheckpoint) -> Result<(), String> + '_
         ),
) -> Result<StagedIoMetrics, StagedExportFailure> {
    if stage.metadata().face_resolution >= 16384 {
        return export_staged_equirect_png_direct(
            layer,
            stage,
            width,
            height,
            output_layer,
            path,
            cancel,
            checkpoints,
        )
        .await;
    }
    let channels = output_layer.channels();
    let output_dir = path.parent().ok_or_else(|| StagedExportFailure {
        message: "PNG output path has no parent directory".into(),
        metrics: StagedIoMetrics::default(),
    })?;
    let (mut intermediate, mut metrics) = materialize_staged_equirect(
        layer,
        stage,
        width,
        height,
        channels,
        output_dir,
        cancel,
        checkpoints,
        EquirectStage::finish,
    )
    .await?;
    let format = output_layer.png_format();
    let mut writer = match AtomicScanlinePngWriter::create(path, width, height, format) {
        Ok(writer) => writer,
        Err(message) => return Err(StagedExportFailure { message, metrics }),
    };
    let bytes_per_pixel = match format {
        PngRowFormat::Gray8 => 1,
        PngRowFormat::Gray16 => 2,
        PngRowFormat::Rgba8 => 4,
    };
    let mut encoded = vec![0; width as usize * bytes_per_pixel];
    let mut pacer = Pacer::default();
    for y in 0..height {
        pacer.pause_if_due().await;
        if cancel.load(Ordering::Relaxed) {
            return Err(StagedExportFailure {
                message: "Cancelled".into(),
                metrics,
            });
        }
        let row = match intermediate.read_row(y) {
            Ok(row) => row,
            Err(message) => {
                return Err(StagedExportFailure { message, metrics });
            }
        };
        let write_started = Instant::now();
        encode_quantized_png_row(format, &row, &mut encoded)
            .map_err(|message| StagedExportFailure { message, metrics })?;
        if let Err(message) = writer.write_scanline(&encoded) {
            return Err(StagedExportFailure { message, metrics });
        }
        metrics.output_write_ms += write_started.elapsed().as_secs_f64() * 1000.0;
        metrics.output_write_bytes += encoded.len() as u64;
    }
    let finish_started = Instant::now();
    if let Err(message) = writer.finish() {
        return Err(StagedExportFailure { message, metrics });
    }
    metrics.output_finish_ms = finish_started.elapsed().as_secs_f64() * 1000.0;
    metrics.published_file_bytes = storage::metadata(path)
        .map_err(|error| StagedExportFailure {
            message: format!("published PNG metadata failed: {error}"),
            metrics,
        })?
        .len();
    Ok(metrics)
}

// ============ Main Export Orchestrator ============

pub(crate) fn face_uv_to_direction(face: usize, u: f32, v: f32) -> [f32; 3] {
    let s = u.mul_add(2.0, -1.0);
    let t = v.mul_add(2.0, -1.0);
    match face {
        0 => [1.0, -t, -s],
        1 => [-1.0, -t, s],
        2 => [s, 1.0, t],
        3 => [s, -1.0, -t],
        4 => [s, -t, 1.0],
        _ => [-s, -t, -1.0],
    }
}

pub(crate) fn sample_cubemap_height(terrain: &TectonicTerrain, direction: [f32; 3]) -> f32 {
    let (face, u, v) = direction_to_face_uv(direction[0], direction[1], direction[2]);
    let resolution = terrain.resolution as usize;
    let x = u * (resolution - 1) as f32;
    let y = v * (resolution - 1) as f32;
    let x0 = (x as usize).min(resolution - 2);
    let y0 = (y as usize).min(resolution - 2);
    let tx = x - x0 as f32;
    let ty = y - y0 as f32;
    let values = &terrain.faces[face];
    let at = |x, y| values[y * resolution + x];
    let top = at(x0, y0) + (at(x0 + 1, y0) - at(x0, y0)) * tx;
    let bottom = at(x0, y0 + 1) + (at(x0 + 1, y0 + 1) - at(x0, y0 + 1)) * tx;
    top + (bottom - top) * ty
}

#[derive(Debug, Error, PartialEq, Eq)]
pub enum ReconstructionError {
    #[error("reconstruction requires matching meso terrains and 4x or 8x full resolution")]
    InvalidDimensions,
    #[error("meso delta reconstruction cancelled")]
    Cancelled,
}

pub fn reconstruct_8k_from_meso_delta(
    full_uneroded: &TectonicTerrain,
    meso_uneroded: &TectonicTerrain,
    meso_eroded: &TectonicTerrain,
) -> Result<TectonicTerrain, ReconstructionError> {
    let cancel = AtomicBool::new(false);
    reconstruct_8k_from_meso_delta_with_cancel(full_uneroded, meso_uneroded, meso_eroded, &cancel)
}

fn reconstruct_8k_from_meso_delta_with_cancel(
    full_uneroded: &TectonicTerrain,
    meso_uneroded: &TectonicTerrain,
    meso_eroded: &TectonicTerrain,
    cancel: &AtomicBool,
) -> Result<TectonicTerrain, ReconstructionError> {
    if cancel.load(Ordering::Relaxed) {
        return Err(ReconstructionError::Cancelled);
    }
    if (full_uneroded.resolution != meso_uneroded.resolution.saturating_mul(4)
        && full_uneroded.resolution != meso_uneroded.resolution.saturating_mul(8))
        || meso_uneroded.resolution != meso_eroded.resolution
    {
        return Err(ReconstructionError::InvalidDimensions);
    }
    let mut terrain = full_uneroded.clone();
    reconstruct_meso_delta_in_place(&mut terrain, meso_uneroded, meso_eroded, cancel)?;
    Ok(terrain)
}

fn reconstruct_meso_delta_in_place(
    terrain: &mut TectonicTerrain,
    meso_uneroded: &TectonicTerrain,
    meso_eroded: &TectonicTerrain,
    cancel: &AtomicBool,
) -> Result<(), ReconstructionError> {
    if (terrain.resolution != meso_uneroded.resolution.saturating_mul(4)
        && terrain.resolution != meso_uneroded.resolution.saturating_mul(8))
        || meso_uneroded.resolution != meso_eroded.resolution
    {
        return Err(ReconstructionError::InvalidDimensions);
    }
    let resolution = terrain.resolution as usize;
    for (face, values) in terrain.faces.iter_mut().enumerate() {
        for y in 0..resolution {
            if cancel.load(Ordering::Relaxed) {
                return Err(ReconstructionError::Cancelled);
            }
            for x in 0..resolution {
                let index = y * resolution + x;
                let direction = face_uv_to_direction(
                    face,
                    x as f32 / (resolution - 1) as f32,
                    y as f32 / (resolution - 1) as f32,
                );
                values[index] = sample_cubemap_height(meso_eroded, direction) + values[index]
                    - sample_cubemap_height(meso_uneroded, direction);
            }
        }
    }
    Ok(())
}

#[cfg(not(target_arch = "wasm32"))]
#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
pub fn run_export(
    gpu: &GpuContext,
    config: &ExportConfig,
    params: &PlanetParams,
    derived: &DerivedProperties,
    continental_scale: f32,
    water_loss: f32,
    terrain_params: TerrainGenerationParams,
    progress_tx: &Sender<ExportProgress>,
    cancel: &AtomicBool,
) -> Result<PathBuf, String> {
    let mut timings = ExportTimings::default();
    run_export_with_timings(
        gpu,
        config,
        params,
        derived,
        continental_scale,
        water_loss,
        terrain_params,
        progress_tx,
        cancel,
        &mut timings,
    )
}

#[cfg(not(target_arch = "wasm32"))]
#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
pub fn run_export_with_timings(
    gpu: &GpuContext,
    config: &ExportConfig,
    params: &PlanetParams,
    derived: &DerivedProperties,
    continental_scale: f32,
    water_loss: f32,
    terrain_params: TerrainGenerationParams,
    progress_tx: &Sender<ExportProgress>,
    cancel: &AtomicBool,
    timings: &mut ExportTimings,
) -> Result<PathBuf, String> {
    let mut no_checkpoints = discard_layer_materialization_checkpoint;
    run_export_with_timings_and_checkpoints(
        gpu,
        config,
        params,
        derived,
        continental_scale,
        water_loss,
        terrain_params,
        progress_tx,
        cancel,
        timings,
        &mut no_checkpoints,
    )
}

#[cfg(not(target_arch = "wasm32"))]
#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
pub fn run_export_with_timings_and_checkpoints(
    gpu: &GpuContext,
    config: &ExportConfig,
    params: &PlanetParams,
    derived: &DerivedProperties,
    continental_scale: f32,
    water_loss: f32,
    terrain_params: TerrainGenerationParams,
    progress_tx: &Sender<ExportProgress>,
    cancel: &AtomicBool,
    timings: &mut ExportTimings,
    checkpoints: &mut (
             dyn for<'a> FnMut(&'a LayerMaterializationCheckpoint) -> Result<(), String> + '_
         ),
) -> Result<PathBuf, String> {
    pollster::block_on(export_planet(
        gpu,
        config,
        params,
        derived,
        continental_scale,
        water_loss,
        terrain_params,
        progress_tx,
        cancel,
        timings,
        checkpoints,
    ))
}

/// Exports the selected layers. Waits for the GPU by yielding, so it runs in
/// the browser as well as (through the blocking wrappers above) natively.
#[expect(
    clippy::too_many_arguments,
    reason = "export stages take the GPU context, pipelines, layout and progress state explicitly"
)]
async fn export_planet(
    gpu: &GpuContext,
    config: &ExportConfig,
    params: &PlanetParams,
    derived: &DerivedProperties,
    continental_scale: f32,
    water_loss: f32,
    terrain_params: TerrainGenerationParams,
    progress_tx: &Sender<ExportProgress>,
    cancel: &AtomicBool,
    timings: &mut ExportTimings,
    checkpoints: &mut (
             dyn for<'a> FnMut(&'a LayerMaterializationCheckpoint) -> Result<(), String> + '_
         ),
) -> Result<PathBuf, String> {
    *timings = ExportTimings::default();
    let total_started = Instant::now();
    let tile_size = select_tile_size(
        config.face_resolution,
        config.tile_size,
        &gpu.device.limits(),
        16,
    )?;
    let coordinator = TileCoordinator::try_new(config.face_resolution, tile_size)?;
    let projected_live_bytes = estimated_export_preflight_bytes_with_erosion(
        config.face_resolution,
        &config.layers,
        config.erosion_iterations,
        &gpu.device.limits(),
    )?;
    validate_export_owned_live_bytes(config.face_resolution, projected_live_bytes)?;

    // Create output directory
    let planet_dir = config.output_dir.join(&config.planet_name);
    storage::create_dir_all(&planet_dir)
        .map_err(|e| format!("Failed to create output dir: {e}"))?;

    let effective_ocean = derived.ocean_fraction * (1.0 - water_loss);
    let rocky = RockyUniforms::from_derived(derived, params.sunlike_distance_au());
    let giant = GiantUniforms::from_derived(
        derived,
        params.rotation_period_h,
        config.weather.storm_count,
        config.storm_intensity,
    );
    let ocean_level = crate::scene::terrain_sea_level(derived, water_loss);

    let layers = &config.layers;
    let meso_coordinator = if config.face_resolution >= 8192 && config.erosion_iterations > 0 {
        let meso_tile_size = select_tile_size(
            MESO_EROSION_RESOLUTION,
            config.tile_size,
            &gpu.device.limits(),
            16,
        )?;
        Some(TileCoordinator::try_new(
            MESO_EROSION_RESOLUTION,
            meso_tile_size,
        )?)
    } else {
        None
    };
    let mut progress = ProgressTracker::with_steps(
        progress_tx,
        plan_export_steps(
            config,
            &coordinator,
            meso_coordinator.as_ref().map(TileCoordinator::total_tiles),
        ),
    );
    progress.send_plan();
    progress.begin("terrain");

    let generation_started = Instant::now();
    // --- Phase 1: Generate plates ---
    let plate_params = PlateGenParams {
        seed: params.seed,
        mass_earth: params.mass_earth,
        ocean_fraction: effective_ocean,
        tectonics_factor: derived.tectonics_factor,
        continental_scale,
        num_plates_override: terrain_params.num_plates_override,
        num_continents: terrain_params.num_continents,
        continent_size_variety: terrain_params.continent_size_variety,
    };
    let plates = planet_records(
        &plate_params,
        terrain_params.mantle_flow,
        terrain_params.geologic_time_myr,
    );
    let num_plates = plate_count(&plates) as u32;

    // --- Phase 2: Generate terrain (tiled) ---
    let terrain_pipeline = TerrainComputePipeline::new(gpu);
    let plates_buffer = terrain_pipeline.create_plates_buffer(gpu, &plates);

    let mut terrain = generate_terrain_tiled(
        gpu,
        &terrain_pipeline,
        &plates_buffer,
        &coordinator,
        num_plates,
        &terrain_params,
        &mut progress,
        cancel,
    )
    .await?;
    let rivers = crate::scene::rivers(params, derived, config.river_valleys, config.glaciers);
    let mut pacer = Pacer::default();
    let network = if rivers.flow() {
        let relief = terrain_pipeline
            .generate_params_async(
                gpu,
                &plates,
                RiverNetwork::RELIEF_RESOLUTION,
                &terrain_params,
            )
            .await?;
        let winds = WindFieldPipeline::new(gpu)?
            .prevailing_winds(gpu, &relief, ocean_level, &rivers)
            .await?;
        RiverNetwork::trace(
            &MeshCache::default(),
            &relief,
            ocean_level,
            &rivers,
            Some(&winds),
            &mut pacer,
        )
        .await
    } else {
        None
    };
    let river_map = match &network {
        Some(network) => {
            network.carve(&mut terrain, &mut pacer).await;
            Some(network.map(&mut pacer).await)
        }
        None => None,
    };
    timings.terrain_tiles_wall_ms = generation_started.elapsed().as_secs_f64() * 1000.0;
    timings.generation_inclusive_ms = generation_started.elapsed().as_secs_f64() * 1000.0;
    timings.generation_completed = true;

    // --- Phase 3: Erosion ---
    let erosion_started = Instant::now();
    let erosion_pipeline = ErosionPipeline::new(gpu);
    let erosion_climate = ErosionClimate {
        seed: params.seed,
        base_temp_c: derived.base_temperature_c,
        axial_tilt_rad: params.axial_tilt_deg.to_radians(),
        moisture: config.weather.moisture,
        ocean_fraction: derived.ocean_fraction,
        surface_pressure_bar: derived.surface_pressure_bar,
    };
    if cancel.load(Ordering::Relaxed) {
        return Err("Cancelled".into());
    }
    if let Some(meso_coordinator) = meso_coordinator.as_ref() {
        progress.begin("meso_terrain");
        let mut meso_terrain = generate_terrain_tiled(
            gpu,
            &terrain_pipeline,
            &plates_buffer,
            meso_coordinator,
            num_plates,
            &terrain_params,
            &mut progress,
            cancel,
        )
        .await?;
        if let Some(network) = &network {
            network.carve(&mut meso_terrain, &mut pacer).await;
        }
        let meso_uneroded = meso_terrain.clone();
        progress.begin("erosion");
        erosion_pipeline
            .erode_with_cancel(
                gpu,
                &mut meso_terrain,
                config.erosion_iterations,
                ocean_level,
                erosion_climate,
                cancel,
            )
            .map_err(|error| format!("meso erosion preflight failed: {error}"))?;
        timings.meso_erosion_resolution = Some(MESO_EROSION_RESOLUTION);
        timings.meso_erosion_ms = erosion_started.elapsed().as_secs_f64() * 1000.0;
        timings.meso_erosion_completed = true;
        let reconstruction_started = Instant::now();
        reconstruct_meso_delta_in_place(&mut terrain, &meso_uneroded, &meso_terrain, cancel)
            .map_err(|error| error.to_string())?;
        timings.delta_reconstruction_ms = reconstruction_started.elapsed().as_secs_f64() * 1000.0;
        timings.delta_reconstruction_completed = true;
    } else if config.erosion_iterations > 0 {
        progress.begin("erosion");
        erosion_pipeline
            .erode_with_cancel(
                gpu,
                &mut terrain,
                config.erosion_iterations,
                ocean_level,
                erosion_climate,
                cancel,
            )
            .map_err(|error| format!("erosion preflight failed: {error}"))?;
    }
    add_gullies(gpu, &mut terrain, &terrain_params, ocean_level, cancel).await?;
    timings.erosion_inclusive_ms = erosion_started.elapsed().as_secs_f64() * 1000.0;
    timings.erosion_completed = true;

    // --- Phase 4: Create map pipelines (only for selected layers) ---
    let export_started = Instant::now();
    let ice_shader = |map: &str| {
        format!(
            "{}\n{}\n{}\n{}",
            include_str!("shaders/cube_sphere.wgsl"),
            include_str!("shaders/noise.wgsl"),
            include_str!("shaders/climate.wgsl"),
            map
        )
    };
    let ice_climate = |face| IceMapClimate {
        base_temp_c: derived.base_temperature_c,
        ocean_level,
        ocean_fraction: effective_ocean,
        axial_tilt_rad: params.axial_tilt_deg.to_radians(),
        season: config.weather.season,
        seed: params.seed,
        face,
        surface_pressure_bar: derived.surface_pressure_bar,
    };
    let normal_pipeline = if layers.normals {
        Some(MapPipeline::new(
            gpu,
            &ice_shader(include_str!("shaders/normal_map.wgsl")),
            "normal map",
            16,
        ))
    } else {
        None
    };
    let roughness_pipeline = if layers.roughness {
        let pipeline = MapPipeline::new(
            gpu,
            &format!(
                "{}\n{}\n{}\n{}\n{}",
                include_str!("shaders/cube_sphere.wgsl"),
                include_str!("shaders/noise.wgsl"),
                include_str!("shaders/climate.wgsl"),
                concat!(
                    include_str!("shaders/rocky.wgsl"),
                    "\n",
                    include_str!("shaders/giant.wgsl")
                ),
                concat!(
                    include_str!("shaders/water_edges.wgsl"),
                    "\n",
                    include_str!("shaders/river_map.wgsl"),
                    "\n",
                    include_str!("shaders/roughness_map.wgsl")
                ),
            ),
            "roughness map",
            16,
        );
        Some(match &river_map {
            Some(rivers) => pipeline.with_rivers(gpu, rivers),
            None => pipeline,
        })
    } else {
        None
    };
    let albedo_pipeline = if layers.albedo {
        let pipeline = MapPipeline::new(
            gpu,
            &format!(
                "{}\n{}\n{}\n{}\n{}\n{}",
                include_str!("shaders/cube_sphere.wgsl"),
                include_str!("shaders/noise.wgsl"),
                include_str!("shaders/climate.wgsl"),
                include_str!("shaders/surface_material.wgsl"),
                concat!(
                    include_str!("shaders/rocky.wgsl"),
                    "\n",
                    include_str!("shaders/giant.wgsl")
                ),
                concat!(
                    include_str!("shaders/water_edges.wgsl"),
                    "\n",
                    include_str!("shaders/river_map.wgsl"),
                    "\n",
                    include_str!("shaders/albedo_map.wgsl")
                ),
            ),
            "albedo map",
            16,
        );
        Some(match &river_map {
            Some(rivers) => pipeline.with_rivers(gpu, rivers),
            None => pipeline,
        })
    } else {
        None
    };
    let bake_ao = layers.albedo && config.albedo_ao.is_some();
    let broad_ao = if layers.ao || bake_ao {
        progress.begin("broad_ao");
        Some(BroadAoField::from_terrain(&terrain, ocean_level, cancel).await?)
    } else {
        None
    };
    let emission_pipeline = if layers.emission {
        let pipeline = MapPipeline::new(
            gpu,
            &format!(
                "{}\n{}\n{}\n{}\n{}\n{}",
                include_str!("shaders/cube_sphere.wgsl"),
                include_str!("shaders/noise.wgsl"),
                include_str!("shaders/climate.wgsl"),
                include_str!("shaders/rocky.wgsl"),
                include_str!("shaders/plate_motion.wgsl"),
                include_str!("shaders/emission_map.wgsl"),
            ),
            "emission map",
            16,
        );
        Some(pipeline.with_plates(
            gpu,
            &plates,
            terrain_params.seed,
            terrain_params.warp_strength,
        ))
    } else {
        None
    };

    // --- Phase 5: Stream one selected layer at a time ---
    let full_res = coordinator.face_resolution;
    let eq_w = full_res * 2;
    let eq_ht = full_res;

    if layers.height {
        progress.begin("height");
        let pipeline = MapPipeline::new(
            gpu,
            &ice_shader(include_str!("shaders/ice_height_map.wgsl")),
            "ice surface height",
            16,
        );
        let stage = stage_map_layer(
            gpu,
            &pipeline,
            &terrain,
            &coordinator,
            |face, region| NormalMapParams {
                resolution: region.width,
                height_scale: 0.0,
                tile_offset_x: region.origin_x,
                tile_offset_y: region.origin_y,
                full_resolution: full_res,
                local_height: region.height,
                _pad1: 0,
                _pad2: 0,
                ice: ice_climate(face),
            },
            4,
            &mut progress,
            "Height",
            cancel,
            &planet_dir,
            &mut timings.map_batch_metrics,
        )
        .await?;
        progress.begin("height_write");
        merge_staged_export(
            timings,
            export_staged_equirect_exr(
                "height",
                &stage,
                eq_w,
                eq_ht,
                1,
                &planet_dir.join("height.exr"),
                cancel,
                &mut tracked_checkpoints(&mut progress, checkpoints),
            )
            .await,
        )?;
    }

    if let Some(pipeline) = normal_pipeline.as_ref() {
        progress.begin("normals");
        let stage = stage_map_layer(
            gpu,
            pipeline,
            &terrain,
            &coordinator,
            |face, region| NormalMapParams {
                resolution: region.width,
                height_scale: 50.0,
                tile_offset_x: region.origin_x,
                tile_offset_y: region.origin_y,
                full_resolution: full_res,
                local_height: region.height,
                _pad1: 0,
                _pad2: 0,
                ice: ice_climate(face),
            },
            16,
            &mut progress,
            "Normal",
            cancel,
            &planet_dir,
            &mut timings.map_batch_metrics,
        )
        .await?;
        progress.begin("normals_write");
        merge_staged_export(
            timings,
            export_staged_equirect_exr(
                "normal",
                &stage,
                eq_w,
                eq_ht,
                4,
                &planet_dir.join("normal.exr"),
                cancel,
                &mut tracked_checkpoints(&mut progress, checkpoints),
            )
            .await,
        )?;
    }

    if let Some(pipeline) = roughness_pipeline.as_ref() {
        progress.begin("roughness");
        let stage = stage_map_layer(
            gpu,
            pipeline,
            &terrain,
            &coordinator,
            |face, region| RoughnessMapParams {
                face,
                resolution: region.width,
                seed: params.seed,
                base_temp_c: derived.base_temperature_c,
                ocean_level,
                ocean_fraction: effective_ocean,
                tile_offset_x: region.origin_x,
                tile_offset_y: region.origin_y,
                full_resolution: full_res,
                local_height: region.height,
                axial_tilt_rad: params.axial_tilt_deg.to_radians(),
                season: config.weather.season,
                regolith: rocky.regolith,
                airless: rocky.airless,
                water_ice: rocky.water_ice,
                surface_pressure_bar: derived.surface_pressure_bar,
            },
            4,
            &mut progress,
            "Roughness",
            cancel,
            &planet_dir,
            &mut timings.map_batch_metrics,
        )
        .await?;
        progress.begin("roughness_write");
        merge_staged_export(
            timings,
            export_staged_equirect_png(
                "roughness",
                &stage,
                eq_w,
                eq_ht,
                QuantizedLayer::Roughness,
                &planet_dir.join("roughness.png"),
                cancel,
                &mut tracked_checkpoints(&mut progress, checkpoints),
            )
            .await,
        )?;
    }

    if let Some(pipeline) = albedo_pipeline.as_ref() {
        progress.begin("albedo");
        let terrain = &terrain;
        let albedo_bake = match (broad_ao.as_ref(), config.albedo_ao) {
            (Some(field), Some(strength)) => Some(
                move |face: u32, x0: u32, y0: u32, width: u32, height: u32, values: &mut [f32]| {
                    bake_ao_into_albedo_tile(
                        field,
                        terrain,
                        ocean_level,
                        strength,
                        [face, x0, y0, width, height],
                        values,
                    );
                },
            ),
            _ => None,
        };
        let stage = stage_map_layer_with(
            gpu,
            pipeline,
            terrain,
            &coordinator,
            |face, region| AlbedoMapParams {
                face,
                resolution: region.width,
                seed: params.seed,
                base_temp_c: derived.base_temperature_c,
                ocean_level,
                ocean_fraction: effective_ocean,
                axial_tilt_rad: params.axial_tilt_deg.to_radians(),
                season: config.weather.season,
                tile_offset_x: region.origin_x,
                tile_offset_y: region.origin_y,
                full_resolution: full_res,
                local_height: region.height,
                rocky,
                radius_km: derived.radius_km,
                giant,
                surface_pressure_bar: derived.surface_pressure_bar,
                rotation_rate: earth_relative_rotation_rate(derived.rotation_rate_rad_s),
                storm_size: config.weather.storm_size,
            },
            16,
            &mut progress,
            "Albedo",
            cancel,
            &planet_dir,
            &mut timings.map_batch_metrics,
            albedo_bake.as_ref().map(|bake| bake as TilePostprocess),
        )
        .await?;
        progress.begin("albedo_write");
        merge_staged_export(
            timings,
            export_staged_equirect_png(
                "albedo",
                &stage,
                eq_w,
                eq_ht,
                QuantizedLayer::Albedo,
                &planet_dir.join("albedo.png"),
                cancel,
                &mut tracked_checkpoints(&mut progress, checkpoints),
            )
            .await,
        )?;
    }

    if let Some(field) = broad_ao.as_ref().filter(|_| layers.ao) {
        progress.begin("ao");
        let stage = stage_broad_ao(
            field,
            &terrain,
            &coordinator,
            ocean_level,
            &mut progress,
            cancel,
            &planet_dir,
        )?;
        progress.begin("ao_write");
        merge_staged_export(
            timings,
            export_staged_equirect_png(
                "ao",
                &stage,
                eq_w,
                eq_ht,
                QuantizedLayer::AmbientOcclusion,
                &planet_dir.join("ao.png"),
                cancel,
                &mut tracked_checkpoints(&mut progress, checkpoints),
            )
            .await,
        )?;
    }

    if layers.water_mask {
        progress.begin("water_mask_write");
        let stage = stage_ocean_mask_faces(
            &planet_dir,
            &terrain,
            &coordinator,
            ocean_level,
            river_map.as_ref(),
            cancel,
        )?;
        merge_staged_export(
            timings,
            export_staged_equirect_png(
                "water_mask",
                &stage,
                eq_w,
                eq_ht,
                QuantizedLayer::WaterMask,
                &planet_dir.join("water_mask.png"),
                cancel,
                &mut tracked_checkpoints(&mut progress, checkpoints),
            )
            .await,
        )?;
    }

    if layers.clouds {
        progress.begin("weather");
        let weather_started = Instant::now();
        // Snapshot values are copied before the background export begins; no app polling here.
        let terrain_stage = stage_terrain_faces(&planet_dir, &terrain, &coordinator, cancel)?;
        let weather_resolution = export_weather_resolution(config.face_resolution);
        let weather_terrain =
            materialize_staged_terrain_for_weather(&terrain_stage, weather_resolution, cancel)?;
        let snapshot = export_weather_snapshot(
            WeatherSnapshot {
                surface_seed: params.seed,
                ocean_fraction: derived.ocean_fraction * config.weather.moisture,
                // The driver maps show the solver's own field at any Structure.
                transport_resolution: if layers.cloud_drivers {
                    transport_resolution(0.0)
                } else {
                    config.weather.transport_resolution
                },
                ..config.weather
            },
            weather_resolution,
        );
        let wind_pipeline = WindFieldPipeline::new(gpu)
            .map_err(|error| format!("export wind pipeline unavailable: {error}"))?;
        let dynamics =
            wind_pipeline.create_textures(gpu, weather_resolution, &terrain, snapshot.ocean_level);
        wind_pipeline.generate_gpu(
            gpu,
            &weather_terrain,
            &dynamics,
            snapshot.seed,
            snapshot.ocean_level,
            snapshot.axial_tilt_rad,
            snapshot.season,
            earth_relative_rotation_rate(snapshot.rotation_rate_rad_s),
            snapshot.base_temp_c,
            snapshot.surface_pressure_bar,
            snapshot.wind_scale,
        );
        let weather_pipeline = WeatherFieldPipeline::new(gpu)
            .map_err(|error| format!("export weather pipeline unavailable: {error}"))?;
        let weather = weather_pipeline.create_textures(gpu, weather_resolution);
        weather_pipeline.generate(gpu, snapshot, &weather_terrain, &dynamics, &weather);
        wait_for_gpu_completion(gpu, cancel).await?;
        timings.export_weather_wall_ms = weather_started.elapsed().as_secs_f64() * 1000.0;
        progress.begin("clouds");
        let cloud_tiles_started = Instant::now();
        let synthesis = weather_systems_with_storms(
            &snapshot,
            config.cloud_synthesis,
            config.storm_intensity,
            |direction| sample_cubemap_height(&weather_terrain, direction) < snapshot.ocean_level,
        );
        let stage = stage_cloud_faces(
            gpu,
            &planet_dir,
            &weather_terrain,
            &dynamics,
            &weather,
            snapshot,
            config.cloud_thin_lift,
            &synthesis,
            &coordinator,
            &mut progress,
            cancel,
        )
        .await?;
        timings.cloud_tile_dispatch_readback_wall_ms =
            cloud_tiles_started.elapsed().as_secs_f64() * 1000.0;
        progress.begin("clouds_write");
        merge_staged_export(
            timings,
            export_staged_cloud_maps(
                &stage,
                &planet_dir.join("clouds.exr"),
                eq_w,
                eq_ht,
                layers.cloud_reconstruction,
                cancel,
                &mut tracked_checkpoints(&mut progress, checkpoints),
            )
            .await
            .map_err(|failure| *failure),
        )?;
        progress.begin("cloud_drivers");
        export_cloud_drivers(
            gpu,
            &planet_dir,
            &weather_terrain,
            &dynamics,
            &weather,
            snapshot,
            layers.cloud_drivers,
            cancel,
        )
        .await?;
    }

    if let Some(pipeline) = emission_pipeline.as_ref() {
        progress.begin("emission");
        let rocky = RockyUniforms::from_derived(derived, params.sunlike_distance_au());
        let stage = stage_map_layer(
            gpu,
            pipeline,
            &terrain,
            &coordinator,
            |face, region| EmissionMapParams {
                face,
                resolution: region.width,
                seed: params.seed,
                base_temp_c: derived.base_temperature_c,
                ocean_level,
                night_lights: config.night_lights,
                axial_tilt_rad: params.axial_tilt_deg.to_radians(),
                tile_offset_x: region.origin_x,
                tile_offset_y: region.origin_y,
                full_resolution: full_res,
                local_height: region.height,
                lava_glow: config.lava_glow,
                star_direction: config.star_direction,
                insolation: rocky.insolation,
                regolith: rocky.regolith,
                solid: 1.0 - derived.envelope,
                surface_pressure_bar: derived.surface_pressure_bar,
                _pad: 0.0,
            },
            16,
            &mut progress,
            "Emission",
            cancel,
            &planet_dir,
            &mut timings.map_batch_metrics,
        )
        .await?;
        progress.begin("emission_write");
        merge_staged_export(
            timings,
            export_staged_equirect_exr(
                "emission",
                &stage,
                eq_w,
                eq_ht,
                4,
                &planet_dir.join("emission.exr"),
                cancel,
                &mut tracked_checkpoints(&mut progress, checkpoints),
            )
            .await,
        )?;
    }

    timings.map_batch_metrics.completed = timings.map_batch_metrics.reached;
    timings.map_dispatch_readback_wall_ms = timings.map_batch_metrics.dispatch_readback_wall_ms;
    timings.staged_io_completed = timings.staged_io_metrics.rows_generated > 0;
    timings.export_inclusive_ms = export_started.elapsed().as_secs_f64() * 1000.0;
    timings.export_completed = true;
    timings.staged_equirect_materialization_wall_ms =
        timings.staged_io_metrics.row_generation_wall_ms;
    timings.writer_output_wall_ms = timings.staged_io_metrics.output_write_ms;
    timings.writer_finish_wall_ms = timings.staged_io_metrics.output_finish_ms;
    timings.total_wall_ms = total_started.elapsed().as_secs_f64() * 1000.0;
    progress.finish();
    let _ = progress_tx.send(ExportProgress::Complete);
    Ok(planet_dir)
}

// ============ Background Thread Launcher ============

pub struct ExportHandle {
    pub progress_rx: std::sync::mpsc::Receiver<ExportProgress>,
    pub cancel: Arc<AtomicBool>,
    #[cfg(not(target_arch = "wasm32"))]
    pub thread: std::thread::JoinHandle<()>,
}

/// Export a ring gradient texture as a 4K×1 RGBA PNG.
/// Radial position 0 (inner) to width-1 (outer) maps to color + alpha.
pub fn export_ring_gradient(output_dir: &Path, width: u32) -> Result<PathBuf, String> {
    let height = 1u32;
    let mut pixels = Vec::with_capacity((width * 4) as usize);

    for x in 0..width {
        let frac = x as f32 / (width - 1) as f32; // 0=inner, 1=outer

        // Density: inner bright, outer faint, with Cassini-like gaps
        let base_density = (1.0 - frac) * 0.85 + 0.15;
        let gap1 = 1.0 - (1.0 - ((frac - 0.37) * 30.0).abs().min(1.0)) * 0.7;
        let gap2 = 1.0 - (1.0 - ((frac - 0.67) * 40.0).abs().min(1.0)) * 0.5;
        let density = base_density * gap1 * gap2;

        // Color: warm ice/dust tones
        let r = (0.75 + 0.15 * frac).min(1.0);
        let g = (0.68 + 0.17 * frac).min(1.0);
        let b = (0.55 + 0.20 * frac).min(1.0);

        pixels.push((r * 255.0) as u8);
        pixels.push((g * 255.0) as u8);
        pixels.push((b * 255.0) as u8);
        pixels.push((density * 255.0) as u8); // alpha = density
    }

    let path = output_dir.join("ring_gradient.png");
    let img =
        image::RgbaImage::from_raw(width, height, pixels).ok_or("Failed to create ring image")?;
    img.save(&path)
        .map_err(|e| format!("Failed to save ring gradient: {e}"))?;
    Ok(path)
}

pub fn spawn_export(
    gpu: Arc<GpuContext>,
    config: ExportConfig,
    params: PlanetParams,
    derived: DerivedProperties,
    continental_scale: f32,
    water_loss: f32,
    terrain_params: TerrainGenerationParams,
) -> ExportHandle {
    let (tx, rx) = std::sync::mpsc::channel();
    let cancel = Arc::new(AtomicBool::new(false));
    let cancel_clone = Arc::clone(&cancel);

    #[cfg(target_arch = "wasm32")]
    wasm_bindgen_futures::spawn_local(async move {
        let result = export_planet(
            &gpu,
            &config,
            &params,
            &derived,
            continental_scale,
            water_loss,
            terrain_params,
            &tx,
            &cancel_clone,
            &mut ExportTimings::default(),
            &mut discard_layer_materialization_checkpoint,
        )
        .await;
        if let Err(error) = result {
            let _ = tx.send(ExportProgress::Error(error));
        }
    });
    #[cfg(not(target_arch = "wasm32"))]
    let thread = std::thread::spawn(move || {
        // A fatal GPU error (out-of-memory / device lost) panics inside wgpu.
        // Catch it so the worker dies cleanly and the UI gets an Error event
        // instead of a dead channel plus a dropped handle.
        let result = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
            run_export(
                &gpu,
                &config,
                &params,
                &derived,
                continental_scale,
                water_loss,
                terrain_params,
                &tx,
                &cancel_clone,
            )
        }));
        match result {
            Ok(Ok(_)) => {}
            Ok(Err(e)) => {
                let _ = tx.send(ExportProgress::Error(e));
            }
            Err(panic) => {
                let detail = panic
                    .downcast_ref::<String>()
                    .map(String::as_str)
                    .or_else(|| panic.downcast_ref::<&str>().copied())
                    .unwrap_or("unknown worker panic");
                log::error!("export worker panicked: {detail}");
                let _ = tx.send(ExportProgress::Error(format!(
                    "Export worker failed: {detail}"
                )));
            }
        }
    });

    ExportHandle {
        progress_rx: rx,
        cancel,
        #[cfg(not(target_arch = "wasm32"))]
        thread,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::GpuContext;
    use pollster::block_on;

    fn progress_test_config(face_resolution: u32, erosion_iterations: u32) -> ExportConfig {
        ExportConfig {
            face_resolution,
            tile_size: 512,
            output_dir: std::env::temp_dir(),
            planet_name: "progress".into(),
            erosion_iterations,
            river_valleys: 0.0,
            glaciers: 0.0,
            layers: ExportLayers::default(),
            weather: WeatherSnapshot::default(),
            night_lights: 0.0,
            albedo_ao: Some(0.5),
            cloud_thin_lift: 0.0,
            cloud_synthesis: 0.0,
            storm_intensity: crate::cloud_synthesis::DEFAULT_STORM_INTENSITY,
            lava_glow: 0.0,
            star_direction: [0.0, 0.0, 1.0],
        }
    }

    #[test]
    fn progress_stays_within_one_and_never_decreases_when_steps_overshoot() {
        let config = progress_test_config(8192, 25);
        let coordinator = TileCoordinator::try_new(8192, 512).unwrap();
        let steps = plan_export_steps(&config, &coordinator, Some(16));
        let ids: Vec<_> = steps.iter().map(|step| (step.id, step.units)).collect();
        assert!(ids.iter().any(|(id, _)| *id == "meso_terrain"));
        assert!(ids.iter().any(|(id, _)| *id == "emission"));
        let (tx, rx) = std::sync::mpsc::channel();
        let mut progress = ProgressTracker::with_steps(&tx, steps);
        progress.send_plan();
        for (id, units) in ids {
            progress.begin(id);
            for _ in 0..units + 5 {
                progress.advance("tick");
            }
            progress.set_step_fraction(2.0, "rows".into());
        }
        progress.finish();
        drop(tx);
        let mut last = 0.0;
        let mut plan_len = 0;
        for event in rx {
            match event {
                ExportProgress::Plan(plan) => plan_len = plan.len(),
                ExportProgress::Progress {
                    fraction,
                    step,
                    step_fraction,
                    ..
                } => {
                    assert!((0.0..=1.0).contains(&fraction), "fraction {fraction}");
                    assert!((0.0..=1.0).contains(&step_fraction));
                    assert!(fraction >= last, "fraction went back {last} -> {fraction}");
                    assert!(step <= plan_len);
                    last = fraction;
                }
                _ => {}
            }
        }
        assert_eq!(last, 1.0);
    }

    #[test]
    fn progress_plan_follows_selected_layers() {
        let mut config = progress_test_config(2048, 0);
        config.layers = ExportLayers {
            height: false,
            albedo: true,
            ao: false,
            normals: false,
            roughness: false,
            water_mask: true,
            clouds: false,
            emission: false,
            cloud_reconstruction: false,
            cloud_drivers: false,
        };
        let coordinator = TileCoordinator::try_new(2048, 512).unwrap();
        let labels: Vec<_> = plan_export_steps(&config, &coordinator, None)
            .into_iter()
            .map(|step| step.label)
            .collect();
        assert_eq!(
            labels,
            [
                "Generate terrain",
                "Compute broad AO",
                "Render albedo tiles",
                "Write albedo.png",
                "Write water_mask.png",
            ]
        );
    }

    #[test]
    fn remaining_time_extrapolates_and_formats() {
        assert_eq!(estimate_remaining(Duration::from_secs(1), 0.5), None);
        assert_eq!(estimate_remaining(Duration::from_secs(60), 0.01), None);
        assert_eq!(estimate_remaining(Duration::from_secs(60), 1.0), None);
        let remaining = estimate_remaining(Duration::from_secs(60), 0.25).unwrap();
        assert_eq!(remaining.as_secs(), 180);
        assert_eq!(format_duration(Duration::from_secs(42)), "42s");
        assert_eq!(format_duration(Duration::from_secs(185)), "3m 05s");
        assert_eq!(format_duration(Duration::from_secs(3720)), "1h 02m");
    }

    #[test]
    fn export_config_copies_weather_snapshot_and_weather_defaults_are_stable() {
        let source = WeatherSnapshot {
            seed: 17,
            coverage: 0.8,
            season: 0.25,
            wind_scale: 2.0,
            ..WeatherSnapshot::default()
        };
        let config = ExportConfig {
            face_resolution: 32,
            tile_size: 16,
            output_dir: std::env::temp_dir(),
            planet_name: "snapshot".into(),
            erosion_iterations: 0,
            river_valleys: 0.0,
            glaciers: 0.0,
            layers: ExportLayers::default(),
            weather: source,
            night_lights: 0.0,
            albedo_ao: None,
            cloud_thin_lift: 0.0,
            cloud_synthesis: 0.0,
            storm_intensity: crate::cloud_synthesis::DEFAULT_STORM_INTENSITY,
            lava_glow: 0.0,
            star_direction: [0.0, 0.0, 1.0],
        };
        let mut changed_after_queue = source;
        changed_after_queue.coverage = 0.0;
        changed_after_queue.seed = 99;

        assert_ne!(changed_after_queue, config.weather);
        assert_eq!(config.weather.seed, 17);
        assert_eq!(config.weather.coverage, 0.8);
        assert_eq!(WeatherSnapshot::default().season, 0.5);
        assert_eq!(WeatherSnapshot::default().wind_scale, 1.0);
    }

    #[test]
    fn export_weather_snapshot_is_reproducible_and_preserves_controls() {
        let source = WeatherSnapshot {
            face: 5,
            resolution: 2048,
            seed: 0xDEAD_BEEF,
            surface_seed: 42,
            ocean_fraction: 0.7,
            transport_resolution: 192,
            storm_count: 7,
            coverage: 0.72,
            moisture: 0.34,
            surface_pressure_bar: 1.8,
            base_temp_c: -12.5,
            ocean_level: -0.17,
            axial_tilt_rad: 0.41,
            season: 0.83,
            storm_size: 1.6,
            radius_km: 7_100.0,
            rotation_rate_rad_s: 1.1e-4,
            wind_scale: 0.0,
        };
        let first = export_weather_snapshot(source, export_weather_resolution(8192));
        let second = export_weather_snapshot(source, export_weather_resolution(8192));

        assert_eq!(first, second);
        assert_eq!(first.resolution, 384);
        assert_eq!(first.transport_resolution, 192);
        assert_eq!(first.seed, source.seed);
        assert_eq!(first.wind_scale, 0.0);
        assert_eq!(first.surface_pressure_bar, source.surface_pressure_bar);
        assert_eq!(first.rotation_rate_rad_s, source.rotation_rate_rad_s);
    }

    #[test]
    fn zero_wind_cloud_density_uses_the_shared_preview_fallback() {
        let shared = include_str!("shaders/cloud_wind_fallback.wgsl");
        assert!(shared.contains("fn wind_direction_at"));
        assert!(shared.contains("wind_height_sample"));
        assert!(include_str!("shaders/preview_cubemap.wgsl").contains("fn wind_height_sample"));
        assert!(include_str!("shaders/cloud_export.wgsl").contains("fn wind_height_sample"));
        let snapshot = WeatherSnapshot {
            wind_scale: 0.0,
            rotation_rate_rad_s: std::f32::consts::TAU / 43_200.0,
            ..WeatherSnapshot::default()
        };
        let uniforms = cloud_export_uniforms(snapshot, 0.0);
        assert_eq!(uniforms.cloud_advection, 0.0);
        assert_eq!(uniforms.rotation_rate, 2.0);
    }

    #[test]
    fn staged_weather_terrain_is_reproducible_and_bounded() {
        let root = std::env::temp_dir().join(format!(
            "planet-gen-export-weather-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (stage, _) = staged_fixture(&root, 8, 1);
        let active = AtomicBool::new(false);
        let first = materialize_staged_terrain_for_weather(&stage, 4, &active).unwrap();
        let second = materialize_staged_terrain_for_weather(&stage, 4, &active).unwrap();

        assert_eq!(first.faces, second.faces);
        assert_eq!(first.resolution, 4);
        for values in &first.faces {
            assert_eq!(values.len(), 16);
            assert!(values.iter().all(|value| value.is_finite()));
        }
        assert_eq!(estimated_export_weather_bytes(8192).unwrap(), 53_670_916);
        assert!(estimated_export_weather_bytes(8192).unwrap() <= MAX_8K_OWNED_LIVE_BYTES);
        assert!(materialize_staged_terrain_for_weather(&stage, 4, &AtomicBool::new(true)).is_err());
        drop(stage);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn export_weather_completion_wait_honors_cancellation() {
        let gpu = GpuContext::new().expect("GPU init failed");
        assert!(block_on(wait_for_gpu_completion(&gpu, &AtomicBool::new(true))).is_err());
    }

    #[test]
    fn clouds_exr_uses_the_declared_atomic_named_channel_schema() {
        let path = std::env::temp_dir().join(format!(
            "planet-gen-cloud-schema-{}-{}.exr",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        assert_eq!(
            CLOUD_EXR_CHANNELS,
            [
                "Y",
                "coverage",
                "base_km",
                "thickness_km",
                "character",
                "cirrus",
            ]
        );
        let values = [0.11, 0.22, 1.5, 2.5, 0.55, 0.66];
        let mut writer = AtomicScanlineExrWriter::create(&path, 1, 1, &CLOUD_EXR_CHANNELS).unwrap();
        writer.write_scanline(&values).unwrap();
        writer.finish().unwrap();

        let image = exr::prelude::read_first_flat_layer_from_file(&path).unwrap();
        assert_eq!(
            image.layer_data.encoding.compression,
            exr::prelude::Compression::ZIP16
        );
        let actual: std::collections::HashMap<_, _> = image
            .layer_data
            .channel_data
            .list
            .iter()
            .map(|channel| {
                let exr::image::FlatSamples::F32(values) = &channel.sample_data else {
                    panic!("{} is not a FLOAT channel", channel.name);
                };
                (channel.name.to_string(), values[0])
            })
            .collect();
        let expected: Vec<_> = CLOUD_EXR_CHANNELS
            .iter()
            .copied()
            .zip(values)
            .map(|(name, value)| (name.to_owned(), value))
            .collect();
        assert_eq!(actual.len(), expected.len());
        for (name, value) in expected {
            assert_eq!(actual.get(&name), Some(&value), "wrong value for {name}");
        }
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn cancelled_cloud_export_leaves_no_partial_or_legacy_png() {
        let root = std::env::temp_dir().join(format!(
            "planet-gen-cloud-atomic-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).unwrap();
        let path = root.join("clouds.exr");
        let cancel = AtomicBool::new(true);
        let (stage, _) = staged_fixture(&root, 4, CLOUD_EXR_CHANNELS.len() as u32);
        let mut checkpoints = discard_layer_materialization_checkpoint;
        assert!(
            block_on(export_staged_cloud_exr(
                &stage,
                &path,
                8,
                4,
                &cancel,
                &mut checkpoints
            ))
            .is_err()
        );
        assert!(!path.exists());
        assert!(!path.with_extension("exr.part").exists());
        assert!(!path.with_extension("png").exists());
        for name in ["cloud_density.exr", "cloud_height.exr"] {
            assert!(!root.join(name).exists());
            assert!(!root.join(name).with_extension("exr.part").exists());
        }
        let _ = std::fs::remove_dir_all(root);
    }

    /// The browser build has no worker threads and generates rows one by one;
    /// its files must match the desktop ones.
    #[test]
    fn rows_generated_in_order_match_the_worker_threads() {
        let root =
            std::env::temp_dir().join(format!("planet-gen-row-order-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let stage = ExportStage::create(
            &root,
            StageMetadata {
                face_resolution: 16,
                components: 1,
                halo: 0,
            },
        )
        .unwrap();
        for face in 0..6 {
            let data: Vec<f32> = (0..256u32)
                .map(|texel| (face * 1000 + texel * 7 % 251) as f32)
                .collect();
            stage.write_tile(face, 0, 0, 16, 16, &data).unwrap();
        }
        let cancel = AtomicBool::new(false);
        let mut threaded = Vec::new();
        block_on(consume_staged_equirect_rows_with_worker_cap(
            "row_order",
            &stage,
            32,
            16,
            1,
            &cancel,
            &mut discard_layer_materialization_checkpoint,
            4,
            false,
            4,
            |values| {
                threaded.extend_from_slice(values);
                Ok(())
            },
            || Ok(()),
        ))
        .unwrap();
        let mut in_order = Vec::new();
        block_on(generate_rows_in_order(
            &stage,
            (32, 16, 1),
            staged_sampler_config(16, 1).unwrap(),
            &cancel,
            |_, values, _, _| {
                in_order.extend(values);
                Ok(())
            },
        ))
        .unwrap();
        assert_eq!(threaded.len(), 32 * 16);
        assert_eq!(threaded, in_order);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn cloud_maps_skip_reconstruction_unless_requested() {
        let defaults = ExportLayers::default();
        assert!(defaults.clouds && !defaults.cloud_reconstruction && !defaults.cloud_drivers);
        let root =
            std::env::temp_dir().join(format!("planet-gen-cloud-maps-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let stage = ExportStage::create(
            &root,
            StageMetadata {
                face_resolution: 4,
                components: 6,
                halo: 0,
            },
        )
        .unwrap();
        let row = [2.5, 0.5, 2.0, 6.0, 0.2, 0.1];
        let data: Vec<_> = (0..16).flat_map(|_| row).collect();
        for face in 0..6 {
            stage.write_tile(face, 0, 0, 4, 4, &data).unwrap();
        }
        let metrics = block_on(export_staged_cloud_maps(
            &stage,
            &root.join("clouds.exr"),
            8,
            4,
            false,
            &AtomicBool::new(false),
            &mut discard_layer_materialization_checkpoint,
        ))
        .unwrap();
        assert!(!root.join("clouds.exr").exists());
        let total_bytes: u64 = ["cloud_density.exr", "cloud_height.exr"]
            .iter()
            .map(|name| std::fs::metadata(root.join(name)).unwrap().len())
            .sum();
        assert_eq!(metrics.published_file_bytes, total_bytes);
        assert_eq!(metrics.output_write_bytes, 8 * 4 * 3 * 4);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn cloud_textures_preserve_density_and_height_in_float_channels() {
        let root =
            std::env::temp_dir().join(format!("planet-gen-cloud-pair-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        let stage = ExportStage::create(
            &root,
            StageMetadata {
                face_resolution: 4,
                components: 6,
                halo: 0,
            },
        )
        .unwrap();
        let read = |name: &str, channel_name: &str, count| {
            let image = exr::prelude::read_first_flat_layer_from_file(root.join(name)).unwrap();
            assert_eq!(image.layer_data.size, exr::math::Vec2(8, 4));
            let channels = image.layer_data.channel_data.list;
            assert_eq!(channels.len(), count);
            let channel = channels
                .iter()
                .find(|channel| channel.name.to_string() == channel_name)
                .unwrap();
            let exr::image::FlatSamples::F32(values) = &channel.sample_data else {
                panic!("cloud texture must store FLOAT values");
            };
            values.clone()
        };
        for (density, base, thickness) in [(2.5, 2.0, 6.0), (2.5, 28.0, 4.0), (0.0, 2.0, 6.0)] {
            let row = [density, 0.5, base, thickness, 0.2, 0.1];
            let data: Vec<_> = (0..16).flat_map(|_| row).collect();
            for face in 0..6 {
                stage.write_tile(face, 0, 0, 4, 4, &data).unwrap();
            }
            let metrics = block_on(export_staged_cloud_exr(
                &stage,
                &root.join("clouds.exr"),
                8,
                4,
                &AtomicBool::new(false),
                &mut discard_layer_materialization_checkpoint,
            ))
            .unwrap();
            for value in read("cloud_density.exr", "Y", 1) {
                assert!((value - density).abs() < 1.0e-6);
            }
            // Clear texels keep the heights of the cloud around them.
            let (expected_base, expected_top) = (base, base + thickness);
            let expected_mid = 0.5 * (expected_base + expected_top);
            for value in read("cloud_height.exr", "Y", 4) {
                assert!((0.0..=1.0).contains(&value));
                assert!(
                    (value - (expected_top / CLOUD_HEIGHT_SCALE_KM).clamp(0.0, 1.0)).abs() < 1.0e-6
                );
            }
            for (channel, expected) in [
                ("height_km", expected_mid),
                ("base_km", expected_base),
                ("top_km", expected_top),
            ] {
                for value in read("cloud_height.exr", channel, 4) {
                    assert!((value - expected).abs() < 1.0e-6, "{channel}: {value}");
                }
            }
            let total_bytes: u64 = ["clouds.exr", "cloud_density.exr", "cloud_height.exr"]
                .iter()
                .map(|name| std::fs::metadata(root.join(name)).unwrap().len())
                .sum();
            assert_eq!(metrics.published_file_bytes, total_bytes);
            assert_eq!(metrics.output_write_bytes, 8 * 4 * 9 * 4);
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn zero_cloud_stage_writes_bit_zero_six_channel_exr_deterministically() {
        let root =
            std::env::temp_dir().join(format!("planet-gen-cloud-zero-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let stage = ExportStage::create(
            &root,
            StageMetadata {
                face_resolution: 4,
                components: 6,
                halo: 0,
            },
        )
        .unwrap();
        for face in 0..6 {
            stage.write_tile(face, 0, 0, 4, 4, &[0.0; 96]).unwrap();
        }
        let write = |name: &str| {
            let path = root.join(name);
            let mut checkpoints = discard_layer_materialization_checkpoint;
            block_on(export_staged_cloud_exr(
                &stage,
                &path,
                8,
                4,
                &AtomicBool::new(false),
                &mut checkpoints,
            ))
            .unwrap();
            std::fs::read(&path).unwrap()
        };
        let first = write("clouds.exr");
        let second = write("clouds-copy.exr");
        assert_eq!(first, second);
        let image = exr::prelude::read_first_flat_layer_from_file(root.join("clouds.exr")).unwrap();
        assert_eq!(
            image.layer_data.channel_data.list.len(),
            CLOUD_EXR_CHANNELS.len()
        );
        for channel in &image.layer_data.channel_data.list {
            let exr::image::FlatSamples::F32(values) = &channel.sample_data else {
                panic!("cloud channel must be FLOAT");
            };
            assert!(
                values.iter().all(|value| value.to_bits() == 0),
                "{} was not bit-zero",
                channel.name
            );
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn written_cloud_exr_preserves_cardinals_latitude_polarity_and_seam_continuity() {
        let root = std::env::temp_dir().join(format!(
            "planet-gen-cloud-orientation-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let resolution = 8;
        let stage = ExportStage::create(
            &root,
            StageMetadata {
                face_resolution: resolution,
                components: 6,
                halo: 0,
            },
        )
        .unwrap();
        let faces: [Vec<f32>; 6] = std::array::from_fn(|face| {
            (0..resolution * resolution)
                .flat_map(|index| {
                    let direction = face_uv_to_direction(
                        face,
                        (index % resolution) as f32 / (resolution - 1) as f32,
                        (index / resolution) as f32 / (resolution - 1) as f32,
                    );
                    [direction[0], direction[1], direction[2], 1.0, 0.0, 0.0]
                })
                .collect::<Vec<_>>()
        });
        for (face, values) in faces.iter().enumerate() {
            stage
                .write_tile(face as u32, 0, 0, resolution, resolution, values)
                .unwrap();
        }
        let path = root.join("clouds.exr");
        let mut checkpoints = discard_layer_materialization_checkpoint;
        block_on(export_staged_cloud_exr(
            &stage,
            &path,
            resolution * 2,
            resolution,
            &AtomicBool::new(false),
            &mut checkpoints,
        ))
        .unwrap();
        let image = exr::prelude::read_first_flat_layer_from_file(&path).unwrap();
        let channel = |name: &str| {
            image
                .layer_data
                .channel_data
                .list
                .iter()
                .find(|channel| channel.name.to_string() == name)
                .unwrap_or_else(|| panic!("missing {name} channel"))
        };
        let values = |name: &str| match &channel(name).sample_data {
            exr::image::FlatSamples::F32(values) => values,
            _ => panic!("{name} must be FLOAT"),
        };
        let x = values("Y");
        let y = values("coverage");
        let z = values("base_km");
        let width = (resolution * 2) as usize;
        let equator = resolution as usize / 2 - 1;
        let sample = |values: &[f32], column: usize, row: usize| values[row * width + column];

        assert!(
            sample(z, 0, equator) < -0.9,
            "-Z must be at the first column"
        );
        assert!(
            sample(x, width / 4, equator) < -0.9,
            "-X must be at one quarter"
        );
        assert!(
            sample(z, width / 2, equator) > 0.9,
            "+Z must be at the center"
        );
        assert!(
            sample(x, width * 3 / 4, equator) > 0.9,
            "+X must be at three quarters"
        );
        assert!(sample(y, width / 2, 0) > 0.9, "north must be the first row");
        assert!(
            sample(y, width / 2, resolution as usize - 1) < -0.9,
            "south must be the last row"
        );

        let seam_delta = [x, y, z]
            .into_iter()
            .map(|values| {
                let delta = sample(values, 0, equator) - sample(values, width - 1, equator);
                delta * delta
            })
            .sum::<f32>()
            .sqrt();
        assert!(
            seam_delta < 0.5,
            "first/last columns are discontinuous: {seam_delta}"
        );
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn eight_k_staged_sampler_cache_remains_bounded_below_one_face() {
        let (region_side, cache_regions) = staged_sampler_config(8192, 4).unwrap();
        assert_eq!(region_side, 512);
        assert_eq!(cache_regions, STAGED_SAMPLE_CACHE_REGIONS);
        let cache_values = cache_regions * region_side as usize * region_side as usize * 4;
        assert!(cache_values < 8192_usize * 8192 * 4);
    }

    fn directional_terrain(resolution: u32) -> TectonicTerrain {
        TectonicTerrain {
            faces: std::array::from_fn(|face| {
                (0..resolution as usize * resolution as usize)
                    .map(|index| {
                        let x = index % resolution as usize;
                        let y = index / resolution as usize;
                        let direction = face_uv_to_direction(
                            face,
                            x as f32 / (resolution - 1) as f32,
                            y as f32 / (resolution - 1) as f32,
                        );
                        direction[0] + direction[1] + direction[2]
                    })
                    .collect()
            }),
            resolution,
        }
    }

    fn u5_validation_snapshot() -> WeatherSnapshot {
        WeatherSnapshot {
            resolution: 32,
            seed: 42,
            storm_count: 4,
            coverage: 0.65,
            moisture: 0.85,
            surface_pressure_bar: 0.8,
            base_temp_c: 15.0,
            ocean_level: -0.1,
            axial_tilt_rad: 0.35,
            season: 0.5,
            storm_size: 1.25,
            radius_km: 6371.0,
            rotation_rate_rad_s: std::f32::consts::TAU / 86_400.0,
            wind_scale: 1.0,
            ..WeatherSnapshot::default()
        }
    }

    fn u5_validation_cloud_faces(
        gpu: &GpuContext,
        snapshot: WeatherSnapshot,
        terrain: &TectonicTerrain,
        tile_size: u32,
    ) -> [Vec<f32>; 6] {
        u5_validation_cloud_faces_with(gpu, snapshot, terrain, tile_size, 0.0)
    }

    fn u5_validation_cloud_faces_with(
        gpu: &GpuContext,
        snapshot: WeatherSnapshot,
        terrain: &TectonicTerrain,
        tile_size: u32,
        synthesis_strength: f32,
    ) -> [Vec<f32>; 6] {
        let wind = WindFieldPipeline::new(gpu).expect("U5 wind pipeline unavailable");
        let dynamics =
            wind.create_textures(gpu, snapshot.resolution, terrain, snapshot.ocean_level);
        wind.generate_gpu(
            gpu,
            terrain,
            &dynamics,
            snapshot.seed,
            snapshot.ocean_level,
            snapshot.axial_tilt_rad,
            snapshot.season,
            earth_relative_rotation_rate(snapshot.rotation_rate_rad_s),
            snapshot.base_temp_c,
            snapshot.surface_pressure_bar,
            snapshot.wind_scale,
        );
        let weather_pipeline =
            WeatherFieldPipeline::new(gpu).expect("U5 weather pipeline unavailable");
        let weather = weather_pipeline.create_textures(gpu, snapshot.resolution);
        weather_pipeline.generate(gpu, snapshot, terrain, &dynamics, &weather);

        let root = std::env::temp_dir().join(format!(
            "planet-gen-u5-cloud-validation-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .expect("system clock before Unix epoch")
                .as_nanos()
        ));
        std::fs::create_dir_all(&root).expect("create U5 validation output directory");
        let coordinator = TileCoordinator::try_new(snapshot.resolution, tile_size)
            .expect("valid U5 cloud tile size");
        let stage = block_on(stage_cloud_faces(
            gpu,
            &root,
            terrain,
            &dynamics,
            &weather,
            snapshot,
            0.0,
            &crate::cloud_synthesis::weather_systems(&snapshot, synthesis_strength, |direction| {
                sample_cubemap_height(terrain, direction) < snapshot.ocean_level
            }),
            &coordinator,
            &mut ProgressTracker::new(&std::sync::mpsc::channel().0, 1),
            &AtomicBool::new(false),
        ))
        .expect("stage U5 cloud validation faces");
        let faces = std::array::from_fn(|face| {
            stage
                .read_region(face as u32, 0, 0, snapshot.resolution, snapshot.resolution)
                .expect("read complete U5 cloud face")
        });
        drop(stage);
        let _ = std::fs::remove_dir_all(root);
        faces
    }

    fn u5_y_metrics(reference: &[Vec<f32>; 6], candidate: &[Vec<f32>; 6]) -> (f32, f32, f32, f32) {
        let mut y_errors = Vec::new();
        let mut coverage_errors = Vec::new();
        let mut reference_y = Vec::new();
        let mut candidate_y = Vec::new();
        for (reference_face, candidate_face) in reference.iter().zip(candidate) {
            for (reference_pixel, candidate_pixel) in reference_face
                .chunks_exact(CLOUD_EXR_CHANNELS.len())
                .zip(candidate_face.chunks_exact(CLOUD_EXR_CHANNELS.len()))
            {
                let error = (reference_pixel[0] - candidate_pixel[0]).abs();
                y_errors.push(error);
                if reference_pixel[0] >= 0.01 {
                    coverage_errors.push((reference_pixel[1] - candidate_pixel[1]).abs());
                    reference_y.push(reference_pixel[0]);
                    candidate_y.push(candidate_pixel[0]);
                }
            }
        }
        y_errors.sort_by(f32::total_cmp);
        let y_mae = y_errors.iter().sum::<f32>() / y_errors.len().max(1) as f32;
        let y_p95 = y_errors[(y_errors.len().saturating_sub(1) * 95) / 100];
        let coverage_delta =
            coverage_errors.iter().sum::<f32>() / coverage_errors.len().max(1) as f32;
        let reference_mean = reference_y.iter().sum::<f32>() / reference_y.len().max(1) as f32;
        let candidate_mean = candidate_y.iter().sum::<f32>() / candidate_y.len().max(1) as f32;
        let (covariance, reference_variance, candidate_variance) =
            reference_y.iter().zip(&candidate_y).fold(
                (0.0, 0.0, 0.0),
                |(covariance, reference_variance, candidate_variance), (left, right)| {
                    let left = *left - reference_mean;
                    let right = *right - candidate_mean;
                    (
                        covariance + left * right,
                        reference_variance + left * left,
                        candidate_variance + right * right,
                    )
                },
            );
        let correlation = covariance
            / (reference_variance * candidate_variance)
                .sqrt()
                .max(f32::EPSILON);
        (y_mae, coverage_delta, correlation, y_p95)
    }

    fn u5_max_shared_boundary_delta(faces: &[Vec<f32>; 6], resolution: u32) -> f32 {
        let mut shared_values = BTreeMap::<(i32, i32, i32), Vec<f32>>::new();
        for (face, values) in faces.iter().enumerate() {
            for y in 0..resolution as usize {
                for x in 0..resolution as usize {
                    if x != 0
                        && y != 0
                        && x + 1 != resolution as usize
                        && y + 1 != resolution as usize
                    {
                        continue;
                    }
                    let direction = face_uv_to_direction(
                        face,
                        x as f32 / (resolution - 1) as f32,
                        y as f32 / (resolution - 1) as f32,
                    );
                    let length = direction
                        .iter()
                        .map(|value| value * value)
                        .sum::<f32>()
                        .sqrt();
                    let key = (
                        (direction[0] / length * 1_000_000.0).round() as i32,
                        (direction[1] / length * 1_000_000.0).round() as i32,
                        (direction[2] / length * 1_000_000.0).round() as i32,
                    );
                    shared_values
                        .entry(key)
                        .or_default()
                        .push(values[(y * resolution as usize + x) * CLOUD_EXR_CHANNELS.len()]);
                }
            }
        }
        let deltas = shared_values
            .values()
            .filter(|values| values.len() > 1)
            .map(|values| {
                values.iter().copied().fold(f32::NEG_INFINITY, f32::max)
                    - values.iter().copied().fold(f32::INFINITY, f32::min)
            })
            .collect::<Vec<_>>();
        assert!(
            deltas.len() >= 12,
            "U5 must sample all shared edges and corners"
        );
        deltas.into_iter().fold(0.0, f32::max)
    }

    #[test]
    fn u5_shared_cloud_export_parity_gates_are_deterministic_and_seam_safe() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let snapshot = u5_validation_snapshot();
        let terrain = directional_terrain(snapshot.resolution);
        let direct = u5_validation_cloud_faces(&gpu, snapshot, &terrain, snapshot.resolution);
        let tiled = u5_validation_cloud_faces(&gpu, snapshot, &terrain, 16);
        let repeat = u5_validation_cloud_faces(&gpu, snapshot, &terrain, snapshot.resolution);

        // Preview and export compile the same density include; this compares the shared
        // world-space rays before tiled staging changes their output ownership.
        let shared_density = include_str!("shaders/cloud_density.wgsl");
        assert!(shared_density.contains("fn weather_cloud_sample"));
        assert!(
            include_str!("preview.rs").contains("include_str!(\"shaders/cloud_density.wgsl\")")
        );
        assert!(include_str!("export.rs").contains("include_str!(\"shaders/cloud_density.wgsl\")"));
        // FE-089: export must use the shared land-segment path (which samples
        // weather_cloud_sample internally in cloud_density.wgsl), not a bare
        // point sample — this is what keeps preview and export over land in step.
        assert!(include_str!("shaders/cloud_export_columns.wgsl").contains("cloud_column_sample"));
        assert!(shared_density.contains("weather_cloud_layers_land_segment"));

        let (y_mae, coverage_delta, directional_correlation, y_p95) = u5_y_metrics(&direct, &tiled);
        assert!(y_mae <= 0.03, "shared-ray Y MAE={y_mae}");
        assert!(
            coverage_delta <= 0.02,
            "shared-ray coverage delta={coverage_delta}"
        );
        assert!(
            directional_correlation >= 0.95,
            "shared-ray directional correlation={directional_correlation}"
        );
        assert!(y_p95 <= 0.05, "shared-ray Y p95 error={y_p95}");
        let direct_seam = u5_max_shared_boundary_delta(&direct, snapshot.resolution);
        let tiled_seam = u5_max_shared_boundary_delta(&tiled, snapshot.resolution);
        assert!(
            direct_seam <= 0.02,
            "direct seam/corner delta={direct_seam}"
        );
        assert!(tiled_seam <= 0.02, "tiled seam/corner delta={tiled_seam}");
        println!(
            "U5 shared-ray: Y_MAE={y_mae:.8}, coverage_delta={coverage_delta:.8}, directional_correlation={directional_correlation:.8}, Y_p95={y_p95:.8}, direct_seam={direct_seam:.8}, tiled_seam={tiled_seam:.8}"
        );

        for (first, second) in direct.iter().zip(&repeat) {
            for (first, second) in first.iter().zip(second) {
                assert!(
                    (first - second).abs() <= 1.0e-6,
                    "same-adapter export drift={}",
                    (first - second).abs()
                );
            }
        }
    }

    #[test]
    fn synthesized_cloud_export_is_deterministic_tile_independent_and_seam_safe() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let snapshot = WeatherSnapshot {
            resolution: 48,
            ..u5_validation_snapshot()
        };
        let terrain = directional_terrain(snapshot.resolution);
        let faces = |tile_size, strength| {
            u5_validation_cloud_faces_with(&gpu, snapshot, &terrain, tile_size, strength)
        };
        let direct = faces(snapshot.resolution, 1.0);
        let tiled = faces(16, 1.0);
        let repeat = faces(snapshot.resolution, 1.0);
        let solver = faces(snapshot.resolution, 0.0);
        for ((direct, tiled), repeat) in direct.iter().zip(&tiled).zip(&repeat) {
            for ((direct, tiled), repeat) in direct.iter().zip(tiled).zip(repeat) {
                assert!((direct - tiled).abs() <= 1.0e-6, "tiling changed a column");
                assert!((direct - repeat).abs() <= 1.0e-6, "same-adapter drift");
            }
        }
        // Synthesized columns are functions of direction: shared cube edges and
        // corners agree like the solver field's.
        let seam = u5_max_shared_boundary_delta(&direct, snapshot.resolution);
        assert!(seam <= 0.02, "synthesized seam/corner delta={seam}");
        // Synthesis restructures the field: it is not the solver's.
        let (y_mae, _, correlation, _) = u5_y_metrics(&solver, &direct);
        assert!(
            y_mae > 0.01,
            "synthesis left the solver field unchanged ({y_mae})"
        );
        println!(
            "synthesis vs solver: Y_MAE={y_mae:.4} correlation={correlation:.3} seam={seam:.6}"
        );
    }

    #[test]
    fn synthesized_cloud_amount_does_not_depend_on_export_resolution() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let snapshot = WeatherSnapshot {
            resolution: 48,
            ..u5_validation_snapshot()
        };
        let terrain = directional_terrain(snapshot.resolution);
        let wind = WindFieldPipeline::new(&gpu).expect("wind pipeline");
        let dynamics =
            wind.create_textures(&gpu, snapshot.resolution, &terrain, snapshot.ocean_level);
        wind.generate_gpu(
            &gpu,
            &terrain,
            &dynamics,
            snapshot.seed,
            snapshot.ocean_level,
            snapshot.axial_tilt_rad,
            snapshot.season,
            earth_relative_rotation_rate(snapshot.rotation_rate_rad_s),
            snapshot.base_temp_c,
            snapshot.surface_pressure_bar,
            snapshot.wind_scale,
        );
        let weather_pipeline = WeatherFieldPipeline::new(&gpu).expect("weather pipeline");
        let weather = weather_pipeline.create_textures(&gpu, snapshot.resolution);
        weather_pipeline.generate(&gpu, snapshot, &terrain, &dynamics, &weather);
        let synthesis = crate::cloud_synthesis::weather_systems(&snapshot, 1.0, |direction| {
            sample_cubemap_height(&terrain, direction) < snapshot.ocean_level
        });
        // Area-weighted mean physical optical depth (the bridge's curve).
        let mean_tau = |width: u32| {
            let columns = render_cloud_columns_equirect(
                &gpu, &terrain, &dynamics, &weather, snapshot, 0.0, &synthesis, None, width, None,
            )
            .expect("render columns");
            let height = width / 2;
            let (mut sum, mut area) = (0.0f64, 0.0f64);
            for (index, column) in columns.chunks_exact(CLOUD_EXR_CHANNELS.len()).enumerate() {
                let y = index as u32 / width;
                let latitude = std::f64::consts::PI * (0.5 - (y as f64 + 0.5) / height as f64);
                let depth = column[0];
                let t = ((depth - 0.05) / 0.3).clamp(0.0, 1.0);
                let tau = 36.0 * (depth - 0.05).max(0.0) * t.powf(0.6);
                sum += f64::from(tau) * latitude.cos();
                area += latitude.cos();
            }
            sum / area
        };
        let coarse = mean_tau(64);
        let fine = mean_tau(512);
        // Unresolved structure turns into soft edges, not lost or added cloud.
        assert!(
            coarse > 0.5,
            "synthesized clouds expected (mean tau {coarse})"
        );
        assert!(
            (coarse / fine - 1.0).abs() < 0.12,
            "mean optical depth 64px {coarse:.3} vs 512px {fine:.3}"
        );
    }

    #[test]
    fn staged_cloud_faces_carry_no_detail_finer_than_the_equirect_pixel() {
        // The cube faces are resampled into a 2N x N map whose pixels span
        // pi / N radians, up to 3x a cube texel. Detail resolved at the texel
        // aliased into speckle there; the staged map must vary from pixel to
        // pixel like the clouds evaluated at the map's own pixels.
        let gpu = GpuContext::new().expect("GPU init failed");
        let snapshot = WeatherSnapshot {
            resolution: 64,
            // Small enough that the fine band resolves at the texel but not at
            // the pixel: thresholded there, it turns into speckle.
            radius_km: 80.0,
            ..u5_validation_snapshot()
        };
        let terrain = directional_terrain(snapshot.resolution);
        let wind = WindFieldPipeline::new(&gpu).expect("wind pipeline");
        let dynamics =
            wind.create_textures(&gpu, snapshot.resolution, &terrain, snapshot.ocean_level);
        wind.generate_gpu(
            &gpu,
            &terrain,
            &dynamics,
            snapshot.seed,
            snapshot.ocean_level,
            snapshot.axial_tilt_rad,
            snapshot.season,
            earth_relative_rotation_rate(snapshot.rotation_rate_rad_s),
            snapshot.base_temp_c,
            snapshot.surface_pressure_bar,
            snapshot.wind_scale,
        );
        let weather_pipeline = WeatherFieldPipeline::new(&gpu).expect("weather pipeline");
        let weather = weather_pipeline.create_textures(&gpu, snapshot.resolution);
        weather_pipeline.generate(&gpu, snapshot, &terrain, &dynamics, &weather);
        let synthesis = crate::cloud_synthesis::weather_systems(&snapshot, 1.0, |direction| {
            sample_cubemap_height(&terrain, direction) < snapshot.ocean_level
        });
        let root =
            std::env::temp_dir().join(format!("planet-gen-cloud-footprint-{}", std::process::id()));
        std::fs::create_dir_all(&root).expect("create output directory");
        let coordinator =
            TileCoordinator::try_new(snapshot.resolution, snapshot.resolution).expect("tiles");
        let stage = block_on(stage_cloud_faces(
            &gpu,
            &root,
            &terrain,
            &dynamics,
            &weather,
            snapshot,
            0.0,
            &synthesis,
            &coordinator,
            &mut ProgressTracker::new(&std::sync::mpsc::channel().0, 1),
            &AtomicBool::new(false),
        ))
        .expect("stage cloud faces");
        let faces: [Vec<f32>; 6] = std::array::from_fn(|face| {
            stage
                .read_region(face as u32, 0, 0, snapshot.resolution, snapshot.resolution)
                .expect("read face")
                .chunks_exact(CLOUD_EXR_CHANNELS.len())
                .map(|column| column[0])
                .collect()
        });
        drop(stage);
        let _ = std::fs::remove_dir_all(root);
        let (staged, width, height) = cubemap_to_equirect(&faces, snapshot.resolution, 1);
        let direct: Vec<f32> = render_cloud_columns_equirect(
            &gpu, &terrain, &dynamics, &weather, snapshot, 0.0, &synthesis, None, width, None,
        )
        .expect("render columns")
        .chunks_exact(CLOUD_EXR_CHANNELS.len())
        .map(|column| column[0])
        .collect();
        // Mean squared east-west step over the variance, away from the poles.
        let roughness = |map: &[f32]| {
            let (mut steps, mut sum, mut sum_sq, mut count) = (0.0f64, 0.0f64, 0.0f64, 0.0f64);
            for y in height / 6..height * 5 / 6 {
                for x in 0..width {
                    let value = f64::from(map[(y * width + x) as usize]);
                    let next = f64::from(map[(y * width + (x + 1) % width) as usize]);
                    steps += (next - value).powi(2);
                    sum += value;
                    sum_sq += value * value;
                    count += 1.0;
                }
            }
            let variance = sum_sq / count - (sum / count).powi(2);
            steps / count / variance.max(1.0e-12)
        };
        let (staged_roughness, direct_roughness) = (roughness(&staged), roughness(&direct));
        // Bilinear resampling smooths a band-limited map (0.93x here); texel
        // detail aliased made it rougher than the direct map (1.13x).
        assert!(
            staged_roughness < direct_roughness,
            "staged map rougher than its pixels allow: {staged_roughness:.4} vs direct {direct_roughness:.4}"
        );
        println!("roughness staged {staged_roughness:.4} direct {direct_roughness:.4}");
    }

    #[test]
    fn exported_clouds_are_not_cut_at_one_pixel_and_keep_their_cover() {
        // Blender magnifies the exported map, so clouds and holes thresholded
        // from octaves barely resolved at the pixel turn into a field of
        // smooth blobs. The export cuts only at two pixels; the preview's cut
        // (scale 1) is rebuilt here from the same shader for comparison, on an
        // 8K band across the tropics, where the fine band resolves.
        let gpu = GpuContext::new().expect("GPU init failed");
        let snapshot = WeatherSnapshot {
            resolution: 64,
            // Broken cloud, as in the presets (0.4); 0.65 is mostly decks.
            coverage: 0.35,
            ..u5_validation_snapshot()
        };
        let terrain = directional_terrain(snapshot.resolution);
        let wind = WindFieldPipeline::new(&gpu).expect("wind pipeline");
        let dynamics =
            wind.create_textures(&gpu, snapshot.resolution, &terrain, snapshot.ocean_level);
        wind.generate_gpu(
            &gpu,
            &terrain,
            &dynamics,
            snapshot.seed,
            snapshot.ocean_level,
            snapshot.axial_tilt_rad,
            snapshot.season,
            earth_relative_rotation_rate(snapshot.rotation_rate_rad_s),
            snapshot.base_temp_c,
            snapshot.surface_pressure_bar,
            snapshot.wind_scale,
        );
        let weather_pipeline = WeatherFieldPipeline::new(&gpu).expect("weather pipeline");
        let weather = weather_pipeline.create_textures(&gpu, snapshot.resolution);
        weather_pipeline.generate(&gpu, snapshot, &terrain, &dynamics, &weather);
        let synthesis = crate::cloud_synthesis::weather_systems(&snapshot, 1.0, |direction| {
            sample_cubemap_height(&terrain, direction) < snapshot.ocean_level
        });
        let pixel_cut = CLOUD_SYNTHESIS_WGSL
            .replace(
                "select(1.0, CS_MAGNIFIED_HOLE_FOOTPRINT, cs_magnified)",
                "1.0",
            )
            .replace(
                "select(vec2<f32>(0.8, 0.95), vec2<f32>(0.7, 0.9), cs_magnified)",
                "vec2<f32>(0.8, 0.95)",
            );
        assert_ne!(pixel_cut, CLOUD_SYNTHESIS_WGSL, "the magnified cut moved");
        let width = 16384;
        let height = 96;
        let rows = (width / 4 - height / 2, height);
        let render = |source: Option<&str>| -> Vec<f32> {
            render_cloud_columns_equirect(
                &gpu,
                &terrain,
                &dynamics,
                &weather,
                snapshot,
                0.0,
                &synthesis,
                source,
                width,
                Some(rows),
            )
            .expect("render columns")
            .chunks_exact(CLOUD_EXR_CHANNELS.len())
            .map(|column| column[0])
            .collect()
        };
        let (exported, pixel) = (render(None), render(Some(&pixel_cut)));
        // Mean squared east-west step over the variance, and the cloud
        // fraction.
        let stats = |map: &[f32]| {
            let (mut steps, mut sum, mut sum_sq, mut cloudy, mut count) =
                (0.0f64, 0.0f64, 0.0f64, 0.0f64, 0.0f64);
            for y in 0..height {
                for x in 0..width {
                    let value = f64::from(map[(y * width + x) as usize]);
                    let next = f64::from(map[(y * width + (x + 1) % width) as usize]);
                    steps += (next - value).powi(2);
                    sum += value;
                    sum_sq += value * value;
                    cloudy += f64::from(u8::from(value > 0.05));
                    count += 1.0;
                }
            }
            let variance = sum_sq / count - (sum / count).powi(2);
            (steps / count / variance.max(1.0e-12), cloudy / count)
        };
        let ((exported_roughness, exported_cover), (pixel_roughness, pixel_cover)) =
            (stats(&exported), stats(&pixel));
        println!(
            "roughness exported {exported_roughness:.4} pixel cut {pixel_roughness:.4}; \
             cover {exported_cover:.4} vs {pixel_cover:.4}"
        );
        // 0.024 vs 0.25 here, cover 0.263 either way.
        assert!(
            exported_roughness < 0.25 * pixel_roughness,
            "exported clouds still cut at the pixel: roughness {exported_roughness:.4} vs {pixel_roughness:.4}"
        );
        assert!(
            (exported_cover - pixel_cover).abs() < 0.01,
            "the cut changed the cloud fraction: {exported_cover:.4} vs {pixel_cover:.4}"
        );
    }

    #[test]
    fn exported_cloud_heights_stay_continuous_where_the_fine_band_resolves() {
        // Base and thickness mix the low and deep layers by optical weight and
        // switch to the cirrus layer's where cirrus dominates. Mixed at the pixel, a hole in a resolved low deck showed the
        // cirrus above it and the heights jumped by up to 12 km between
        // neighbours; height maps interpolated across those jumps fold.
        let gpu = GpuContext::new().expect("GPU init failed");
        let snapshot = WeatherSnapshot {
            resolution: 64,
            // The limits below are for one scene, and how many towers meet
            // cirrus varies up to tenfold between scenes. At 1 bar no pressure
            // scaling moves its weather.
            surface_pressure_bar: 1.0,
            ..u5_validation_snapshot()
        };
        let terrain = directional_terrain(snapshot.resolution);
        let wind = WindFieldPipeline::new(&gpu).expect("wind pipeline");
        let dynamics =
            wind.create_textures(&gpu, snapshot.resolution, &terrain, snapshot.ocean_level);
        wind.generate_gpu(
            &gpu,
            &terrain,
            &dynamics,
            snapshot.seed,
            snapshot.ocean_level,
            snapshot.axial_tilt_rad,
            snapshot.season,
            earth_relative_rotation_rate(snapshot.rotation_rate_rad_s),
            snapshot.base_temp_c,
            snapshot.surface_pressure_bar,
            snapshot.wind_scale,
        );
        let weather_pipeline = WeatherFieldPipeline::new(&gpu).expect("weather pipeline");
        let weather = weather_pipeline.create_textures(&gpu, snapshot.resolution);
        weather_pipeline.generate(&gpu, snapshot, &terrain, &dynamics, &weather);
        let synthesis = crate::cloud_synthesis::weather_systems(&snapshot, 1.0, |direction| {
            sample_cubemap_height(&terrain, direction) < snapshot.ocean_level
        });
        // A 16K band near 20 N, where cirrus overlies broken low cloud.
        let width = 16384u32;
        let (first_row, rows) = (3072u32, 256u32);
        let columns = render_cloud_columns_equirect(
            &gpu,
            &terrain,
            &dynamics,
            &weather,
            snapshot,
            0.0,
            &synthesis,
            None,
            width,
            Some((first_row, rows)),
        )
        .expect("render columns");
        let column = |x: u32, y: u32| {
            let index = (y * width + x % width) as usize * CLOUD_EXR_CHANNELS.len();
            &columns[index..index + CLOUD_EXR_CHANNELS.len()]
        };
        // East-west steps of base or top, km, between cloudy neighbours of
        // similar optical depth: where the cloud does not change, its height
        // should not either. Towers rising out of thin cloud are left out.
        let mut steps = Vec::new();
        let (mut clear_edges, mut filled_edges) = (0, 0);
        // Cloudy columns whose base sits between the low and deep layers'
        // (under 3 km) and the cirrus base (tropopause - 3 km): a slab mixed
        // from layers kilometres apart, where no layer has cloud.
        let (mut cloudy, mut between) = (0usize, 0usize);
        for y in 0..rows {
            for x in 0..width {
                let (a, b) = (column(x, y), column(x + 1, y));
                if a[0] > 0.05 {
                    cloudy += 1;
                    between += usize::from((3.0..7.0).contains(&a[2]));
                }
                let (thin, thick) = (a[0].min(b[0]), a[0].max(b[0]));
                if thin > 0.05 && thick < 2.0 * thin {
                    steps.push((a[2] - b[2]).abs().max((a[2] + a[3] - b[2] - b[3]).abs()));
                }
                if thick > 0.05 && thin <= 0.0 {
                    clear_edges += 1;
                    filled_edges += usize::from(a[3].min(b[3]) > 0.0);
                }
            }
        }
        steps.sort_by(f32::total_cmp);
        let p999 = steps[(steps.len() - 1) * 999 / 1000];
        let large = steps.iter().filter(|step| **step > 3.0).count();
        // Mixed at the pixel: p99.9 3.65 km, 3783 steps over 3 km in 1.97M.
        println!(
            "height steps over {} pairs: p99.9 {p999:.3} km, {large} over 3 km; \
             clear edges filled {filled_edges}/{clear_edges}; \
             base 3-7 km at {between}/{cloudy} cloudy columns",
            steps.len()
        );
        assert!(steps.len() > 100_000, "cloudy band expected");
        assert!(
            p999 < 1.5,
            "cloud heights jump between neighbours: p99.9 {p999:.3} km"
        );
        // This scene without any tropical cyclone has 1.0 in 10,000, with its
        // four 1.2, and mixed at the pixel it had 19.
        assert!(
            large * 5_000 < steps.len(),
            "cloud heights jump by over 3 km at {large} of {} pairs",
            steps.len()
        );
        // A weighted mean across all three layers: 56592 of 2.28M.
        assert!(
            between * 100 < cloudy,
            "cloud bases between the layers: {between}/{cloudy}"
        );
        // Clear texels at a cloud's edge carry its heights, so interpolating
        // the height map there does not pull the edge to the ground.
        assert!(
            filled_edges * 100 >= clear_edges * 99,
            "clear edge texels without heights: {filled_edges}/{clear_edges}"
        );
    }

    #[test]
    fn u5_cloud_snapshot_controls_change_export_while_presentation_controls_cannot() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let snapshot = u5_validation_snapshot();
        let terrain = directional_terrain(snapshot.resolution);
        let baseline = u5_validation_cloud_faces(&gpu, snapshot, &terrain, snapshot.resolution);
        let terrain_variant = TectonicTerrain {
            faces: std::array::from_fn(|face| {
                terrain.faces[face]
                    .iter()
                    .enumerate()
                    .map(|(index, height)| {
                        height + (index as f32 * 0.17 + face as f32).sin() * 0.15
                    })
                    .collect()
            }),
            resolution: terrain.resolution,
        };
        let variants = [
            (
                "seed",
                WeatherSnapshot {
                    seed: 43,
                    ..snapshot
                },
                &terrain,
            ),
            (
                "moisture",
                WeatherSnapshot {
                    moisture: 0.45,
                    ..snapshot
                },
                &terrain,
            ),
            (
                "season",
                WeatherSnapshot {
                    season: 0.85,
                    ..snapshot
                },
                &terrain,
            ),
            (
                "wind",
                WeatherSnapshot {
                    wind_scale: 2.0,
                    ..snapshot
                },
                &terrain,
            ),
            ("terrain", snapshot, &terrain_variant),
        ];
        for (label, changed_snapshot, changed_terrain) in variants {
            let changed = u5_validation_cloud_faces(
                &gpu,
                changed_snapshot,
                changed_terrain,
                snapshot.resolution,
            );
            let (_, _, correlation, y_p95) = u5_y_metrics(&baseline, &changed);
            assert!(
                correlation < 0.999_999 || y_p95 > 1.0e-6,
                "{label} did not change the shared preview/export weather result"
            );
        }

        let storms = WeatherSnapshot {
            storm_count: 8,
            storm_size: 3.0,
            ..snapshot
        };
        assert_eq!(export_weather_snapshot(storms, snapshot.resolution), storms);
        assert!(include_str!("shaders/weather_spinup.wgsl").contains("params.storm_count"));
        assert!(include_str!("shaders/weather_spinup.wgsl").contains("params.storm_size"));

        let exported_uniforms = cloud_export_uniforms(snapshot, 0.0);
        assert_eq!(exported_uniforms.show_clouds, 1.0);
        assert_eq!(exported_uniforms.cloud_opacity, 1.0);
        // Sub-texel detail is a preview presentation; export keeps the solver field.
        assert_eq!(exported_uniforms.cloud_detail, 0.0);
        assert_eq!(exported_uniforms.show_cloud_shadows, 0.0);
    }

    #[test]
    fn u5_zero_coverage_is_bit_zero_before_atomic_export() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let snapshot = WeatherSnapshot {
            coverage: 0.0,
            ..u5_validation_snapshot()
        };
        let terrain = directional_terrain(snapshot.resolution);
        let faces = u5_validation_cloud_faces(&gpu, snapshot, &terrain, snapshot.resolution);
        assert!(faces.iter().flatten().all(|value| value.to_bits() == 0));
    }

    #[test]
    fn reconstruction_keeps_zero_delta_continuous_across_cube_edges() {
        let full = directional_terrain(8);
        let meso = directional_terrain(2);
        let reconstructed = reconstruct_8k_from_meso_delta(&full, &meso, &meso).unwrap();
        for (actual, expected) in reconstructed.faces.iter().zip(&full.faces) {
            assert!(
                actual
                    .iter()
                    .zip(expected)
                    .all(|(actual, expected)| (actual - expected).abs() < 1e-6)
            );
        }
        for direction in [[1.0, 0.0, 1.0], [1.0, 1.0, 0.0], [0.0, 1.0, 1.0]] {
            let before = sample_cubemap_height(&full, direction);
            let after = sample_cubemap_height(&reconstructed, direction);
            assert!((before - after).abs() < f32::EPSILON);
        }
    }

    #[test]
    fn reconstruction_preserves_nonzero_delta_across_all_cube_edges_and_corners() {
        let full = directional_terrain(8);
        let meso = directional_terrain(2);
        let mut eroded = meso.clone();
        for (face, values) in eroded.faces.iter_mut().enumerate() {
            for (index, value) in values.iter_mut().enumerate() {
                let x = index % meso.resolution as usize;
                let y = index / meso.resolution as usize;
                let direction = face_uv_to_direction(
                    face,
                    x as f32 / (meso.resolution - 1) as f32,
                    y as f32 / (meso.resolution - 1) as f32,
                );
                let length = (direction[0] * direction[0]
                    + direction[1] * direction[1]
                    + direction[2] * direction[2])
                    .sqrt();
                *value += 0.15 * (direction[0] / length) + 0.1 * (direction[1] / length).powi(2)
                    - 0.05 * (direction[2] / length);
            }
        }
        let first = reconstruct_8k_from_meso_delta(&full, &meso, &eroded).unwrap();
        let second = reconstruct_8k_from_meso_delta(&full, &meso, &eroded).unwrap();
        assert_eq!(first.faces, second.faces);
        let mut boundary_values = std::collections::BTreeMap::<(i32, i32, i32), Vec<f32>>::new();
        for (face, values) in first.faces.iter().enumerate() {
            for y in 0..first.resolution as usize {
                for x in 0..first.resolution as usize {
                    if x != 0
                        && y != 0
                        && x + 1 != first.resolution as usize
                        && y + 1 != first.resolution as usize
                    {
                        continue;
                    }
                    let direction = face_uv_to_direction(
                        face,
                        x as f32 / (first.resolution - 1) as f32,
                        y as f32 / (first.resolution - 1) as f32,
                    );
                    let length = (direction[0] * direction[0]
                        + direction[1] * direction[1]
                        + direction[2] * direction[2])
                        .sqrt();
                    let key = (
                        (direction[0] / length * 1_000_000.0).round() as i32,
                        (direction[1] / length * 1_000_000.0).round() as i32,
                        (direction[2] / length * 1_000_000.0).round() as i32,
                    );
                    boundary_values
                        .entry(key)
                        .or_default()
                        .push(values[y * first.resolution as usize + x]);
                }
            }
        }
        let shared_boundaries = boundary_values
            .values()
            .filter(|values| values.len() > 1)
            .collect::<Vec<_>>();
        assert!(shared_boundaries.len() >= 12);
        for values in shared_boundaries {
            let min = values.iter().copied().fold(f32::INFINITY, f32::min);
            let max = values.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            assert!(
                (max - min).abs() < 1e-5,
                "shared edge/corner discontinuity: {values:?}"
            );
        }
    }

    #[test]
    fn reconstruction_returns_structured_cancellation_before_work() {
        let full = directional_terrain(8);
        let meso = directional_terrain(2);
        let cancel = AtomicBool::new(true);
        assert!(matches!(
            reconstruct_8k_from_meso_delta_with_cancel(&full, &meso, &meso, &cancel),
            Err(ReconstructionError::Cancelled)
        ));
    }

    #[test]
    fn meso_reconstruction_reuses_full_resolution_storage() {
        let mut full = directional_terrain(16);
        let original = full.clone();
        let meso = directional_terrain(4);
        let mut eroded = meso.clone();
        for height in eroded.faces.iter_mut().flatten() {
            *height -= 0.125;
        }
        let pointers = full.faces.each_ref().map(|face| face.as_ptr());
        reconstruct_meso_delta_in_place(&mut full, &meso, &eroded, &AtomicBool::new(false))
            .unwrap();
        assert_eq!(pointers, full.faces.each_ref().map(|face| face.as_ptr()));
        for (actual, before) in full
            .faces
            .iter()
            .flatten()
            .zip(original.faces.iter().flatten())
        {
            assert!((actual - (before - 0.125)).abs() < 1e-6);
        }
    }

    #[test]
    fn reserved_tile_at_exact_cap_is_inserted_without_double_counting() {
        let mut batch = MapTileBatch::new(128);
        batch.reserve(128).unwrap();
        batch.consume_reservation(128).unwrap();
        assert_eq!(batch.owned_bytes, 128);
        assert_eq!(batch.reserved_bytes, 0);
        assert!(batch.reserve(1).is_err());
    }

    #[test]
    fn pending_reservations_count_toward_batch_capacity() {
        let mut batch = MapTileBatch::new(1024);
        for _ in 0..MAP_BATCH_SIZE {
            batch.reserve(1).unwrap();
        }
        assert!(batch.reserve(1).is_err());
        batch.release_reservation(1).unwrap();
        assert!(batch.reserve(1).is_ok());
    }

    fn terrain_params() -> TerrainGenerationParams {
        TerrainGenerationParams {
            seed: 42,
            amplitude: 1.0,
            frequency: 1.2,
            octaves: 8,
            gain: 0.5,
            lacunarity: 2.0,
            mountain_scale: 1.0,
            boundary_width: 0.10,
            warp_strength: 1.0,
            detail_scale: 1.0,
            surface_gravity: 9.81,
            tectonics_factor: 0.85,
            surface_age: 0.2,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 0,
            continent_size_variety: 0.0,
            geologic_time_myr: 0.0,
            mantle_flow: false,
            gullies: 0.0,
            rocky: Default::default(),
        }
    }

    fn staged_fixture(
        root: &Path,
        resolution: u32,
        components: u32,
    ) -> (ExportStage, [Vec<f32>; 6]) {
        let faces = std::array::from_fn(|face| {
            (0..resolution * resolution * components)
                .map(|index| face as f32 * 1_000.0 + index as f32 * 0.125)
                .collect::<Vec<_>>()
        });
        let stage = ExportStage::create(
            root,
            StageMetadata {
                face_resolution: resolution,
                components,
                halo: 0,
            },
        )
        .unwrap();
        for (face, values) in faces.iter().enumerate() {
            stage
                .write_tile(face as u32, 0, 0, resolution, resolution, values)
                .unwrap();
        }
        (stage, faces)
    }

    fn read_rgba(path: &Path) -> Vec<[f32; 4]> {
        let image = exr::prelude::read_first_rgba_layer_from_file(
            path,
            |size, _| vec![vec![[0.0; 4]; size.width()]; size.height()],
            |pixels, position, rgba: (f32, f32, f32, f32)| {
                pixels[position.y()][position.x()] = rgba.into()
            },
        )
        .unwrap();
        image
            .layer_data
            .channel_data
            .pixels
            .into_iter()
            .flatten()
            .collect()
    }

    fn decoded_rgba_hash(path: &Path) -> u64 {
        use std::hash::{Hash, Hasher};

        let mut hasher = std::collections::hash_map::DefaultHasher::new();
        for pixel in read_rgba(path) {
            pixel.map(f32::to_bits).hash(&mut hasher);
        }
        hasher.finish()
    }

    fn normalized_staged_fixture(
        root: &Path,
        resolution: u32,
        components: u32,
    ) -> (ExportStage, [Vec<f32>; 6]) {
        let faces = std::array::from_fn(|face| {
            (0..resolution * resolution * components)
                .map(|index| ((face as u32 * 41 + index) % 251) as f32 / 250.0)
                .collect::<Vec<_>>()
        });
        let stage = ExportStage::create(
            root,
            StageMetadata {
                face_resolution: resolution,
                components,
                halo: 0,
            },
        )
        .unwrap();
        for (face, values) in faces.iter().enumerate() {
            stage
                .write_tile(face as u32, 0, 0, resolution, resolution, values)
                .unwrap();
        }
        (stage, faces)
    }

    fn read_png(path: &Path) -> (png::ColorType, png::BitDepth, Vec<u8>) {
        let decoder =
            png::Decoder::new(std::io::BufReader::new(std::fs::File::open(path).unwrap()));
        let mut reader = decoder.read_info().unwrap();
        let color = reader.info().color_type;
        let depth = reader.info().bit_depth;
        let mut bytes = vec![0; reader.output_buffer_size().unwrap()];
        let output = reader.next_frame(&mut bytes).unwrap();
        bytes.truncate(output.buffer_size());
        (color, depth, bytes)
    }

    fn assert_staged_png_matches_monolithic(layer: QuantizedLayer) {
        let root = std::env::temp_dir().join(format!(
            "planet-gen-staged-png-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let resolution = 8;
        let (stage, faces) = normalized_staged_fixture(&root, resolution, layer.channels());
        let (monolithic, width, height) =
            cubemap_to_equirect(&faces, resolution, layer.channels() as usize);
        let path = root.join("layer.png");
        let mut checkpoints = discard_layer_materialization_checkpoint;
        let diagnostics = block_on(export_staged_equirect_png(
            "test",
            &stage,
            width,
            height,
            layer,
            &path,
            &AtomicBool::new(false),
            &mut checkpoints,
        ))
        .unwrap();
        assert_eq!(diagnostics.rows_generated, u64::from(height));
        assert!(diagnostics.cache_hits > diagnostics.region_reads);
        let (region_side, cache_regions) =
            staged_sampler_config(resolution, layer.channels()).unwrap();
        let worker_cap = std::thread::available_parallelism()
            .map_or(1, std::num::NonZeroUsize::get)
            .min(MAX_EQUIRECT_ROW_WORKERS);
        let row_config = equirect_row_materialization_config(
            width,
            height,
            layer.channels(),
            region_side,
            cache_regions,
            worker_cap,
            true,
        )
        .unwrap();
        assert!(diagnostics.peak_cached_values > 0);
        assert!(diagnostics.peak_cached_values <= row_config.aggregate_cache_values);
        assert_eq!(
            diagnostics.published_file_bytes,
            std::fs::metadata(&path).unwrap().len()
        );
        let (color, depth, actual) = read_png(&path);
        let expected: Vec<u8> = match layer.png_format() {
            PngRowFormat::Gray8 => monolithic
                .iter()
                .map(|value| (value * 255.0).round() as u8)
                .collect(),
            PngRowFormat::Gray16 => monolithic
                .iter()
                .flat_map(|value| ((value * 65535.0).round() as u16).to_be_bytes())
                .collect(),
            PngRowFormat::Rgba8 => monolithic
                .iter()
                .enumerate()
                .map(|(channel, &value)| {
                    let encoded = if channel % 4 < 3 {
                        albedo_srgb(value)
                    } else {
                        value
                    };
                    (encoded * 255.0).round() as u8
                })
                .collect(),
        };
        assert_eq!(actual, expected);
        assert_eq!(
            (color, depth),
            match layer.png_format() {
                PngRowFormat::Gray8 => (png::ColorType::Grayscale, png::BitDepth::Eight),
                PngRowFormat::Gray16 => (png::ColorType::Grayscale, png::BitDepth::Sixteen),
                PngRowFormat::Rgba8 => (png::ColorType::Rgba, png::BitDepth::Eight),
            }
        );
        assert!(!path.with_extension("png.part").exists());
        drop(stage);
        assert!(std::fs::read_dir(&root).unwrap().all(|entry| {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            !name.starts_with(".planet-gen-stage-")
                && !name.starts_with(".planet-gen-equirect-stage-")
        }));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn staged_png_cancellation_keeps_atomic_output_unpublished() {
        let root =
            std::env::temp_dir().join(format!("planet-gen-staged-cancel-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        let (stage, _) = normalized_staged_fixture(&root, 8, 1);
        let path = root.join("cancelled.png");
        let cancel = AtomicBool::new(true);
        let mut recorded = Vec::new();
        let mut checkpoints = |checkpoint: &LayerMaterializationCheckpoint| {
            recorded.push(checkpoint.clone());
            Ok(())
        };
        let failure = block_on(export_staged_equirect_png(
            "roughness",
            &stage,
            16,
            8,
            QuantizedLayer::Roughness,
            &path,
            &cancel,
            &mut checkpoints,
        ))
        .unwrap_err();
        assert_eq!(failure.message, "Cancelled");
        assert_eq!(failure.metrics.rows_generated, 0);
        assert_eq!(failure.metrics.published_file_bytes, 0);
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].layer, "roughness");
        assert_eq!(recorded[0].rows_completed, 0);
        assert_eq!(recorded[0].rows_total, 8);
        assert_eq!(recorded[0].reason.as_deref(), Some("Cancelled"));
        assert!(!path.exists());
        assert!(std::fs::read_dir(&root).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".planet-gen-equirect-stage-")
        }));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn failed_intermediate_finish_never_emits_a_completion_checkpoint() {
        let root = std::env::temp_dir().join(format!(
            "planet-gen-staged-finish-failure-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let (stage, _) = staged_fixture(&root, 8, 1);
        let cancel = AtomicBool::new(false);
        let mut recorded = Vec::new();
        let mut checkpoints = |checkpoint: &LayerMaterializationCheckpoint| {
            recorded.push(checkpoint.clone());
            Ok(())
        };
        let failure = match block_on(materialize_staged_equirect_with_worker_cap(
            "height",
            &stage,
            16,
            8,
            1,
            &root,
            &cancel,
            &mut checkpoints,
            2,
            |_| Err("flush failed".into()),
        )) {
            Ok(_) => panic!("injected finish failure unexpectedly succeeded"),
            Err(failure) => failure,
        };
        assert_eq!(failure.message, "flush failed");
        assert_eq!(failure.metrics.rows_generated, 8);
        assert_eq!(failure.metrics.intermediate_write_bytes, 16 * 8 * 4);
        assert_eq!(recorded.len(), 2);
        assert!(recorded.iter().all(|checkpoint| !checkpoint.completed));
        assert_eq!(recorded[0].reason, None);
        assert_eq!(recorded[1].reason.as_deref(), Some("flush failed"));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn parallel_materialization_matches_sequential_sampling_order() {
        let root = std::env::temp_dir().join(format!(
            "planet-gen-parallel-equirect-parity-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let resolution = 8;
        let channels = 4;
        let (stage, faces) = staged_fixture(&root, resolution, channels);
        let (expected, width, height) = cubemap_to_equirect(&faces, resolution, channels as usize);
        let mut recorded = Vec::new();
        let mut checkpoints = |checkpoint: &LayerMaterializationCheckpoint| {
            recorded.push(checkpoint.clone());
            Ok(())
        };
        let (mut intermediate, metrics) = block_on(materialize_staged_equirect_with_worker_cap(
            "normal",
            &stage,
            width,
            height,
            channels,
            &root,
            &AtomicBool::new(false),
            &mut checkpoints,
            2,
            EquirectStage::finish,
        ))
        .unwrap();
        let actual = (0..height)
            .flat_map(|y| intermediate.read_row(y).unwrap())
            .collect::<Vec<_>>();
        assert_eq!(actual, expected);
        assert_eq!(metrics.rows_generated, u64::from(height));
        assert!(metrics.peak_cached_values > 0);
        assert!(metrics.peak_cached_values <= 2 * 7 * 7 * channels as usize);
        assert_eq!(
            recorded.last().unwrap().peak_cached_bytes,
            metrics.peak_cached_bytes()
        );
        drop(intermediate);
        drop(stage);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn parallel_materialization_is_byte_exact_across_runs() {
        let root = std::env::temp_dir().join(format!(
            "planet-gen-parallel-equirect-determinism-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (stage, _) = staged_fixture(&root, 8, 1);
        let materialize = |stage: &ExportStage| {
            let mut checkpoints = discard_layer_materialization_checkpoint;
            let (mut intermediate, _) = block_on(materialize_staged_equirect_with_worker_cap(
                "height",
                stage,
                16,
                8,
                1,
                &root,
                &AtomicBool::new(false),
                &mut checkpoints,
                2,
                EquirectStage::finish,
            ))
            .unwrap();
            (0..8)
                .flat_map(|y| intermediate.read_row(y).unwrap())
                .collect::<Vec<_>>()
        };
        assert_eq!(materialize(&stage), materialize(&stage));
        drop(stage);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn parallel_materialization_resources_are_bounded_under_four_gib() {
        let config =
            equirect_row_materialization_config(16_384, 8_192, 4, 512, 8, 8, true).unwrap();
        assert_eq!(config.workers, 8);
        assert_eq!(config.queue_bound, 16);
        assert_eq!(config.aggregate_cache_values, 8 * 8 * 512 * 512 * 4);
        assert!(config.resource_bytes <= MAX_OWNED_LIVE_BYTES);
        let direct_config =
            equirect_row_materialization_config(16_384, 8_192, 4, 512, 8, 8, false).unwrap();
        assert!(direct_config.resource_bytes <= MAX_OWNED_LIVE_BYTES);
        assert!(direct_config.resource_bytes < config.resource_bytes);
        assert!(equirect_row_materialization_config(16, 8, 1, 2, 1, 0, true).is_err());
    }

    #[test]
    fn parallel_materialization_cancellation_preserves_ordered_progress_and_cleanup() {
        let root = std::env::temp_dir().join(format!(
            "planet-gen-parallel-equirect-cancel-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (stage, _) = staged_fixture(&root, 8, 1);
        let cancel = AtomicBool::new(true);
        let mut recorded = Vec::new();
        let mut checkpoints = |checkpoint: &LayerMaterializationCheckpoint| {
            recorded.push(checkpoint.clone());
            Ok(())
        };
        let failure = match block_on(materialize_staged_equirect_with_worker_cap(
            "height",
            &stage,
            16,
            8,
            1,
            &root,
            &cancel,
            &mut checkpoints,
            2,
            EquirectStage::finish,
        )) {
            Ok(_) => panic!("cancelled parallel materialization unexpectedly succeeded"),
            Err(failure) => failure,
        };
        assert_eq!(failure.message, "Cancelled");
        assert_eq!(failure.metrics.rows_generated, 0);
        assert_eq!(failure.metrics.peak_cached_values, 0);
        assert!(failure.metrics.cache_capacity_values > 0);
        assert_eq!(recorded.len(), 1);
        assert_eq!(recorded[0].rows_completed, 0);
        assert_eq!(recorded[0].peak_cached_bytes, 0);
        assert!(recorded[0].cache_capacity_bytes > 0);
        assert_eq!(recorded[0].reason.as_deref(), Some("Cancelled"));
        assert!(std::fs::read_dir(&root).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".planet-gen-equirect-stage-")
        }));
        drop(stage);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn midflight_cancellation_merges_worker_cache_peaks_before_terminal_checkpoint() {
        let root = std::env::temp_dir().join(format!(
            "planet-gen-parallel-equirect-midflight-cancel-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (stage, _) = staged_fixture(&root, 8, 1);
        let cancel = Arc::new(AtomicBool::new(false));
        let cancel_at_checkpoint = Arc::clone(&cancel);
        let mut recorded = Vec::new();
        let mut checkpoints = |checkpoint: &LayerMaterializationCheckpoint| {
            recorded.push(checkpoint.clone());
            if checkpoint.rows_completed == MATERIALIZATION_CHECKPOINT_ROW_INTERVAL {
                cancel_at_checkpoint.store(true, Ordering::Relaxed);
            }
            Ok(())
        };
        let failure = match block_on(materialize_staged_equirect_with_worker_cap(
            "height",
            &stage,
            16,
            MATERIALIZATION_CHECKPOINT_ROW_INTERVAL * 2,
            1,
            &root,
            &cancel,
            &mut checkpoints,
            2,
            EquirectStage::finish,
        )) {
            Ok(_) => panic!("mid-flight cancellation unexpectedly succeeded"),
            Err(failure) => failure,
        };
        let terminal = recorded.last().unwrap();
        assert_eq!(failure.message, "Cancelled");
        assert_eq!(
            terminal.rows_completed,
            MATERIALIZATION_CHECKPOINT_ROW_INTERVAL
        );
        assert_eq!(terminal.reason.as_deref(), Some("Cancelled"));
        assert!(failure.metrics.peak_cached_values > 0);
        assert_eq!(
            terminal.peak_cached_bytes,
            failure.metrics.peak_cached_bytes()
        );
        drop(stage);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn staged_export_failure_merges_partial_metrics_before_propagating() {
        let mut timings = ExportTimings::default();
        let mut metrics = StagedIoMetrics::default();
        record_sampler_diagnostics(
            &mut metrics,
            crate::export_staging::StagedSamplerDiagnostics {
                cache_hits: 8,
                region_reads: 2,
                rows_generated: 3,
                row_values: 48,
                peak_cached_values: 16,
                ..Default::default()
            },
        );
        metrics.output_write_bytes = 96;
        let failure = StagedExportFailure {
            message: "write failed".into(),
            metrics,
        };
        assert_eq!(
            merge_staged_export(&mut timings, Err(failure)),
            Err("write failed".into())
        );
        assert_eq!(timings.staged_io_metrics.rows_generated, 3);
        assert_eq!(timings.staged_io_metrics.output_write_bytes, 96);
        assert_eq!(timings.staged_io_metrics.cache_hits, 8);
        assert_eq!(timings.staged_io_metrics.region_reads, 2);
    }

    #[test]
    fn staged_wall_elapsed_excludes_parallel_worker_cpu_time() {
        let metrics = StagedIoMetrics {
            row_generation_wall_ms: 240_000.0,
            worker_row_generation_wall_sum_ms: 1_301_222.0,
            output_write_ms: 800.0,
            output_finish_ms: 67.0,
            intermediate_write_bytes: 1,
            ..Default::default()
        };
        assert_eq!(metrics.stage_wall_elapsed_ms(), 240_867.0);
        assert!(metrics.stage_wall_elapsed_ms() < metrics.worker_row_generation_wall_sum_ms);
    }

    #[test]
    fn staged_png_policy_preserves_masks_and_uses_documented_scalar_depths() {
        assert_eq!(QuantizedLayer::WaterMask.png_format(), PngRowFormat::Gray8);
        assert_eq!(QuantizedLayer::Roughness.png_format(), PngRowFormat::Gray16);
        assert_eq!(
            QuantizedLayer::AmbientOcclusion.png_format(),
            PngRowFormat::Gray16
        );
        assert_eq!(QuantizedLayer::Albedo.png_format(), PngRowFormat::Rgba8);
        assert_staged_png_matches_monolithic(QuantizedLayer::WaterMask);
        assert_staged_png_matches_monolithic(QuantizedLayer::Roughness);
        assert_staged_png_matches_monolithic(QuantizedLayer::Albedo);
    }

    #[test]
    fn staged_png_ledger_is_smaller_than_a_full_8k_rgba_image() {
        let staged = estimated_staged_equirect_bytes(8192, 4).unwrap();
        let full = 8192_u64 * 16_384 * 4 * std::mem::size_of::<f32>() as u64;
        assert!(staged < MAX_OWNED_LIVE_BYTES);
        assert!(staged < full);
    }

    #[test]
    fn owned_live_gate_accepts_four_gib_and_rejects_more_at_8k() {
        assert!(validate_8k_owned_live_bytes(MAX_8K_OWNED_LIVE_BYTES).is_ok());
        assert!(validate_8k_owned_live_bytes(MAX_8K_OWNED_LIVE_BYTES + 1).is_err());
    }

    #[test]
    fn sixteen_k_direct_png_path_matches_staged_pixels_and_cancels_atomically() {
        let root =
            std::env::temp_dir().join(format!("planet-gen-direct-png-{}", std::process::id()));
        std::fs::create_dir_all(&root).unwrap();
        for layer in [
            QuantizedLayer::Albedo,
            QuantizedLayer::Roughness,
            QuantizedLayer::AmbientOcclusion,
            QuantizedLayer::WaterMask,
        ] {
            let (stage, _) = normalized_staged_fixture(&root, 8, layer.channels());
            let staged = root.join("staged.png");
            let direct = root.join("direct.png");
            block_on(export_staged_equirect_png(
                "fixture",
                &stage,
                16,
                8,
                layer,
                &staged,
                &AtomicBool::new(false),
                &mut discard_layer_materialization_checkpoint,
            ))
            .unwrap();
            let metrics = block_on(export_staged_equirect_png_direct(
                "fixture",
                &stage,
                16,
                8,
                layer,
                &direct,
                &AtomicBool::new(false),
                &mut discard_layer_materialization_checkpoint,
            ))
            .unwrap();
            assert_eq!(read_png(&staged), read_png(&direct));
            assert_eq!(metrics.intermediate_write_bytes, 0);
            let cancelled = root.join("cancelled.png");
            assert!(
                block_on(export_staged_equirect_png_direct(
                    "fixture",
                    &stage,
                    16,
                    8,
                    layer,
                    &cancelled,
                    &AtomicBool::new(true),
                    &mut discard_layer_materialization_checkpoint
                ))
                .is_err()
            );
            assert!(!cancelled.exists());
            assert!(!cancelled.with_extension("png.part").exists());
        }
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn sixteen_k_exr_supports_a_full_output_scanline() {
        let path = std::env::temp_dir().join(format!(
            "planet-gen-16k-scanline-{}.exr",
            std::process::id()
        ));
        let width = 16384 * 2;
        let row: Vec<_> = (0..width)
            .flat_map(|x| {
                let height = x as f32 / (width - 1) as f32;
                let top_km = height * CLOUD_HEIGHT_SCALE_KM;
                [height, top_km, top_km, top_km]
            })
            .collect();
        let mut writer =
            AtomicScanlineExrWriter::create(&path, width, 1, &CLOUD_HEIGHT_EXR_CHANNELS).unwrap();
        writer.write_scanline(&row).unwrap();
        writer.finish().unwrap();
        let image = exr::prelude::read_first_flat_layer_from_file(&path).unwrap();
        assert_eq!(image.layer_data.size, exr::math::Vec2(width as usize, 1));
        for channel in image.layer_data.channel_data.list {
            let exr::image::FlatSamples::F32(values) = channel.sample_data else {
                panic!("expected FLOAT");
            };
            assert_eq!(values.len(), width as usize);
            assert_eq!(values[0], 0.0);
            assert_eq!(
                values[width as usize - 1],
                if channel.name.to_string() == "Y" {
                    1.0
                } else {
                    CLOUD_HEIGHT_SCALE_KM
                }
            );
        }
        let _ = std::fs::remove_file(path);
    }

    #[test]
    fn sixteen_k_export_preflight_keeps_erosion_and_row_workers_bounded() {
        let limits = wgpu::Limits::default();
        let layers = ExportLayers::default();
        assert_eq!(erosion_resolution_for_export(4096), 4096);
        assert_eq!(erosion_resolution_for_export(8192), MESO_EROSION_RESOLUTION);
        assert_eq!(
            erosion_resolution_for_export(16384),
            MESO_EROSION_RESOLUTION
        );
        let projected =
            estimated_export_preflight_bytes_with_erosion(16384, &layers, 25, &limits).unwrap();
        let terrain_bytes = 6 * 16384_u64.pow(2) * 4;
        assert_eq!(projected, terrain_bytes + MAX_OWNED_LIVE_BYTES);
        assert!(validate_export_owned_live_bytes(16384, projected).is_ok());
        assert!(validate_export_owned_live_bytes(8192, projected).is_err());
        assert!(validate_export_owned_live_bytes(16384, MAX_16K_OWNED_LIVE_BYTES).is_ok());
        assert!(validate_export_owned_live_bytes(16384, MAX_16K_OWNED_LIVE_BYTES + 1).is_err());
        let tile_size = select_tile_size(16384, 1024, &limits, 16).unwrap();
        let coordinator = TileCoordinator::try_new(16384, tile_size).unwrap();
        let last = coordinator.region(
            coordinator.tiles_per_axis - 1,
            coordinator.tiles_per_axis - 1,
        );
        assert_eq!(last.origin_x + last.crop_x + last.crop_width, 16384);
        assert_eq!(last.origin_y + last.crop_y + last.crop_height, 16384);
        assert!(coordinator.tile_fits_device_limits(&limits, 16));
    }

    #[test]
    fn sixteen_k_ratio_reconstruction_preserves_detail_and_applies_meso_delta() {
        let mut full = TectonicTerrain {
            resolution: 32,
            faces: std::array::from_fn(|_| (0..1024).map(|i| i as f32 * 0.001).collect()),
        };
        let original = full.faces.clone();
        let meso = TectonicTerrain {
            resolution: 4,
            faces: std::array::from_fn(|_| vec![0.2; 16]),
        };
        let eroded = TectonicTerrain {
            resolution: 4,
            faces: std::array::from_fn(|_| vec![0.3; 16]),
        };
        reconstruct_meso_delta_in_place(&mut full, &meso, &eroded, &AtomicBool::new(false))
            .unwrap();
        for (before, after) in original.iter().zip(&full.faces) {
            for (before, after) in before.iter().zip(after) {
                assert!((after - before - 0.1).abs() < 1.0e-6);
            }
        }
    }

    #[test]
    fn preflight_includes_aggregate_tiled_erosion_buffers_at_8k() {
        let limits = wgpu::Limits::default();
        let layers = ExportLayers {
            height: true,
            albedo: true,
            ao: true,
            normals: true,
            roughness: true,
            water_mask: true,
            clouds: true,
            emission: false,
            cloud_reconstruction: false,
            cloud_drivers: false,
        };
        let staged = estimated_export_preflight_bytes(8192, &layers).unwrap();
        let with_erosion =
            estimated_export_preflight_bytes_with_erosion(8192, &layers, 25, &limits).unwrap();
        let erosion_peak = 6 * 8192_u64.pow(2) * 4
            + 2 * 6 * 2048_u64.pow(2) * 4
            + ErosionPipeline::aggregate_tiled_bytes(2048, &limits).unwrap();
        assert_eq!(with_erosion, staged.max(erosion_peak));
        assert!(with_erosion <= MAX_8K_OWNED_LIVE_BYTES);
    }

    #[test]
    fn staged_height_and_normal_exr_match_current_full_export_and_cleanup() {
        let root = std::env::temp_dir().join(format!(
            "planet-gen-staged-exr-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let resolution = 8;
        let height_full = root.join("height-full.exr");
        let height_staged = root.join("height-staged.exr");
        let normal_full = root.join("normal-full.exr");
        let normal_staged = root.join("normal-staged.exr");
        let cancel = AtomicBool::new(false);
        let mut recorded = Vec::new();
        let mut checkpoints = |checkpoint: &LayerMaterializationCheckpoint| {
            recorded.push(checkpoint.clone());
            Ok(())
        };

        let (height_stage, height_faces) = staged_fixture(&root, resolution, 1);
        let (height, width, height_px) = cubemap_to_equirect(&height_faces, resolution, 1);
        export_equirect_exr_gray(&height, width, height_px, &height_full).unwrap();
        let height_metrics = block_on(export_staged_equirect_exr(
            "height",
            &height_stage,
            width,
            height_px,
            1,
            &height_staged,
            &cancel,
            &mut checkpoints,
        ))
        .unwrap();
        drop(height_stage);

        let (normal_stage, normal_faces) = staged_fixture(&root, resolution, 4);
        let (normal, width, height_px) = cubemap_to_equirect(&normal_faces, resolution, 4);
        export_equirect_exr_rgba(&normal, width, height_px, &normal_full).unwrap();
        let normal_metrics = block_on(export_staged_equirect_exr(
            "normal",
            &normal_stage,
            width,
            height_px,
            4,
            &normal_staged,
            &cancel,
            &mut checkpoints,
        ))
        .unwrap();
        drop(normal_stage);

        assert_eq!(read_rgba(&height_staged), read_rgba(&height_full));
        assert_eq!(read_rgba(&normal_staged), read_rgba(&normal_full));
        assert_eq!(
            decoded_rgba_hash(&height_staged),
            decoded_rgba_hash(&height_full)
        );
        assert_eq!(
            decoded_rgba_hash(&normal_staged),
            decoded_rgba_hash(&normal_full)
        );
        for metrics in [height_metrics, normal_metrics] {
            assert_eq!(metrics.intermediate_write_bytes, 0);
            assert_eq!(metrics.intermediate_write_ms, 0.0);
            assert!(metrics.output_write_bytes > 0);
            assert_eq!(
                metrics.stage_wall_elapsed_ms(),
                metrics.row_generation_wall_ms + metrics.output_finish_ms
            );
        }
        assert!(height_staged.is_file());
        assert!(normal_staged.is_file());
        assert!(!height_staged.with_extension("exr.part").exists());
        assert!(!normal_staged.with_extension("exr.part").exists());
        assert_eq!(recorded.len(), 4);
        assert!(
            recorded
                .chunks_exact(2)
                .all(|pair| !pair[0].completed && pair[1].completed)
        );
        assert!(recorded.iter().all(|checkpoint| {
            checkpoint.rows_completed == height_px
                && checkpoint.rows_total == height_px
                && checkpoint.intermediate_write_bytes == 0
        }));
        assert!(std::fs::read_dir(&root).unwrap().all(|entry| {
            let name = entry.unwrap().file_name().to_string_lossy().into_owned();
            !name.starts_with(".planet-gen-stage-")
                && !name.starts_with(".planet-gen-equirect-stage-")
        }));
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn direct_exr_cancellation_cleans_the_atomic_partial_without_an_intermediate() {
        let root = std::env::temp_dir().join(format!(
            "planet-gen-direct-exr-cancel-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let (stage, _) = staged_fixture(&root, 8, 1);
        let path = root.join("height.exr");
        let mut checkpoints = discard_layer_materialization_checkpoint;
        let failure = block_on(export_staged_equirect_exr(
            "height",
            &stage,
            16,
            8,
            1,
            &path,
            &AtomicBool::new(true),
            &mut checkpoints,
        ))
        .unwrap_err();
        assert_eq!(failure.message, "Cancelled");
        assert_eq!(failure.metrics.intermediate_write_bytes, 0);
        assert_eq!(failure.metrics.intermediate_write_ms, 0.0);
        assert!(!path.exists());
        assert!(!path.with_extension("exr.part").exists());
        assert!(std::fs::read_dir(&root).unwrap().all(|entry| {
            !entry
                .unwrap()
                .file_name()
                .to_string_lossy()
                .starts_with(".planet-gen-equirect-stage-")
        }));
        drop(stage);
        let _ = std::fs::remove_dir_all(root);
    }

    #[test]
    fn staged_equirect_ledger_is_bounded_at_8k() {
        let staged = estimated_staged_equirect_bytes(8192, 4).unwrap();
        let full = 8192_u64 * 16_384 * 4 * std::mem::size_of::<f32>() as u64;
        let layers = ExportLayers {
            height: true,
            albedo: false,
            ao: false,
            normals: true,
            roughness: false,
            water_mask: false,
            clouds: false,
            emission: false,
            cloud_reconstruction: false,
            cloud_drivers: false,
        };
        assert!(staged < MAX_OWNED_LIVE_BYTES);
        assert!(staged < full);
        assert!(estimated_staged_export_peak_bytes(8192, &layers).unwrap() < MAX_OWNED_LIVE_BYTES);
        assert!(estimated_peak_streaming_bytes(8192, 16) > MAX_OWNED_LIVE_BYTES);
    }

    /// A plate on each side of z = 0, turning about y at these speeds. Over +X
    /// they part with -1 and 1.
    fn two_plates(north: f32, south: f32) -> [PlateGpu; 2] {
        [(1.0, north), (-1.0, south)].map(|(z, speed)| PlateGpu {
            center: [0.0, 0.0, z],
            plate_type: 1.0,
            velocity: [0.0, speed, 0.0],
            _pad: 0.0,
        })
    }

    fn assert_map_parity<P: Pod>(
        gpu: &GpuContext,
        map_name: &str,
        shader_source: String,
        output_element_bytes: usize,
        make_params: impl Fn(TileRegion) -> P,
    ) {
        let resolution = 128;
        let heightmap = (0..resolution * resolution)
            .map(|index| ((index % resolution) as f32 / resolution as f32) - 0.5)
            .collect::<Vec<_>>();
        let (tx, _rx) = std::sync::mpsc::channel();
        let cancel = AtomicBool::new(false);
        let pipeline = MapPipeline::new(
            gpu,
            &shader_source,
            "map parity",
            if map_name == "ao" { 8 } else { 16 },
        );
        let pipeline = if map_name == "emission" {
            pipeline.with_plates(gpu, &two_plates(-1.0, 1.0), 42, 0.7)
        } else {
            pipeline
        };
        let full = TileCoordinator::new(resolution, resolution);
        let tiled = TileCoordinator::new(resolution, 32);
        let mut full_progress = ProgressTracker::new(&tx, full.tiles_per_face());
        let mut tiled_progress = ProgressTracker::new(&tx, tiled.tiles_per_face());
        let monolithic = generate_map_tiled(
            gpu,
            &pipeline,
            &heightmap,
            &full,
            &make_params,
            output_element_bytes,
            &mut full_progress,
            "parity",
            0,
            &cancel,
        )
        .unwrap();
        let tiled_output = generate_map_tiled(
            gpu,
            &pipeline,
            &heightmap,
            &tiled,
            make_params,
            output_element_bytes,
            &mut tiled_progress,
            "parity",
            0,
            &cancel,
        )
        .unwrap();
        let difference = monolithic
            .iter()
            .zip(&tiled_output)
            .position(|(left, right)| left != right);
        if let Some(byte) = difference {
            let start = byte / output_element_bytes * output_element_bytes;
            panic!(
                "{map_name} first differing output byte {byte}, monolithic={:?}, tiled={:?}",
                &monolithic[start..start + output_element_bytes],
                &tiled_output[start..start + output_element_bytes]
            );
        }
    }

    #[test]
    fn albedo_png_encodes_linear_reflectance_as_srgb() {
        for (linear, expected) in [
            (0.0, 0),
            (0.003_130_8, 10),
            (0.18, 118),
            (0.5, 188),
            (1.0, 255),
        ] {
            assert_eq!(quantize_unit(albedo_srgb(linear), 255).unwrap(), expected);
        }
        assert_eq!(
            quantize_unit(0.5, 255).unwrap(),
            128,
            "alpha and masks stay linear"
        );
        for invalid in [f32::NAN, f32::INFINITY, -0.1, 1.1] {
            assert!(quantize_unit(albedo_srgb(invalid), 255).is_err());
        }
    }

    #[test]
    fn earth_surface_materials_follow_climate_seed_and_terrain() {
        #[repr(C)]
        #[derive(Clone, Copy, Pod, Zeroable)]
        struct Fixture {
            resolution: u32,
            seed: u32,
            moisture: f32,
            temp: f32,
            elevation: f32,
            slope: f32,
            valley: f32,
            water: f32,
        }
        let gpu = GpuContext::new().expect("GPU init failed");
        let source = format!(
            "{}\n{}\n{}",
            include_str!("shaders/noise.wgsl"),
            include_str!("shaders/surface_material.wgsl"),
            r#"
struct Fixture {
    resolution: u32, seed: u32, moisture: f32, temp: f32,
    elevation: f32, slope: f32, valley: f32, water: f32,
}
@group(0) @binding(0) var<storage, read> heights: array<f32>;
@group(0) @binding(1) var<storage, read_write> output: array<vec4<f32>>;
@group(0) @binding(2) var<uniform> fixture: Fixture;
@compute @workgroup_size(16, 16)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= fixture.resolution || id.y >= fixture.resolution) { return; }
    let uv = vec2<f32>(id.xy) / f32(fixture.resolution - 1u);
    let lon = uv.x * 6.2831853;
    let lat = (uv.y - 0.5) * 3.14159265;
    let p = vec3<f32>(cos(lat) * cos(lon), sin(lat), cos(lat) * sin(lon));
    var color = surface_land_albedo(p, fixture.seed, fixture.temp, fixture.moisture,
        fixture.temp, fixture.elevation, fixture.slope, fixture.valley, fixture.water, vec2<f32>(0.0));
    if (fixture.elevation < 0.0) {
        color = surface_ocean_albedo(p, fixture.seed, -fixture.elevation, fixture.temp);
    }
    output[id.y * fixture.resolution + id.x] = vec4<f32>(color, 1.0);
}
"#,
        );
        let pipeline = MapPipeline::new(&gpu, &source, "surface material contracts", 16);
        let coordinator = TileCoordinator::new(128, 128);
        let (tx, _rx) = std::sync::mpsc::channel();
        let cancel = AtomicBool::new(false);
        let render = |fixture: Fixture| {
            let mut progress = ProgressTracker::new(&tx, 1);
            let bytes = generate_map_tiled(
                &gpu,
                &pipeline,
                &vec![0.0; 128 * 128],
                &coordinator,
                |_| fixture,
                16,
                &mut progress,
                "surface",
                0,
                &cancel,
            )
            .unwrap();
            bytes
                .chunks_exact(16)
                .map(bytemuck::pod_read_unaligned::<[f32; 4]>)
                .collect::<Vec<_>>()
        };
        let dry = Fixture {
            resolution: 128,
            seed: 42,
            moisture: 8.0,
            temp: 28.0,
            elevation: 0.08,
            slope: 0.1,
            valley: 0.0,
            water: 0.7,
        };
        let sand = render(dry);
        assert_eq!(sand, render(dry), "material seed must reproduce exactly");
        let other = render(Fixture { seed: 73, ..dry });
        assert_ne!(
            sand, other,
            "planet seed must change geology at fixed terrain/climate"
        );
        let forest = render(Fixture {
            moisture: 200.0,
            ..dry
        });
        let mean = |pixels: &[[f32; 4]], channel: usize| {
            pixels.iter().map(|p| p[channel]).sum::<f32>() / pixels.len() as f32
        };
        assert!(
            mean(&sand, 0) > mean(&forest, 0) * 3.0,
            "forest must be darker than dry ground"
        );
        assert!(
            mean(&forest, 1) > mean(&forest, 0) * 1.4,
            "wet warm ground must support green canopy"
        );
        let pale = sand
            .iter()
            .filter(|p| p[0] > 0.50 && p[2] / p[0] > 0.52)
            .count();
        let red = sand.iter().filter(|p| p[0] / p[1] > 1.65).count();
        let beige = sand
            .iter()
            .filter(|p| p[0] / p[1] > 1.15 && p[0] / p[1] < 1.5)
            .count();
        assert!(
            pale > 100 && red > 100 && beige > 100,
            "need coherent pale, red and beige ground: {pale}/{red}/{beige}"
        );
        for pixels in [&sand, &other, &forest] {
            assert!(
                pixels
                    .iter()
                    .flatten()
                    .all(|v| v.is_finite() && (0.0..=1.0).contains(v))
            );
            for row in pixels.chunks_exact(128) {
                for (first, last) in row[0].iter().zip(&row[127]).take(3) {
                    assert!(
                        (first - last).abs() < 0.002,
                        "longitude seam in material field"
                    );
                }
            }
        }
        let wet_valley = render(Fixture {
            moisture: 200.0,
            elevation: 0.02,
            valley: 1.0,
            ..dry
        });
        let wet_flat = render(Fixture {
            moisture: 200.0,
            elevation: 0.02,
            ..dry
        });
        assert_ne!(
            wet_valley, wet_flat,
            "wet lowland incisions need drainage coloring"
        );
        assert_eq!(
            sand,
            render(Fixture { valley: 1.0, ..dry }),
            "dry basins must not acquire rivers"
        );
        let highland = Fixture {
            elevation: 0.7,
            moisture: 200.0,
            ..dry
        };
        assert_eq!(
            render(highland),
            render(Fixture {
                valley: 1.0,
                ..highland
            }),
            "river proxy must not paint mountains as water"
        );
        let deep = render(Fixture {
            elevation: -0.4,
            ..dry
        });
        assert_eq!(
            deep,
            render(Fixture {
                elevation: -0.8,
                ..dry
            }),
            "deep seabed relief must not show through opaque water"
        );
        assert_ne!(
            deep,
            render(Fixture {
                elevation: -0.005,
                ..dry
            })
        );
        println!("surface palette pixels: pale={pale} red={red} beige={beige}");
    }

    #[test]
    fn tile_local_gpu_maps_match_monolithic_output() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let resolution = 128;
        let coordinator = TileCoordinator::new(resolution, 32);
        assert_eq!(
            coordinator.stencil_radius,
            max_map_stencil_radius(resolution)
        );
        assert_ne!(
            coordinator.region(1, 0).width,
            coordinator.region(1, 0).height
        );
        assert_ne!(
            coordinator.region(0, 1).width,
            coordinator.region(0, 1).height
        );
        assert_ne!(
            coordinator.region(3, 1).width,
            coordinator.region(3, 1).height
        );
        assert_ne!(
            coordinator.region(1, 3).width,
            coordinator.region(1, 3).height
        );
        let shader = |map: &str| {
            format!(
                "{}\n{}\n{}\n{}\n{}\n{}\n{}",
                include_str!("shaders/cube_sphere.wgsl"),
                include_str!("shaders/noise.wgsl"),
                include_str!("shaders/climate.wgsl"),
                include_str!("shaders/surface_material.wgsl"),
                concat!(
                    include_str!("shaders/rocky.wgsl"),
                    "\n",
                    include_str!("shaders/giant.wgsl")
                ),
                if map.contains("sample_river(") {
                    concat!(
                        include_str!("shaders/water_edges.wgsl"),
                        "\n",
                        include_str!("shaders/river_map.wgsl")
                    )
                } else {
                    ""
                },
                map,
            )
        };

        let ice = IceMapClimate {
            base_temp_c: -25.0,
            ocean_level: 0.0,
            ocean_fraction: 0.7,
            axial_tilt_rad: 0.2,
            season: 0.5,
            seed: 42,
            face: 0,
            surface_pressure_bar: 1.0,
        };
        assert_map_parity(
            &gpu,
            "ice height",
            shader(include_str!("shaders/ice_height_map.wgsl")),
            4,
            |region| NormalMapParams {
                resolution: region.width,
                height_scale: 0.0,
                tile_offset_x: region.origin_x,
                tile_offset_y: region.origin_y,
                full_resolution: resolution,
                local_height: region.height,
                _pad1: 0,
                _pad2: 0,
                ice,
            },
        );

        assert_map_parity(
            &gpu,
            "normal",
            shader(include_str!("shaders/normal_map.wgsl")),
            16,
            |region| NormalMapParams {
                resolution: region.width,
                height_scale: 50.0,
                tile_offset_x: region.origin_x,
                tile_offset_y: region.origin_y,
                full_resolution: resolution,
                local_height: region.height,
                _pad1: 0,
                _pad2: 0,
                ice,
            },
        );
        assert_map_parity(
            &gpu,
            "roughness",
            shader(include_str!("shaders/roughness_map.wgsl")),
            4,
            |region| RoughnessMapParams {
                face: 0,
                resolution: region.width,
                seed: 42,
                base_temp_c: 15.0,
                ocean_level: 0.0,
                ocean_fraction: 0.7,
                tile_offset_x: region.origin_x,
                tile_offset_y: region.origin_y,
                full_resolution: resolution,
                local_height: region.height,
                axial_tilt_rad: 0.2,
                season: 0.5,
                regolith: 0.0,
                airless: 0.0,
                water_ice: 0.0,
                surface_pressure_bar: 1.0,
            },
        );
        assert_map_parity(
            &gpu,
            "albedo",
            shader(include_str!("shaders/albedo_map.wgsl")),
            16,
            |region| AlbedoMapParams {
                face: 0,
                resolution: region.width,
                seed: 42,
                base_temp_c: 15.0,
                ocean_level: 0.0,
                ocean_fraction: 0.7,
                axial_tilt_rad: 0.4,
                season: 0.5,
                tile_offset_x: region.origin_x,
                tile_offset_y: region.origin_y,
                full_resolution: resolution,
                local_height: region.height,
                rocky: RockyUniforms::default(),
                radius_km: 0.0,
                giant: GiantUniforms::default(),
                surface_pressure_bar: 1.0,
                rotation_rate: 1.0,
                storm_size: 1.0,
            },
        );
        // Rocky material is a function of position: tiles match the whole face.
        let moon = RockyUniforms {
            gravity: 1.62,
            crater_age_gyr: 4.4,
            mare_flooding: 0.3,
            stagnant_lid: 1.0,
            airless: 1.0,
            insolation: 1.0,
            regolith: 1.0,
            ..Default::default()
        };
        assert_map_parity(
            &gpu,
            "rocky albedo",
            shader(include_str!("shaders/albedo_map.wgsl")),
            16,
            |region| AlbedoMapParams {
                face: 2,
                resolution: region.width,
                seed: 7,
                base_temp_c: -18.0,
                ocean_level: -4.0,
                ocean_fraction: 0.0,
                axial_tilt_rad: 0.03,
                season: 0.5,
                tile_offset_x: region.origin_x,
                tile_offset_y: region.origin_y,
                full_resolution: resolution,
                local_height: region.height,
                rocky: moon,
                radius_km: 1737.0,
                giant: GiantUniforms::default(),
                surface_pressure_bar: 1.0,
                rotation_rate: 1.0,
                storm_size: 1.0,
            },
        );
        // Rocky frost and matte regolith follow position as well.
        assert_map_parity(
            &gpu,
            "rocky roughness",
            shader(include_str!("shaders/roughness_map.wgsl")),
            4,
            |region| RoughnessMapParams {
                face: 2,
                resolution: region.width,
                seed: 7,
                base_temp_c: -60.0,
                ocean_level: -4.0,
                ocean_fraction: 0.0,
                tile_offset_x: region.origin_x,
                tile_offset_y: region.origin_y,
                full_resolution: resolution,
                local_height: region.height,
                axial_tilt_rad: 0.44,
                season: 0.25,
                regolith: 1.0,
                airless: 0.0,
                water_ice: 0.1,
                surface_pressure_bar: 1.0,
            },
        );
        assert_map_parity(
            &gpu,
            "emission",
            shader(concat!(
                include_str!("shaders/plate_motion.wgsl"),
                "\n",
                include_str!("shaders/emission_map.wgsl")
            )),
            16,
            |region| EmissionMapParams {
                face: 0,
                resolution: region.width,
                seed: 42,
                base_temp_c: 15.0,
                ocean_level: 0.0,
                night_lights: 0.5,
                axial_tilt_rad: 0.4,
                tile_offset_x: region.origin_x,
                tile_offset_y: region.origin_y,
                full_resolution: resolution,
                local_height: region.height,
                lava_glow: 1.0,
                star_direction: [1.0, 0.0, 0.0],
                insolation: 3500.0,
                regolith: 1.0,
                solid: 1.0,
                surface_pressure_bar: 1.0,
                _pad: 0.0,
            },
        );
    }

    /// The +X face of the emission map over flat land at 0.1.
    fn emission_face(
        gpu: &GpuContext,
        plates: &[PlateGpu],
        resolution: u32,
        lava_glow: f32,
        star: f32,
        insolation: f32,
    ) -> Vec<[f32; 4]> {
        let coordinator = TileCoordinator::new(resolution, resolution);
        let pipeline = MapPipeline::new(
            gpu,
            &[
                include_str!("shaders/cube_sphere.wgsl"),
                include_str!("shaders/noise.wgsl"),
                include_str!("shaders/climate.wgsl"),
                include_str!("shaders/rocky.wgsl"),
                include_str!("shaders/plate_motion.wgsl"),
                include_str!("shaders/emission_map.wgsl"),
            ]
            .join("\n"),
            "emission map",
            16,
        )
        .with_plates(gpu, plates, 42, 0.0);
        let (tx, _rx) = std::sync::mpsc::channel();
        let bytes = generate_map_tiled(
            gpu,
            &pipeline,
            &vec![0.1; (resolution * resolution) as usize],
            &coordinator,
            |region| EmissionMapParams {
                face: 0,
                resolution: region.width,
                seed: 42,
                base_temp_c: 1700.0,
                ocean_level: -1.0,
                night_lights: 0.0,
                axial_tilt_rad: 0.0,
                tile_offset_x: region.origin_x,
                tile_offset_y: region.origin_y,
                full_resolution: resolution,
                local_height: region.height,
                lava_glow,
                star_direction: [star, 0.0, 0.0],
                insolation,
                regolith: 1.0,
                solid: 1.0,
                surface_pressure_bar: 1.0,
                _pad: 0.0,
            },
            16,
            &mut ProgressTracker::new(&tx, coordinator.tiles_per_face()),
            "emission",
            0,
            &AtomicBool::new(false),
        )
        .expect("emission map");
        bytemuck::cast_slice(&bytes).to_vec()
    }

    #[test]
    fn exported_magma_glows_below_the_star() {
        let gpu = GpuContext::new().expect("GPU init failed");
        // Mean colour of the +X face with the star over +X or behind it.
        let glow = |star: f32, insolation: f32| {
            let texels = emission_face(&gpu, &[], 64, 0.0, star, insolation);
            let mean = |channel: usize| {
                texels.iter().map(|texel| texel[channel]).sum::<f32>() / texels.len() as f32
            };
            [mean(0), mean(2)]
        };
        let [day_red, day_blue] = glow(1.0, 3500.0);
        let [night_red, _] = glow(-1.0, 3500.0);
        assert!(
            day_red > 0.5 && day_red > 3.0 * day_blue,
            "{day_red} {day_blue}"
        );
        assert!(night_red > 0.0 && night_red < 0.2 * day_red, "{night_red}");
        assert_eq!(glow(1.0, 7.0), [0.0; 2], "Mercury does not glow");
    }

    #[test]
    fn lava_follows_the_boundary_of_parting_plates() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let resolution = 256;
        // Distance from the boundary at z = 0 of every glowing texel.
        let lit = |plates: &[PlateGpu], lava_glow: f32| -> Vec<f32> {
            emission_face(&gpu, plates, resolution, lava_glow, 1.0, 1.0)
                .iter()
                .zip(0_u32..)
                .filter(|(texel, _)| texel[0] > 0.02)
                .map(|(_, index)| {
                    let coordinate = |value: u32| (value as f32 + 0.5) / resolution as f32;
                    crate::cube_sphere::cube_to_sphere(
                        0,
                        coordinate(index % resolution),
                        coordinate(index / resolution),
                    )[2]
                    .abs()
                })
                .collect()
        };
        let rift = lit(&two_plates(-1.0, 1.0), 1.0);
        let farthest = rift.iter().copied().fold(0.0, f32::max);
        assert!(!rift.is_empty(), "no lava at the rift");
        assert!(farthest < 0.2, "lava {farthest} away from the boundary");
        assert!(
            lit(&two_plates(1.0, 1.0), 1.0).is_empty(),
            "plates that move together have no volcanoes"
        );
        assert!(lit(&two_plates(-1.0, 1.0), 0.0).is_empty());
    }

    #[test]
    fn test_tile_coordinator() {
        let coord = TileCoordinator::new(8192, 512);
        assert_eq!(coord.tiles_per_axis, 16);
        assert_eq!(coord.tiles_per_face(), 256);
        assert_eq!(coord.total_tiles(), 1536);
    }

    #[test]
    fn test_tile_coordinator_4k() {
        let coord = TileCoordinator::new(4096, 512);
        assert_eq!(coord.tiles_per_axis, 8);
        assert_eq!(coord.tiles_per_face(), 64);
        assert_eq!(coord.total_tiles(), 384);
    }

    #[test]
    fn tiled_terrain_uses_preview_generation_params() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let pipeline = TerrainComputePipeline::new(&gpu);

        let plates = crate::plates::generate_plates(&PlateGenParams {
            seed: 42,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 0.85,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 0,
            continent_size_variety: 0.0,
        });

        let terrain_params = TerrainGenerationParams {
            amplitude: 0.8,
            frequency: 1.4,
            octaves: 10,
            gain: 0.6,
            lacunarity: 2.1,
            mountain_scale: 1.3,
            boundary_width: 0.08,
            warp_strength: 0.7,
            detail_scale: 0.9,
            surface_gravity: 7.2,
            tectonics_factor: 0.4,
            surface_age: 0.6,
            continental_scale: 1.2,
            ..terrain_params()
        };

        let direct = pipeline.generate(
            &gpu,
            &plates,
            64,
            terrain_params.seed,
            terrain_params.amplitude,
            terrain_params.frequency,
            terrain_params.octaves,
            terrain_params.gain,
            terrain_params.lacunarity,
            terrain_params.mountain_scale,
            terrain_params.boundary_width,
            terrain_params.warp_strength,
            terrain_params.detail_scale,
            terrain_params.surface_gravity,
            terrain_params.tectonics_factor,
            terrain_params.surface_age,
            terrain_params.continental_scale,
        );

        // Generate tiled at 64x64 (2x2 tiles of 32)
        let plates_buffer = pipeline.create_plates_buffer(&gpu, &plates);
        let coord = TileCoordinator::new(64, 32);
        let (tx, _rx) = std::sync::mpsc::channel();
        let cancel = AtomicBool::new(false);
        let mut progress = ProgressTracker::new(&tx, coord.total_tiles());

        let tiled = block_on(generate_terrain_tiled(
            &gpu,
            &pipeline,
            &plates_buffer,
            &coord,
            plates.len() as u32,
            &terrain_params,
            &mut progress,
            &cancel,
        ))
        .unwrap();

        // Compare all faces
        for face in 0..6 {
            assert_eq!(direct.faces[face].len(), tiled.faces[face].len());
            for (i, (d, t)) in direct.faces[face]
                .iter()
                .zip(tiled.faces[face].iter())
                .enumerate()
            {
                assert!(
                    (d - t).abs() < 1e-5,
                    "face {face} pixel {i}: direct={d} tiled={t}"
                );
            }
        }
    }

    #[test]
    fn test_export_small_resolution() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let tmp_dir = std::env::temp_dir().join("planet_gen_test_export");
        let _ = std::fs::remove_dir_all(&tmp_dir);

        let params = PlanetParams::default();
        let derived = DerivedProperties::from_params(&params);
        let config = ExportConfig {
            face_resolution: 64,
            tile_size: 32,
            output_dir: tmp_dir.clone(),
            planet_name: "test_planet".into(),
            erosion_iterations: 2,
            river_valleys: 0.0,
            glaciers: 0.0,
            // clouds.exr is opt-in; turn it on to check its channels.
            layers: ExportLayers {
                cloud_reconstruction: true,
                ..ExportLayers::default()
            },
            weather: WeatherSnapshot {
                wind_scale: 0.0,
                ..WeatherSnapshot::default()
            },
            night_lights: 0.5,
            albedo_ao: None,
            cloud_thin_lift: 0.0,
            cloud_synthesis: 0.0,
            storm_intensity: crate::cloud_synthesis::DEFAULT_STORM_INTENSITY,
            lava_glow: 0.0,
            star_direction: [0.0, 0.0, 1.0],
        };

        let (tx, rx) = std::sync::mpsc::channel();
        let cancel = AtomicBool::new(false);

        let result = run_export(
            &gpu,
            &config,
            &params,
            &derived,
            1.0, // continental_scale
            0.0, // water_loss
            terrain_params(),
            &tx,
            &cancel,
        );

        assert!(result.is_ok(), "Export failed: {:?}", result.err());

        let planet_dir = tmp_dir.join("test_planet");
        // Equirectangular EXR output files
        assert!(planet_dir.join("height.exr").exists());
        assert!(planet_dir.join("albedo.png").exists());
        assert!(planet_dir.join("normal.exr").exists());
        assert!(planet_dir.join("roughness.png").exists());
        assert!(planet_dir.join("water_mask.png").exists());
        assert!(planet_dir.join("ao.png").exists());
        let clouds = planet_dir.join("clouds.exr");
        assert!(clouds.exists());
        assert!(planet_dir.join("cloud_density.exr").exists());
        assert!(planet_dir.join("cloud_height.exr").exists());
        assert!(!planet_dir.join("clouds.png").exists());
        let image = exr::prelude::read_first_flat_layer_from_file(&clouds).unwrap();
        let channels = image.layer_data.channel_data.list;
        assert_eq!(channels.len(), CLOUD_EXR_CHANNELS.len());
        let channel = |name: &str| {
            channels
                .iter()
                .find(|channel| channel.name.to_string() == name)
                .unwrap()
        };
        let values = |name: &str| match &channel(name).sample_data {
            exr::image::FlatSamples::F32(values) => values,
            _ => panic!("{name} must be FLOAT"),
        };
        assert!(values("Y").iter().any(|value| *value > 0.0));
        for name in ["coverage", "character", "cirrus"] {
            assert!(
                values(name).iter().all(|value| (0.0..=1.0).contains(value)),
                "{name} outside [0,1]"
            );
        }
        for name in ["base_km", "thickness_km"] {
            assert!(
                values(name)
                    .iter()
                    .all(|value| *value >= 0.0 && value.is_finite()),
                "{name} invalid"
            );
        }

        // Check last progress was Complete
        let mut last = None;
        while let Ok(p) = rx.try_recv() {
            last = Some(p);
        }
        assert!(matches!(last, Some(ExportProgress::Complete)));

        // Cleanup
        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    fn test_cancel_stops_export() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let tmp_dir = std::env::temp_dir().join("planet_gen_test_cancel");
        let _ = std::fs::remove_dir_all(&tmp_dir);

        let params = PlanetParams::default();
        let derived = DerivedProperties::from_params(&params);
        let config = ExportConfig {
            face_resolution: 64,
            tile_size: 32,
            output_dir: tmp_dir.clone(),
            planet_name: "cancel_test".into(),
            erosion_iterations: 2,
            river_valleys: 0.0,
            glaciers: 0.0,
            layers: ExportLayers::default(),
            weather: WeatherSnapshot::default(),
            night_lights: 0.5,
            albedo_ao: None,
            cloud_thin_lift: 0.0,
            cloud_synthesis: 0.0,
            storm_intensity: crate::cloud_synthesis::DEFAULT_STORM_INTENSITY,
            lava_glow: 0.0,
            star_direction: [0.0, 0.0, 1.0],
        };

        let (tx, _rx) = std::sync::mpsc::channel();
        let cancel = AtomicBool::new(true); // Pre-cancelled

        let result = run_export(
            &gpu,
            &config,
            &params,
            &derived,
            1.0,
            0.0,
            terrain_params(),
            &tx,
            &cancel,
        );

        assert!(result.is_err());
        assert_eq!(result.unwrap_err(), "Cancelled");

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }

    #[test]
    #[ignore] // Run manually: cargo test perf_benchmark -- --ignored --nocapture
    fn perf_benchmark_2k() {
        use std::time::Instant;

        let gpu = GpuContext::new().expect("GPU init failed");
        let tmp_dir = std::env::temp_dir().join("planet_gen_bench");
        let _ = std::fs::remove_dir_all(&tmp_dir);

        let params = PlanetParams::default();
        let derived = DerivedProperties::from_params(&params);
        let config = ExportConfig {
            face_resolution: 2048,
            tile_size: TILE_SIZE,
            output_dir: tmp_dir.clone(),
            planet_name: "benchmark".into(),
            erosion_iterations: 10,
            river_valleys: 0.0,
            glaciers: 0.0,
            layers: ExportLayers::default(),
            weather: WeatherSnapshot::default(),
            night_lights: 0.5,
            albedo_ao: None,
            cloud_thin_lift: 0.0,
            cloud_synthesis: 0.0,
            storm_intensity: crate::cloud_synthesis::DEFAULT_STORM_INTENSITY,
            lava_glow: 0.0,
            star_direction: [0.0, 0.0, 1.0],
        };
        assert_eq!(config.tile_size, TILE_SIZE);

        let (tx, _rx) = std::sync::mpsc::channel();
        let cancel = AtomicBool::new(false);
        let mut timings = ExportTimings::default();

        let start = Instant::now();
        let result = run_export_with_timings(
            &gpu,
            &config,
            &params,
            &derived,
            1.0,
            0.0,
            terrain_params(),
            &tx,
            &cancel,
            &mut timings,
        );
        let elapsed = start.elapsed();

        assert!(
            result.is_ok(),
            "Benchmark export failed: {:?}",
            result.err()
        );
        assert!(timings.terrain_tiles_wall_ms.is_finite());
        assert!(timings.map_dispatch_readback_wall_ms.is_finite());
        assert!(timings.export_weather_wall_ms.is_finite());
        assert!(timings.cloud_tile_dispatch_readback_wall_ms.is_finite());
        assert!(timings.staged_equirect_materialization_wall_ms.is_finite());
        assert!(timings.writer_output_wall_ms.is_finite());
        assert!(timings.writer_finish_wall_ms.is_finite());
        assert!(timings.total_wall_ms.is_finite());
        println!("2K export completed in {:.2}s", elapsed.as_secs_f64());
        println!("GPU: {}", gpu.adapter_name());
        let phase = |completed: bool, milliseconds: f64| {
            if completed {
                format!(
                    "{milliseconds:.2}ms ({:.1}%)",
                    milliseconds / elapsed.as_secs_f64() / 10.0
                )
            } else {
                "NOT_RUN".into()
            }
        };
        println!(
            "2K ExportTimings wall-clock phases: terrain_tiles={}, map_dispatch_readback={}, export_weather={}, cloud_tile_dispatch_readback={}, staged_equirect_materialization={}, writer_output={}, writer_finish={}, total={}",
            phase(true, timings.terrain_tiles_wall_ms),
            phase(
                timings.map_batch_metrics.reached,
                timings.map_dispatch_readback_wall_ms
            ),
            phase(config.layers.clouds, timings.export_weather_wall_ms),
            phase(
                config.layers.clouds,
                timings.cloud_tile_dispatch_readback_wall_ms
            ),
            phase(
                timings.staged_io_completed,
                timings.staged_equirect_materialization_wall_ms
            ),
            phase(timings.staged_io_completed, timings.writer_output_wall_ms),
            phase(timings.staged_io_completed, timings.writer_finish_wall_ms),
            phase(true, timings.total_wall_ms),
        );
        println!(
            "2K ExportTimings worker wall sum (not CPU time; overlaps equirect wall-clock)={}",
            phase(
                timings.staged_io_completed,
                timings.staged_io_metrics.worker_row_generation_wall_sum_ms
            ),
        );
        println!(
            "2K ExportTimings inclusive phases: generation={}, erosion={}, export={}",
            phase(
                timings.generation_completed,
                timings.generation_inclusive_ms
            ),
            phase(timings.erosion_completed, timings.erosion_inclusive_ms),
            phase(timings.export_completed, timings.export_inclusive_ms),
        );

        // At 2K, should complete well under 30s even on modest hardware
        assert!(
            elapsed.as_secs() < 60,
            "2K export took too long: {:.1}s (target: <60s)",
            elapsed.as_secs_f64()
        );

        let _ = std::fs::remove_dir_all(&tmp_dir);
    }
}
