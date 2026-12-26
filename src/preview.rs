use crate::air_layers::{AirLayer, LAYERS};
use crate::atmosphere::{Atmosphere, Table, Tables};
use crate::aurora::AuroraUniforms;
use crate::cloud_synthesis::CloudSynthesisGpu;
use crate::gpu::{GpuContext, PassTimer};
use crate::pipeline_build::PipelineBuild;
use crate::plates::PlateGpu;
use crate::rivers::RiverMap;
use crate::terrain_compute::TectonicTerrain;
use bytemuck::{Pod, Zeroable};
use std::{
    cell::{Cell, RefCell},
    collections::HashMap,
    sync::Arc,
};
use wgpu::util::DeviceExt;

pub const DEFAULT_PREVIEW_SIZE: u32 = 768;

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable, PartialEq)]
pub struct PreviewUniforms {
    pub rotation: [[f32; 4]; 4],
    pub light_dir: [f32; 3],
    pub ocean_level: f32,
    // Planet properties
    pub base_temp_c: f32,
    pub ocean_fraction: f32,
    pub axial_tilt_rad: f32,
    pub view_mode: u32,
    pub season: f32,             // 0=winter, 0.5=equinox, 1=summer
    pub atmosphere_density: f32, // 0.0 = none, 1.0 = Earth-like (reserved for future)
    pub atmosphere_height: f32,  // shell cutoff in planet radii (12 Rayleigh scale heights)
    pub height_scale: f32,       // normal map height exaggeration (1.0 = subtle, 10.0 = dramatic)
    pub zoom: f32,               // viewport zoom (1.0 = default, >1 = zoomed in)
    pub pan_x: f32,              // viewport pan in NDC units
    pub pan_y: f32,
    pub cloud_coverage: f32, // 0.0 = clear, 1.0 = overcast
    pub cloud_seed: u32,     // noise seed for cloud pattern
    pub night_lights: f32,   // 0.0 = pristine, 1.0 = heavily urbanized
    pub star_radius: f32,    // half the apparent size of the star, radians
    pub city_light_hue: f32, // 0.0 = warm amber, 0.5 = white, 1.0 = cool blue
    pub show_ao: f32,        // 1.0 = AO enabled, 0.0 = disabled
    // Layer toggles (1.0 = enabled, 0.0 = disabled)
    pub show_water: f32,
    pub show_ice: f32,
    pub show_biomes: f32,
    pub show_clouds: f32,
    pub show_atmosphere_layer: f32,
    pub show_cities: f32,
    pub cloud_opacity: f32,
    // Historical field name: selects persistent GPU wind/continentality textures;
    // zero keeps the analytical fallback for deterministic no-wind cases.
    pub cloud_advection: f32,
    pub rotation_rate: f32, // relative to Earth (1.0 = 24h day)
    pub atm_pressure: f32,  // atmospheric pressure in bar (1.0 = Earth)
    pub cloud_detail: f32,  // sub-texel cloud structure (0 = solver field only)
    pub lava_glow: f32,     // tectonic emission intensity (0.0-1.0)
    pub ring_inner: f32,    // ring system inner radius (planet radii, 0 = no rings)
    pub ring_outer: f32,    // ring system outer radius
    pub storm_size: f32,    // Storms > Storm size, for the vortices of giants (1 = natural)
    pub ring_opacity: f32,  // ring optical depth relative to Saturn's (0-2)
    pub planet_radius_km: f32,
    pub show_cloud_shadows: f32,
    pub surface_seed: u32,
    pub cloud_thin_lift: f32, // raises thin cloud optical depth (0 = solver field)
    pub rocky: RockyUniforms,
    pub giant: GiantUniforms,
    /// Global haze opacity [0, 1]: 1 hides the ground (Venus, Titan).
    pub haze: f32,
    /// Haze colour: 0 sulphuric acid (cream), 1 organic smog (orange).
    pub haze_tint: f32,
    /// Ozone column relative to Earth's: only air with free oxygen has one.
    pub ozone: f32,
    /// Light that the gas mix scatters per bar, relative to Earth's air.
    pub rayleigh: f32,
    /// Volume share of methane, which absorbs red light.
    pub methane: f32,
    pub aurora: AuroraUniforms,
    /// Pixels that the cloud columns reach beyond each edge of the view. The
    /// renderer sets it.
    pub cloud_column_margin: f32,
    /// From the planet's centre in its radii; 0 looks from far away, along
    /// parallel rays.
    pub camera_distance: f32,
    /// Colour of the starlight, times the exposure of the picture.
    pub star_red: f32,
    pub star_green: f32,
    pub star_blue: f32,
    /// Angle by which the air bends a ray that grazes the ground.
    pub air_refraction: f32,
    /// Light that the lens scatters around the star, 0 = none.
    pub star_glare: f32,
    pub high_layers: [AirLayer; LAYERS],
}

/// Giant-planet cloud deck (giant.wgsl) for the preview and texture
/// export; a zero envelope renders the solid surface only. Flattened into
/// the WGSL uniform struct as `giant_*` fields.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct GiantUniforms {
    /// Gas envelope [0, 1]: 1 hides the surface under the cloud deck.
    pub envelope: f32,
    /// Ice giant [0, 1]: shallow jets, retrograde equator, methane colour.
    pub ice: f32,
    /// Effective temperature in K: picks the visible cloud deck.
    pub temperature_k: f32,
    /// Belt-zone pairs per hemisphere from the Rhines scale.
    pub bands: f32,
    /// Upper-tropospheric haze [0, 1] that mutes the bands (Saturn ~1).
    pub haze: f32,
    /// Vortex activity: 0 none, 1 the natural number, up to 2 for the most.
    pub storms: f32,
    /// How hard the vortices swirl and stand out: 0 not at all, 1 natural
    /// (the default Intensity), about 1.4 at the most.
    pub storm_strength: f32,
}

/// Jupiter's rotation (9.925 h) and radius (69,911 km), the band-count
/// reference.
const JUPITER_ROTATION_H: f32 = 9.925;
const JUPITER_RADIUS_KM: f32 = 69_911.0;
const JUPITER_BANDS: f32 = 5.5;

/// How many of its natural vortices a giant shows: all at the default Storm
/// count of 2, twice as many at the most.
fn giant_storm_share(storm_count: u32) -> f32 {
    let natural = 2.0;
    let count = storm_count as f32;
    let most = crate::cloud_synthesis::MAX_TROPICAL_CYCLONES as f32;
    if count <= natural {
        count / natural
    } else {
        (1.0 + (count - natural) / (most - natural)).min(2.0)
    }
}

impl GiantUniforms {
    /// Band count from the Rhines scale L = π (2U/β)^½, β = 2Ω cos φ / R:
    /// bands ∝ √(ΩR/U). Colder giants dissipate less and carry faster
    /// winds, U ∝ T_eff^-1.5 (Jupiter 1, Saturn ~1.5, Uranus and Neptune 3,
    /// as observed), so they have fewer, broader bands. Shallow ice-giant
    /// jets turn the equator retrograde (Zeng et al. 2025).
    pub fn from_derived(
        derived: &crate::planet::DerivedProperties,
        rotation_period_h: f32,
        storm_count: u32,
        storm_intensity: f32,
    ) -> Self {
        if derived.envelope <= 0.0 {
            return Self::default();
        }
        let spin = JUPITER_ROTATION_H / rotation_period_h.max(0.1);
        let size = derived.radius_km / JUPITER_RADIUS_KM;
        let wind = (derived.giant_temperature_k / 124.0)
            .powf(-1.5)
            .clamp(0.5, 3.0);
        let bands = (JUPITER_BANDS * (spin * size / wind).sqrt()).clamp(0.8, 14.0);
        // Haze scale height relative to Jupiter's 23 km mutes the bands:
        // Saturn's is twice Jupiter's.
        let haze = ((derived.rayleigh_scale_height_km() / 23.0 - 1.0) / 1.2).clamp(0.0, 1.0);
        Self {
            envelope: derived.envelope,
            ice: derived.ice_giant,
            temperature_k: derived.giant_temperature_k,
            bands,
            haze,
            storms: giant_storm_share(storm_count),
            storm_strength: storm_intensity.clamp(0.0, 1.0)
                / crate::cloud_synthesis::DEFAULT_STORM_INTENSITY,
        }
    }
}

/// Rocky-world surface terms (rocky.wgsl) for the preview and texture
/// export; all zero renders the climate surface only. Flattened into the
/// WGSL uniform struct as `rocky_*` fields.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, PartialEq, Pod, Zeroable)]
pub struct RockyUniforms {
    pub gravity: f32,
    pub crater_age_gyr: f32,
    pub crater_erosion: f32,
    pub mare_flooding: f32,
    pub shield_volcanism: f32,
    pub dichotomy: f32,
    pub stagnant_lid: f32,
    pub airless: f32,
    pub dust: f32,
    pub water_ice: f32,
    /// Stellar flux relative to Earth's.
    pub insolation: f32,
    /// Bare regolith instead of climate biomes: worlds without liquid water.
    pub regolith: f32,
    /// Water-ice crust in place of silicate regolith (icy moons).
    pub ice: f32,
}

impl RockyUniforms {
    pub fn from_derived(derived: &crate::planet::DerivedProperties, star_distance_au: f32) -> Self {
        Self {
            gravity: derived.surface_gravity,
            crater_age_gyr: derived.crater_age_gyr,
            crater_erosion: derived.crater_erosion,
            mare_flooding: derived.mare_flooding,
            shield_volcanism: derived.shield_volcanism,
            dichotomy: derived.dichotomy,
            stagnant_lid: derived.stagnant_lid,
            airless: derived.airless,
            dust: derived.dust,
            water_ice: derived.water_ice,
            insolation: 1.0 / (star_distance_au * star_distance_au).max(1.0e-4),
            // A giant's deck covers the dry surface below it.
            regolith: (1.0 - derived.liquid_water) * (1.0 - derived.envelope),
            ice: derived.ice_crust,
        }
    }
}

/// Header of the Plates-view storage buffer; `PlateGpu` records follow it.
/// Matches `PlateMotion` in preview_cubemap.wgsl.
#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
struct PlateMotionHeader {
    count: u32,
    seed: u32,
    warp_strength: f32,
    max_speed: f32,
}

/// Serialize plates for plate_motion.wgsl. `plates` is the terrain's
/// plate buffer (real plates, then any plate-history records); `seed` and
/// `warp_strength` must be the values the terrain used.
pub(crate) fn plate_motion_bytes(plates: &[PlateGpu], seed: u32, warp_strength: f32) -> Vec<u8> {
    let count = crate::tectonic_history::plate_count(plates);
    let max_speed = plates[..count]
        .iter()
        .map(|plate| {
            let [x, y, z] = plate.velocity;
            (x * x + y * y + z * z).sqrt()
        })
        .fold(0.0_f32, f32::max);
    let header = PlateMotionHeader {
        count: count as u32,
        seed,
        warp_strength,
        max_speed,
    };
    let mut bytes = bytemuck::bytes_of(&header).to_vec();
    if plates.is_empty() {
        // A runtime-sized array binding needs at least one element.
        bytes.extend_from_slice(bytemuck::bytes_of(&PlateGpu::zeroed()));
    } else {
        bytes.extend_from_slice(bytemuck::cast_slice(plates));
    }
    bytes
}

/// The scattering tables on the GPU and the air they describe.
struct AirTables {
    atmosphere: Atmosphere,
    transmittance: wgpu::TextureView,
    multiple_scattering: wgpu::TextureView,
    skylight: wgpu::TextureView,
}

impl AirTables {
    fn new(gpu: &GpuContext, atmosphere: Atmosphere) -> Self {
        let tables = Tables::new(&atmosphere);
        Self {
            atmosphere,
            transmittance: upload_air_table(gpu, &tables.transmittance),
            multiple_scattering: upload_air_table(gpu, &tables.multiple_scattering),
            skylight: upload_air_table(gpu, &tables.skylight),
        }
    }
}

fn texture_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    }
}

fn upload_air_table(gpu: &GpuContext, table: &Table) -> wgpu::TextureView {
    let texels: Vec<[u16; 4]> = table
        .texels
        .iter()
        .map(|texel| texel.map(|v| half::f16::from_f32(v).to_bits()))
        .collect();
    let [width, height] = table.size;
    gpu.device
        .create_texture_with_data(
            &gpu.queue,
            &wgpu::TextureDescriptor {
                label: Some("air table"),
                size: wgpu::Extent3d {
                    width,
                    height,
                    depth_or_array_layers: 1,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            bytemuck::cast_slice(&texels),
        )
        .create_view(&Default::default())
}

/// Cube map with four bytes per texel, face after face.
fn river_cubemap(gpu: &GpuContext, resolution: u32, texels: &[u8]) -> wgpu::TextureView {
    gpu.device
        .create_texture_with_data(
            &gpu.queue,
            &wgpu::TextureDescriptor {
                label: Some("river map"),
                size: wgpu::Extent3d {
                    width: resolution,
                    height: resolution,
                    depth_or_array_layers: 6,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba8Unorm,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            texels,
        )
        .create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        })
}

/// An empty atlas and a page table without a level.
fn no_detail(gpu: &GpuContext) -> (wgpu::TextureView, wgpu::Buffer) {
    let atlas = gpu.device.create_texture(&wgpu::TextureDescriptor {
        label: Some("no terrain detail"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R16Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING,
        view_formats: &[],
    });
    let pages = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("no terrain detail pages"),
            contents: bytemuck::bytes_of(&[0_u32; 2]),
            usage: wgpu::BufferUsages::STORAGE,
        });
    (atlas.create_view(&Default::default()), pages)
}

/// Parts of the lit planet compiled into a pipeline, the `WITH_*` constants of
/// `preview_cubemap.wgsl`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct Parts {
    clouds: bool,
    /// Synthesized clouds, instead of the weather solver's own.
    cloud_columns: bool,
    giant: bool,
    rock: bool,
    haze: bool,
    rings: bool,
    aurora: bool,
    high_layers: bool,
}

impl Parts {
    const ALL: Self = Self {
        clouds: true,
        cloud_columns: true,
        giant: true,
        rock: true,
        haze: true,
        rings: true,
        aurora: true,
        high_layers: true,
    };

    /// What the planet of `uniforms` needs, without its clouds: about a third
    /// of the complete shader for a planet like Earth.
    fn without_clouds(uniforms: &PreviewUniforms) -> Self {
        Self {
            clouds: false,
            cloud_columns: false,
            giant: uniforms.giant.envelope > 0.0,
            rock: uniforms.rocky.regolith > 0.0 || uniforms.rocky.airless > 0.0,
            haze: uniforms.haze > 0.0,
            rings: uniforms.ring_inner > 0.0,
            aurora: uniforms.aurora.strength > 0.0,
            high_layers: uniforms.high_layers != [AirLayer::default(); LAYERS],
        }
    }

    fn apply(self, source: &str) -> String {
        let parts = [
            ("CLOUDS", self.clouds),
            ("CLOUD_COLUMNS", self.cloud_columns),
            ("GIANT", self.giant),
            ("ROCK", self.rock),
            ("HAZE", self.haze),
            ("RINGS", self.rings),
            ("AURORA", self.aurora),
            ("HIGH_LAYERS", self.high_layers),
        ];
        let mut source = source.to_owned();
        for (name, _) in parts.into_iter().filter(|&(_, included)| !included) {
            source = source.replace(
                &format!("const WITH_{name}: bool = true;"),
                &format!("const WITH_{name}: bool = false;"),
            );
        }
        source
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct PipelineKey {
    format: wgpu::TextureFormat,
    view_mode: u32,
    parts: Parts,
}

impl PipelineKey {
    const CLOUD_COLUMNS: Self = Self {
        format: CloudColumns::FORMAT,
        view_mode: 0,
        parts: Parts::ALL,
    };
}

enum PipelineSlot {
    Building(PipelineBuild),
    Ready(wgpu::RenderPipeline),
}

impl PipelineSlot {
    fn is_ready(&self) -> bool {
        match self {
            Self::Building(build) => build.is_ready(),
            Self::Ready(_) => true,
        }
    }
}

struct FramePipelines {
    cloud_columns: Option<wgpu::RenderPipeline>,
    planet: wgpu::RenderPipeline,
}

/// The synthesized cloud columns of one view, see `fs_cloud_columns` in
/// `preview_cubemap.wgsl`.
#[derive(Clone)]
struct CloudColumns {
    /// Pixels along one side.
    size: u32,
    /// Optical depth of the low, deep and ice cloud.
    depth: wgpu::TextureView,
    /// Heights of the layers in km.
    heights: wgpu::TextureView,
    /// Depth and heights of each level alone. Every level is half as wide as
    /// the one before.
    levels: Vec<[wgpu::TextureView; 2]>,
}

impl CloudColumns {
    const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
    const MOST_LEVELS: u32 = 5;

    fn new(gpu: &GpuContext, size: u32) -> Self {
        let level_count = (size.ilog2() + 1).min(Self::MOST_LEVELS);
        let texture = |label| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
                mip_level_count: level_count,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: Self::FORMAT,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                    | wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
        };
        let depth = texture("cloud column depth");
        let heights = texture("cloud column heights");
        let level = |texture: &wgpu::Texture, level| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: level,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        Self {
            size,
            depth: depth.create_view(&Default::default()),
            heights: heights.create_view(&Default::default()),
            levels: (0..level_count)
                .map(|index| [level(&depth, index), level(&heights, index)])
                .collect(),
        }
    }

    /// Begins a pass that draws one level.
    fn begin_level_pass<'encoder>(
        &self,
        encoder: &'encoder mut wgpu::CommandEncoder,
        level: usize,
        timestamp_writes: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) -> wgpu::RenderPass<'encoder> {
        let attachments = self.levels[level].each_ref().map(|view| {
            Some(wgpu::RenderPassColorAttachment {
                view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                    store: wgpu::StoreOp::Store,
                },
            })
        });
        encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("cloud columns pass"),
            color_attachments: &attachments,
            depth_stencil_attachment: None,
            timestamp_writes,
            occlusion_query_set: None,
        })
    }

    /// Fills the coarser levels from the finest.
    fn draw_coarser_levels(
        &self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        pipeline: &wgpu::RenderPipeline,
        sampler: &wgpu::Sampler,
    ) {
        for (index, [depth, heights]) in self.levels.iter().enumerate() {
            if index + 1 == self.levels.len() {
                break;
            }
            let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("cloud column level"),
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: wgpu::BindingResource::TextureView(depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(heights),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(sampler),
                    },
                ],
            });
            let mut pass = self.begin_level_pass(encoder, index + 1, None);
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
    }

    /// The pipeline of [`CloudColumns::draw_coarser_levels`].
    fn level_pipeline(gpu: &GpuContext) -> wgpu::RenderPipeline {
        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("cloud column levels"),
                source: wgpu::ShaderSource::Wgsl(
                    include_str!("shaders/cloud_column_mips.wgsl").into(),
                ),
            });
        let targets = std::array::from_fn::<_, 2, _>(|_| Some(Self::FORMAT.into()));
        gpu.device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("cloud column levels"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("fs_main"),
                    targets: &targets,
                    compilation_options: Default::default(),
                }),
                primitive: Default::default(),
                depth_stencil: None,
                multisample: Default::default(),
                multiview: None,
                cache: None,
            })
    }

    /// Pixels to add at each edge of a view of `size` pixels, so that the
    /// clouds that shade its border are drawn too. In steps, so that zooming
    /// seldom needs new textures.
    fn margin(uniforms: &PreviewUniforms, size: u32) -> u32 {
        /// The highest a shadow's cloud stands, in km.
        const TALLEST_KM: f32 = 25.0;
        let reach = 0.425 * uniforms.zoom * TALLEST_KM / uniforms.planet_radius_km.max(1.0);
        let share = [1.0 / 64.0, 1.0 / 32.0, 1.0 / 16.0]
            .into_iter()
            .find(|&share| share >= reach)
            .unwrap_or(1.0 / 8.0);
        (size as f32 * share).ceil() as u32 + 1
    }
}

/// What the kept cloud columns were drawn from.
#[derive(PartialEq)]
struct CloudColumnsKey {
    uniforms: PreviewUniforms,
    terrain: wgpu::TextureView,
    wind: Option<wgpu::TextureView>,
    weather: Option<(wgpu::TextureView, wgpu::TextureView)>,
}

impl CloudColumnsKey {
    fn new(uniforms: &PreviewUniforms, inputs: &FrameInputs<'_>) -> Self {
        Self {
            // The light and what only colours the picture leave the columns as they are.
            uniforms: PreviewUniforms {
                light_dir: [0.0; 3],
                star_radius: 0.0,
                star_red: 0.0,
                star_green: 0.0,
                star_blue: 0.0,
                air_refraction: 0.0,
                star_glare: 0.0,
                night_lights: 0.0,
                city_light_hue: 0.0,
                lava_glow: 0.0,
                aurora: AuroraUniforms::default(),
                high_layers: [AirLayer::default(); LAYERS],
                cloud_opacity: 0.0,
                show_ao: 0.0,
                show_water: 0.0,
                show_ice: 0.0,
                show_biomes: 0.0,
                show_clouds: 0.0,
                show_cloud_shadows: 0.0,
                show_atmosphere_layer: 0.0,
                show_cities: 0.0,
                ..*uniforms
            },
            terrain: inputs.terrain.clone(),
            wind: inputs.wind.cloned(),
            weather: inputs
                .weather
                .map(|(mass, geometry)| (mass.clone(), geometry.clone())),
        }
    }
}

/// The fields that a picture of the planet is drawn from.
#[derive(Clone, Copy)]
struct FrameInputs<'a> {
    terrain: &'a wgpu::TextureView,
    /// Wind and continentality, or the pressure for its map view.
    wind: Option<&'a wgpu::TextureView>,
    /// Cloud mass and geometry.
    weather: Option<(&'a wgpu::TextureView, &'a wgpu::TextureView)>,
}

/// How much of a view [`PreviewRenderer::render_interactive`] can draw without
/// waiting for the shader compiler.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub enum Compiled {
    #[default]
    Nothing,
    /// The lit planet without clouds and their shadows.
    WithoutClouds,
    Everything,
}

pub struct PreviewRenderer {
    shader_source: Arc<str>,
    pipeline_layout: wgpu::PipelineLayout,
    /// Built on first use, or ahead of it by [`PreviewRenderer::compile_for`].
    pipelines: RefCell<HashMap<PipelineKey, PipelineSlot>>,
    bind_group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    plate_buffer: wgpu::Buffer,
    synthesis_buffer: wgpu::Buffer,
    /// Whether the uploaded cloud synthesis has any strength.
    synthesizes_clouds: Cell<bool>,
    /// Columns of the last interactive frame and what they show.
    cloud_columns: RefCell<Option<(CloudColumnsKey, CloudColumns)>>,
    /// Draws the coarser levels of the columns.
    column_level_pipeline: wgpu::RenderPipeline,
    /// Bound while there are no columns.
    no_cloud_columns: CloudColumns,
    air_tables: RefCell<Option<AirTables>>,
    river_view: wgpu::TextureView,
    /// Atlas and page table of the fine terrain, see `terrain_detail.rs`.
    detail: (wgpu::TextureView, wgpu::Buffer),
    /// Bound while there is no fine terrain.
    no_detail: (wgpu::TextureView, wgpu::Buffer),
    target: wgpu::Texture,
    target_view: wgpu::TextureView,
    pub size: u32,
}

impl PreviewRenderer {
    pub fn new(gpu: &GpuContext) -> Self {
        Self::new_with_cloud_config(gpu, 8)
    }

    // Retained for older capture and test callers: sub-texel cloud detail is
    // the `cloud_detail` uniform, so these constructors render the solver field.
    pub fn new_with_cloud_detail(gpu: &GpuContext, _detail_strength: f32) -> Self {
        Self::new(gpu)
    }

    pub fn new_with_cloud_detail_layers(gpu: &GpuContext, _detail_strength: [f32; 3]) -> Self {
        Self::new(gpu)
    }

    pub fn new_with_cloud_samples(gpu: &GpuContext, samples: u32) -> Self {
        Self::new_with_cloud_config(gpu, samples)
    }

    /// A renderer built with another `cloud_synthesis.wgsl`, for iterating on
    /// the synthesis shader without a rebuild (`cloud_closeup --watch`).
    pub fn new_with_synthesis_source(gpu: &GpuContext, synthesis_source: &str) -> Self {
        Self::new_with_sources(gpu, 8, synthesis_source)
    }

    fn new_with_cloud_config(gpu: &GpuContext, samples: u32) -> Self {
        Self::new_with_sources(gpu, samples, include_str!("shaders/cloud_synthesis.wgsl"))
    }

    fn new_with_sources(gpu: &GpuContext, samples: u32, synthesis_source: &str) -> Self {
        let cloud_density = include_str!("shaders/cloud_density.wgsl");
        let preview_shader = include_str!("shaders/preview_cubemap.wgsl").replace(
            "const CLOUD_RAY_SAMPLES: u32 = 8u;",
            &format!("const CLOUD_RAY_SAMPLES: u32 = {samples}u;"),
        );
        // Every texture here has a single mip level, so implicit-LOD sampling
        // inside non-uniform branches is well defined. Browsers (Tint) reject
        // it unless this rule is relaxed; naga already accepts it.
        let shader_source = format!(
            "diagnostic(off, derivative_uniformity);\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
            include_str!("shaders/noise.wgsl"),
            include_str!("shaders/climate.wgsl"),
            include_str!("shaders/surface_material.wgsl"),
            concat!(
                include_str!("shaders/rocky.wgsl"),
                "\n",
                include_str!("shaders/giant.wgsl"),
                "\n",
                include_str!("shaders/plate_motion.wgsl"),
                "\n",
                include_str!("shaders/water_edges.wgsl")
            ),
            cloud_density,
            include_str!("shaders/cloud_wind_fallback.wgsl"),
            synthesis_source,
            preview_shader,
        );

        let bind_group_layout =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("preview bgl"),
                    entries: &[
                        // Uniforms
                        wgpu::BindGroupLayoutEntry {
                            binding: 0,
                            visibility: wgpu::ShaderStages::VERTEX | wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        // Height cubemap
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                                view_dimension: wgpu::TextureViewDimension::Cube,
                                multisampled: false,
                            },
                            count: None,
                        },
                        // Sampler
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                            count: None,
                        },
                        // Cloud density cubemap
                        wgpu::BindGroupLayoutEntry {
                            binding: 3,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                                view_dimension: wgpu::TextureViewDimension::Cube,
                                multisampled: false,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 4,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                                view_dimension: wgpu::TextureViewDimension::Cube,
                                multisampled: false,
                            },
                            count: None,
                        },
                        wgpu::BindGroupLayoutEntry {
                            binding: 5,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                                view_dimension: wgpu::TextureViewDimension::Cube,
                                multisampled: false,
                            },
                            count: None,
                        },
                        // Plate motion for the Plates debug view
                        wgpu::BindGroupLayoutEntry {
                            binding: 6,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Storage { read_only: true },
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        // Cloud synthesis systems and strength
                        wgpu::BindGroupLayoutEntry {
                            binding: 7,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        texture_entry(8),
                        texture_entry(9),
                        texture_entry(10),
                        // River map
                        wgpu::BindGroupLayoutEntry {
                            binding: 11,
                            visibility: wgpu::ShaderStages::FRAGMENT,
                            ty: wgpu::BindingType::Texture {
                                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                                view_dimension: wgpu::TextureViewDimension::Cube,
                                multisampled: false,
                            },
                            count: None,
                        },
                        // Fine terrain: atlas and page table
                        texture_entry(12),
                        texture_entry(14),
                        texture_entry(15),
                        wgpu::BindGroupLayoutEntry {
                            binding: 13,
                            visibility: wgpu::ShaderStages::FRAGMENT,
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
                label: Some("preview pipeline layout"),
                bind_group_layouts: &[&bind_group_layout],
                push_constant_ranges: &[],
            });

        let sampler = gpu.device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("height sampler"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            // Only the cloud columns have more than one level.
            mipmap_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });

        let (target, target_view) = Self::create_target(gpu, DEFAULT_PREVIEW_SIZE);
        let plate_buffer = Self::create_plate_buffer(gpu, &[], 0, 0.0);
        let synthesis_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("preview cloud synthesis"),
            size: std::mem::size_of::<CloudSynthesisGpu>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Zeroed: synthesis off until the app uploads systems.
        gpu.queue.write_buffer(
            &synthesis_buffer,
            0,
            bytemuck::bytes_of(&CloudSynthesisGpu::disabled()),
        );

        let no_detail = no_detail(gpu);
        Self {
            shader_source: shader_source.into(),
            pipeline_layout,
            pipelines: Default::default(),
            bind_group_layout,
            sampler,
            plate_buffer,
            synthesis_buffer,
            synthesizes_clouds: Cell::new(false),
            cloud_columns: Default::default(),
            column_level_pipeline: CloudColumns::level_pipeline(gpu),
            no_cloud_columns: CloudColumns::new(gpu, 1),
            air_tables: Default::default(),
            river_view: river_cubemap(gpu, 1, &[0; 24]),
            detail: no_detail.clone(),
            no_detail,
            target,
            target_view,
            size: DEFAULT_PREVIEW_SIZE,
        }
    }

    /// egui expects display-encoded UNORM texels. The display entry point
    /// encodes explicitly; an sRGB sampling view would decode them again.
    const INTERACTIVE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba8Unorm;

    /// Compiles what the view of `uniforms` needs in the background, and says
    /// what can be drawn already. The lit planet starts with a small pipeline
    /// for this planet alone, which leaves the clouds out.
    pub fn compile_for(&self, gpu: &GpuContext, uniforms: &PreviewUniforms) -> Compiled {
        let complete = PipelineKey {
            format: Self::INTERACTIVE_FORMAT,
            view_mode: uniforms.view_mode,
            parts: self.complete_parts(uniforms),
        };
        let mut pipelines = self.pipelines.borrow_mut();
        // A slider can ask for one small pipeline after the other.
        let small_one_underway = pipelines
            .iter()
            .any(|(key, slot)| !key.parts.clouds && !slot.is_ready());
        let draws_columns = self.draws_cloud_columns(uniforms);
        let mut compile = |key: PipelineKey| {
            if small_one_underway && !key.parts.clouds {
                return false;
            }
            pipelines
                .entry(key)
                .or_insert_with(|| {
                    log::debug!("compiling {key:?}");
                    let (source, layout) = (
                        Arc::clone(&self.shader_source),
                        self.pipeline_layout.clone(),
                    );
                    let device = gpu.device.clone();
                    PipelineSlot::Building(PipelineBuild::start(move || {
                        create_pipeline(&device, &source, &layout, key)
                    }))
                })
                .is_ready()
        };
        let columns_ready = !draws_columns || compile(PipelineKey::CLOUD_COLUMNS);
        if compile(complete) && columns_ready {
            Compiled::Everything
        } else if uniforms.view_mode == 0
            && compile(PipelineKey {
                parts: Parts::without_clouds(uniforms),
                ..complete
            })
        {
            Compiled::WithoutClouds
        } else {
            Compiled::Nothing
        }
    }

    /// The pipeline that draws the view of `uniforms` into a target of
    /// `format`: the complete one, or the one without clouds while only that is
    /// ready. Waits for the compiler if there is neither. With it comes the
    /// pipeline for the cloud columns, if the picture needs them.
    fn pipelines(
        &self,
        gpu: &GpuContext,
        format: wgpu::TextureFormat,
        uniforms: &PreviewUniforms,
    ) -> FramePipelines {
        let complete = PipelineKey {
            format,
            view_mode: uniforms.view_mode,
            parts: self.complete_parts(uniforms),
        };
        let without_clouds = PipelineKey {
            parts: Parts::without_clouds(uniforms),
            ..complete
        };
        let mut pipelines = self.pipelines.borrow_mut();
        let is_ready = |key| pipelines.get(key).is_some_and(PipelineSlot::is_ready);
        let draws_columns = self.draws_cloud_columns(uniforms);
        let all_ready =
            is_ready(&complete) && (!draws_columns || is_ready(&PipelineKey::CLOUD_COLUMNS));
        let key = if !all_ready && is_ready(&without_clouds) {
            without_clouds
        } else {
            complete
        };
        let mut take = |key: PipelineKey| {
            let pipeline = match pipelines.remove(&key) {
                Some(PipelineSlot::Ready(pipeline)) => pipeline,
                Some(PipelineSlot::Building(build)) => build.finish(),
                None => {
                    create_pipeline(&gpu.device, &self.shader_source, &self.pipeline_layout, key)
                }
            };
            pipelines.insert(key, PipelineSlot::Ready(pipeline.clone()));
            pipeline
        };
        FramePipelines {
            cloud_columns: (draws_columns && key.parts.clouds)
                .then(|| take(PipelineKey::CLOUD_COLUMNS)),
            planet: take(key),
        }
    }

    /// Everything that the view of `uniforms` may show. Only the lit planet and
    /// the CLOUD DENSITY map march through the clouds, so that only they come
    /// in two versions.
    fn complete_parts(&self, uniforms: &PreviewUniforms) -> Parts {
        Parts {
            cloud_columns: !marches_clouds(uniforms) || self.synthesizes_clouds.get(),
            ..Parts::ALL
        }
    }

    /// Whether the picture shows synthesized clouds or their shadows.
    fn draws_cloud_columns(&self, uniforms: &PreviewUniforms) -> bool {
        marches_clouds(uniforms)
            && self.synthesizes_clouds.get()
            && uniforms.cloud_coverage > 0.0
            && uniforms.cloud_opacity > 0.0
            && (uniforms.show_clouds > 0.0 || uniforms.show_cloud_shadows > 0.0)
    }

    fn create_target(gpu: &GpuContext, size: u32) -> (wgpu::Texture, wgpu::TextureView) {
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("preview render target"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8Unorm,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let view = target.create_view(&Default::default());
        (target, view)
    }

    fn create_plate_buffer(
        gpu: &GpuContext,
        plates: &[PlateGpu],
        seed: u32,
        warp_strength: f32,
    ) -> wgpu::Buffer {
        gpu.device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("preview plate motion"),
                contents: &plate_motion_bytes(plates, seed, warp_strength),
                usage: wgpu::BufferUsages::STORAGE,
            })
    }

    /// Plates shown by the Plates debug view: per-plate tint, boundary type and
    /// Euler velocity arrows. Pass the seed and warp the terrain was built with.
    pub fn upload_plates(
        &mut self,
        gpu: &GpuContext,
        plates: &[PlateGpu],
        seed: u32,
        warp_strength: f32,
    ) {
        self.plate_buffer = Self::create_plate_buffer(gpu, plates, seed, warp_strength);
    }

    /// Rivers, lakes and glaciers that colour the land; `None` for a planet without any.
    pub fn upload_rivers(&mut self, gpu: &GpuContext, rivers: Option<&RiverMap>) {
        self.river_view = match rivers {
            Some(map) => {
                let texels = map.faces.concat();
                let resolution = RiverMap::RESOLUTION as u32;
                river_cubemap(gpu, resolution, bytemuck::cast_slice(&texels))
            }
            None => river_cubemap(gpu, 1, &[0; 24]),
        };
    }

    /// Weather systems and strength for cloud synthesis; see `cloud_synthesis`.
    /// A new renderer starts disabled and renders the solver field.
    /// Draws with the fine terrain of a [`crate::terrain_detail::TerrainDetail`],
    /// or with the height cubemap alone.
    pub fn set_detail(&mut self, detail: Option<(&wgpu::TextureView, &wgpu::Buffer)>) {
        self.detail = detail.map_or_else(
            || self.no_detail.clone(),
            |(atlas, pages)| (atlas.clone(), pages.clone()),
        );
    }

    /// Call this when the weather, wind or terrain textures get new contents:
    /// the next interactive frame then draws its clouds anew.
    pub fn clouds_changed(&self) {
        *self.cloud_columns.borrow_mut() = None;
    }

    /// Chooses the kind of clouds before there is weather to synthesize them
    /// from, so that [`PreviewRenderer::compile_for`] does not start with a
    /// shader that this planet will not use.
    pub fn expect_cloud_synthesis(&self, synthesizes: bool) {
        self.synthesizes_clouds.set(synthesizes);
    }

    pub fn upload_cloud_synthesis(&self, gpu: &GpuContext, synthesis: &CloudSynthesisGpu) {
        self.synthesizes_clouds.set(synthesis.control[0] > 0.0);
        self.clouds_changed();
        gpu.queue
            .write_buffer(&self.synthesis_buffer, 0, bytemuck::bytes_of(synthesis));
    }

    pub fn target_view(&self) -> &wgpu::TextureView {
        &self.target_view
    }

    /// Rebind the new view before dropping the old target.
    pub fn resize_target(
        &mut self,
        gpu: &GpuContext,
        size: u32,
        register: impl FnOnce(&wgpu::TextureView),
    ) {
        if self.size == size {
            return;
        }
        let (target, target_view) = Self::create_target(gpu, size);
        register(&target_view);
        self.target = target;
        self.target_view = target_view;
        self.size = size;
    }

    /// Draws into [`Self::target_view`]. `timer` measures the drawing.
    pub fn render_interactive(
        &self,
        gpu: &GpuContext,
        uniforms: &PreviewUniforms,
        cubemap_view: &wgpu::TextureView,
        cloud_view: Option<&wgpu::TextureView>,
        weather_views: Option<(&wgpu::TextureView, &wgpu::TextureView)>,
        timer: Option<&PassTimer>,
    ) {
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("preview encoder"),
            });
        self.encode_render(
            gpu,
            &mut encoder,
            &self.pipelines(gpu, Self::INTERACTIVE_FORMAT, uniforms),
            uniforms,
            FrameInputs {
                terrain: cubemap_view,
                wind: cloud_view,
                weather: weather_views,
            },
            (&self.target_view, self.size),
            true,
            timer,
        );
        if let Some(timer) = timer {
            timer.resolve(&mut encoder);
        }
        gpu.queue.submit(Some(encoder.finish()));
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "render encoding takes the GPU context, targets and per-frame state explicitly"
    )]
    fn encode_render(
        &self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        pipelines: &FramePipelines,
        uniforms: &PreviewUniforms,
        inputs: FrameInputs<'_>,
        (render_view, size): (&wgpu::TextureView, u32),
        keep_clouds: bool,
        timer: Option<&PassTimer>,
    ) {
        let FrameInputs {
            terrain: cubemap_view,
            wind: cloud_view,
            weather: weather_views,
        } = inputs;

        let dummy_cloud_tex;
        let dummy_cloud_view;
        let effective_cloud_view = match cloud_view {
            Some(view) => view,
            None => {
                dummy_cloud_tex = gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some("dummy cloud"),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 6,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::R16Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                });
                dummy_cloud_view = dummy_cloud_tex.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::Cube),
                    ..Default::default()
                });
                &dummy_cloud_view
            }
        };
        let dummy_weather_mass_tex;
        let dummy_weather_geometry_tex;
        let dummy_weather_mass_view;
        let dummy_weather_geometry_view;
        let (effective_mass_view, effective_geometry_view) = if let Some(views) = weather_views {
            views
        } else {
            let create_zero_weather = |label| {
                gpu.device.create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d {
                        width: 1,
                        height: 1,
                        depth_or_array_layers: 6,
                    },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba16Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
            };
            dummy_weather_mass_tex = create_zero_weather("zero weather mass");
            dummy_weather_geometry_tex = create_zero_weather("zero weather geometry");
            dummy_weather_mass_view =
                dummy_weather_mass_tex.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::Cube),
                    ..Default::default()
                });
            dummy_weather_geometry_view =
                dummy_weather_geometry_tex.create_view(&wgpu::TextureViewDescriptor {
                    dimension: Some(wgpu::TextureViewDimension::Cube),
                    ..Default::default()
                });
            (&dummy_weather_mass_view, &dummy_weather_geometry_view)
        };
        let atmosphere = Atmosphere::from_uniforms(uniforms);
        let mut air_tables = self.air_tables.borrow_mut();
        let air_tables = match &mut *air_tables {
            Some(tables) if tables.atmosphere == atmosphere => tables,
            outdated => outdated.insert(AirTables::new(gpu, atmosphere)),
        };
        let bind_group = |uniforms: &PreviewUniforms, columns: &CloudColumns| {
            let uniform_buffer = gpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("preview uniforms"),
                    contents: bytemuck::bytes_of(uniforms),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
            gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("preview bind group"),
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: wgpu::BindingResource::TextureView(cubemap_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::TextureView(effective_cloud_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(effective_mass_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 5,
                        resource: wgpu::BindingResource::TextureView(effective_geometry_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 6,
                        resource: self.plate_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 7,
                        resource: self.synthesis_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 8,
                        resource: wgpu::BindingResource::TextureView(&air_tables.transmittance),
                    },
                    wgpu::BindGroupEntry {
                        binding: 9,
                        resource: wgpu::BindingResource::TextureView(
                            &air_tables.multiple_scattering,
                        ),
                    },
                    wgpu::BindGroupEntry {
                        binding: 10,
                        resource: wgpu::BindingResource::TextureView(&air_tables.skylight),
                    },
                    wgpu::BindGroupEntry {
                        binding: 11,
                        resource: wgpu::BindingResource::TextureView(&self.river_view),
                    },
                    wgpu::BindGroupEntry {
                        binding: 12,
                        resource: wgpu::BindingResource::TextureView(&self.detail.0),
                    },
                    wgpu::BindGroupEntry {
                        binding: 13,
                        resource: self.detail.1.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 14,
                        resource: wgpu::BindingResource::TextureView(&columns.depth),
                    },
                    wgpu::BindGroupEntry {
                        binding: 15,
                        resource: wgpu::BindingResource::TextureView(&columns.heights),
                    },
                ],
            })
        };

        let mut kept = self.cloud_columns.borrow_mut();
        let mut columns = self.no_cloud_columns.clone();
        let mut margin = 0;
        let mut columns_drawn = false;
        if let Some(pipeline) = &pipelines.cloud_columns {
            margin = CloudColumns::margin(uniforms, size);
            let columns_size = size + 2 * margin;
            let key = CloudColumnsKey::new(uniforms, &inputs);
            let previous = if keep_clouds { kept.take() } else { None };
            let previous = previous.filter(|(_, columns)| columns.size == columns_size);
            let up_to_date = previous.as_ref().is_some_and(|(drawn, _)| *drawn == key);
            columns = previous.map_or_else(
                || CloudColumns::new(gpu, columns_size),
                |(_, columns)| columns,
            );
            if !up_to_date {
                // The same view with a wider frame around it.
                let shrink = size as f32 / columns_size as f32;
                let wider = PreviewUniforms {
                    zoom: uniforms.zoom * shrink,
                    pan_x: uniforms.pan_x * shrink,
                    pan_y: uniforms.pan_y * shrink,
                    ..*uniforms
                };
                let mut pass =
                    columns.begin_level_pass(encoder, 0, timer.map(PassTimer::writes_beginning));
                pass.set_pipeline(pipeline);
                pass.set_bind_group(0, &bind_group(&wider, &self.no_cloud_columns), &[]);
                pass.draw(0..3, 0..1);
                drop(pass);
                columns.draw_coarser_levels(
                    gpu,
                    encoder,
                    &self.column_level_pipeline,
                    &self.sampler,
                );
                columns_drawn = true;
            }
            if keep_clouds {
                *kept = Some((key, columns.clone()));
            }
        }
        let uniforms = PreviewUniforms {
            cloud_column_margin: margin as f32,
            ..*uniforms
        };

        let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
            label: Some("preview pass"),
            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                view: render_view,
                resolve_target: None,
                depth_slice: None,
                ops: wgpu::Operations {
                    load: wgpu::LoadOp::Clear(wgpu::Color {
                        r: 0.02,
                        g: 0.02,
                        b: 0.05,
                        a: 1.0,
                    }),
                    store: wgpu::StoreOp::Store,
                },
            })],
            depth_stencil_attachment: None,
            timestamp_writes: timer.map(if columns_drawn {
                PassTimer::writes_end
            } else {
                PassTimer::writes
            }),
            occlusion_query_set: None,
        });
        pass.set_pipeline(&pipelines.planet);
        pass.set_bind_group(0, &bind_group(&uniforms, &columns), &[]);
        pass.draw(0..3, 0..1);
    }

    /// Upload terrain data to a cubemap texture (R16Float for filterability).
    pub fn upload_terrain(&self, gpu: &GpuContext, terrain: &TectonicTerrain) -> wgpu::TextureView {
        let res = terrain.resolution;

        let cubemap = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("height cubemap"),
            size: wgpu::Extent3d {
                width: res,
                height: res,
                depth_or_array_layers: 6,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });

        for (i, face_data) in terrain.faces.iter().enumerate() {
            let f16_data: Vec<u16> = face_data
                .iter()
                .map(|&v| half::f16::from_f32(v).to_bits())
                .collect();
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &cubemap,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: i as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&f16_data),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(res * 2),
                    rows_per_image: Some(res),
                },
                wgpu::Extent3d {
                    width: res,
                    height: res,
                    depth_or_array_layers: 1,
                },
            );
        }

        cubemap.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        })
    }

    /// Render the planet preview to an RGBA pixel buffer using a pre-computed cubemap.
    /// Upload arbitrary 6-face f32 data as R16Float cubemap.
    pub fn upload_cubemap_r16(
        &self,
        gpu: &GpuContext,
        faces: &[Vec<f32>; 6],
        res: u32,
    ) -> wgpu::TextureView {
        let cubemap = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("data cubemap"),
            size: wgpu::Extent3d {
                width: res,
                height: res,
                depth_or_array_layers: 6,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (i, face_data) in faces.iter().enumerate() {
            let f16_data: Vec<u16> = face_data
                .iter()
                .map(|&v| half::f16::from_f32(v).to_bits())
                .collect();
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &cubemap,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: i as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&f16_data),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(res * 2),
                    rows_per_image: Some(res),
                },
                wgpu::Extent3d {
                    width: res,
                    height: res,
                    depth_or_array_layers: 1,
                },
            );
        }
        cubemap.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        })
    }

    /// Upload 6-face RGBA f32 data as Rgba16Float cubemap (4 channels per texel).
    pub fn upload_cubemap_rgba16(
        &self,
        gpu: &GpuContext,
        faces: &[Vec<f32>; 6],
        res: u32,
    ) -> wgpu::TextureView {
        let cubemap = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("rgba data cubemap"),
            size: wgpu::Extent3d {
                width: res,
                height: res,
                depth_or_array_layers: 6,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        for (i, face_data) in faces.iter().enumerate() {
            let f16_data: Vec<u16> = face_data
                .iter()
                .map(|&v| half::f16::from_f32(v).to_bits())
                .collect();
            gpu.queue.write_texture(
                wgpu::TexelCopyTextureInfo {
                    texture: &cubemap,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: 0,
                        y: 0,
                        z: i as u32,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                bytemuck::cast_slice(&f16_data),
                wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(res * 4 * 2),
                    rows_per_image: Some(res),
                },
                wgpu::Extent3d {
                    width: res,
                    height: res,
                    depth_or_array_layers: 1,
                },
            );
        }
        cubemap.create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        })
    }

    pub fn render(
        &self,
        gpu: &GpuContext,
        uniforms: &PreviewUniforms,
        cubemap_view: &wgpu::TextureView,
        cloud_view: Option<&wgpu::TextureView>,
        weather_views: Option<(&wgpu::TextureView, &wgpu::TextureView)>,
        render_size: u32,
    ) -> Vec<u8> {
        let size = render_size;

        let render_target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("preview readback target"),
            size: wgpu::Extent3d {
                width: size,
                height: size,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba8UnormSrgb,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let render_view = render_target.create_view(&Default::default());

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("preview encoder"),
            });

        self.encode_render(
            gpu,
            &mut encoder,
            &self.pipelines(gpu, wgpu::TextureFormat::Rgba8UnormSrgb, uniforms),
            uniforms,
            FrameInputs {
                terrain: cubemap_view,
                wind: cloud_view,
                weather: weather_views,
            },
            (&render_view, size),
            false,
            None,
        );

        let readback = encode_readback(gpu, &mut encoder, &render_target, size);
        gpu.queue.submit(Some(encoder.finish()));

        readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = gpu.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });

        read_rows(&readback, size)
    }

    /// Draws what [`Self::render_interactive`] shows at `size` pixels square
    /// and reads it back as display-encoded RGBA rows. The work is submitted
    /// before this returns; the future only waits for the readback. Reuses the
    /// interactive pipeline, so nothing new is compiled.
    pub fn capture(
        &self,
        gpu: &Arc<GpuContext>,
        uniforms: &PreviewUniforms,
        cubemap_view: &wgpu::TextureView,
        cloud_view: Option<&wgpu::TextureView>,
        weather_views: Option<(&wgpu::TextureView, &wgpu::TextureView)>,
        size: u32,
    ) -> impl Future<Output = Result<Vec<u8>, String>> + use<> {
        let (target, target_view) = Self::create_target(gpu, size);
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("preview capture encoder"),
            });
        self.encode_render(
            gpu,
            &mut encoder,
            &self.pipelines(gpu, Self::INTERACTIVE_FORMAT, uniforms),
            uniforms,
            FrameInputs {
                terrain: cubemap_view,
                wind: cloud_view,
                weather: weather_views,
            },
            (&target_view, size),
            false,
            None,
        );
        let readback = encode_readback(gpu, &mut encoder, &target, size);
        gpu.queue.submit(Some(encoder.finish()));
        let gpu = Arc::clone(gpu);
        async move {
            crate::gpu::map_read(&gpu, readback.slice(..), None).await?;
            Ok(read_rows(&readback, size))
        }
    }
}

/// Whether the view of `uniforms` marches through the clouds.
fn marches_clouds(uniforms: &PreviewUniforms) -> bool {
    matches!(uniforms.view_mode, 0 | 9)
}

fn create_pipeline(
    device: &wgpu::Device,
    shader_source: &str,
    layout: &wgpu::PipelineLayout,
    PipelineKey {
        format,
        view_mode,
        parts,
    }: PipelineKey,
) -> wgpu::RenderPipeline {
    let started = web_time::Instant::now();
    let (entry_point, target_count) = match format {
        CloudColumns::FORMAT => ("fs_cloud_columns", 2),
        PreviewRenderer::INTERACTIVE_FORMAT => ("fs_main_display", 1),
        _ => ("fs_main", 1),
    };
    let targets = std::array::from_fn::<_, 2, _>(|_| {
        Some(wgpu::ColorTargetState {
            format,
            blend: None,
            write_mask: wgpu::ColorWrites::ALL,
        })
    });
    let source = parts.apply(shader_source).replace(
        "const VIEW: u32 = 0u;",
        &format!("const VIEW: u32 = {view_mode}u;"),
    );
    let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("preview cubemap shader"),
        source: wgpu::ShaderSource::Wgsl(source.into()),
    });
    let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some("preview pipeline"),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module: &shader,
            entry_point: Some("vs_main"),
            buffers: &[],
            compilation_options: Default::default(),
        },
        fragment: Some(wgpu::FragmentState {
            module: &shader,
            entry_point: Some(entry_point),
            targets: &targets[..target_count],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            ..Default::default()
        },
        depth_stencil: None,
        multisample: wgpu::MultisampleState::default(),
        multiview: None,
        cache: None,
    });
    log::info!(
        "preview pipeline {entry_point} of view {view_mode}, clouds {}: {:.0}ms",
        parts.clouds,
        started.elapsed().as_secs_f64() * 1000.0
    );
    pipeline
}

/// Bytes per row of an RGBA8 copy, padded as buffer copies require.
fn padded_row_bytes(size: u32) -> u32 {
    (size * 4).next_multiple_of(wgpu::COPY_BYTES_PER_ROW_ALIGNMENT)
}

/// Copies a square RGBA8 texture into a new mappable buffer.
fn encode_readback(
    gpu: &GpuContext,
    encoder: &mut wgpu::CommandEncoder,
    texture: &wgpu::Texture,
    size: u32,
) -> wgpu::Buffer {
    let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("preview readback"),
        size: u64::from(padded_row_bytes(size)) * u64::from(size),
        usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
        mapped_at_creation: false,
    });
    encoder.copy_texture_to_buffer(
        wgpu::TexelCopyTextureInfo {
            texture,
            mip_level: 0,
            origin: wgpu::Origin3d::ZERO,
            aspect: wgpu::TextureAspect::All,
        },
        wgpu::TexelCopyBufferInfo {
            buffer: &readback,
            layout: wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(padded_row_bytes(size)),
                rows_per_image: Some(size),
            },
        },
        wgpu::Extent3d {
            width: size,
            height: size,
            depth_or_array_layers: 1,
        },
    );
    readback
}

/// The pixels of a mapped [`encode_readback`] buffer without row padding.
fn read_rows(readback: &wgpu::Buffer, size: u32) -> Vec<u8> {
    let mapped = readback.slice(..).get_mapped_range();
    let row_bytes = size as usize * 4;
    let mut pixels = Vec::with_capacity(row_bytes * size as usize);
    for row in mapped.chunks_exact(padded_row_bytes(size) as usize) {
        pixels.extend_from_slice(&row[..row_bytes]);
    }
    pixels
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cube_sphere::cube_to_sphere;
    use crate::gpu::GpuContext;
    use crate::plates::{PlateGenParams, generate_plates};
    use crate::terrain_compute::{TectonicTerrain, TerrainComputePipeline, WindFieldPipeline};
    use crate::weather::{WeatherFieldPipeline, WeatherSnapshot};

    fn uniforms() -> PreviewUniforms {
        PreviewUniforms {
            rotation: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            light_dir: [0.5, 0.7, -1.0],
            ocean_level: -0.1,
            base_temp_c: 15.0,
            ocean_fraction: 0.7,
            axial_tilt_rad: 0.41,
            view_mode: 0,
            season: 0.5,
            atmosphere_density: 0.0,
            atmosphere_height: 0.0,
            height_scale: 3.0,
            zoom: 1.0,
            pan_x: 0.0,
            pan_y: 0.0,
            cloud_coverage: 0.5,
            cloud_seed: 42,
            night_lights: 0.0,
            star_radius: 0.004_65,
            city_light_hue: 0.0,
            show_ao: 1.0,
            show_water: 1.0,
            show_ice: 1.0,
            show_biomes: 1.0,
            show_clouds: 0.0,
            show_atmosphere_layer: 0.0,
            show_cities: 0.0,
            cloud_opacity: 1.0,
            cloud_advection: 0.0,
            rotation_rate: 1.0,
            atm_pressure: 0.7,
            cloud_detail: 0.0,
            lava_glow: 0.0,
            ring_inner: 0.0,
            ring_outer: 0.0,
            storm_size: 1.0,
            ring_opacity: 0.0,
            planet_radius_km: 6371.0,
            show_cloud_shadows: 1.0,
            surface_seed: 42,
            cloud_thin_lift: 0.0,
            rocky: RockyUniforms::default(),
            giant: GiantUniforms::default(),
            haze: 0.0,
            haze_tint: 0.0,
            ozone: 0.0,
            rayleigh: 1.0,
            methane: 0.0,
            aurora: AuroraUniforms::default(),
            cloud_column_margin: 0.0,
            camera_distance: 0.0,
            star_red: 1.0,
            star_green: 0.98,
            star_blue: 0.96,
            air_refraction: 0.0,
            star_glare: 0.0,
            high_layers: [AirLayer::default(); LAYERS],
        }
    }

    fn contour_fixture(resolution: u32) -> ([Vec<f32>; 6], [Vec<f32>; 6]) {
        let smooth = |edge0: f32, edge1: f32, value: f32| {
            let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let mut mass = std::array::from_fn(|_| Vec::new());
        let mut geometry = std::array::from_fn(|_| Vec::new());
        for face in 0..6 {
            for y in 0..resolution {
                for x in 0..resolution {
                    let p = cube_to_sphere(
                        face,
                        x as f32 / (resolution - 1) as f32,
                        y as f32 / (resolution - 1) as f32,
                    );
                    let low_distance =
                        ((p[0] + 0.16).powi(2) + (p[1] - 0.04).powi(2) + (p[2] - 0.98).powi(2))
                            .sqrt();
                    let deep_distance =
                        ((p[0] - 0.27).powi(2) + (p[1] + 0.12).powi(2) + (p[2] - 0.95).powi(2))
                            .sqrt();
                    let low = smooth(0.72, 0.12, low_distance) * 0.78;
                    let deep = smooth(0.42, 0.08, deep_distance) * 0.82;
                    mass[face as usize].extend_from_slice(&[low, deep, 0.0, low.max(deep)]);
                    geometry[face as usize].extend_from_slice(&[0.6, 2.2, 10.0, 12.0]);
                }
            }
        }
        (mass, geometry)
    }

    fn layered_fixture(resolution: u32) -> ([Vec<f32>; 6], [Vec<f32>; 6]) {
        let smooth = |edge0: f32, edge1: f32, value: f32| {
            let t = ((value - edge0) / (edge1 - edge0)).clamp(0.0, 1.0);
            t * t * (3.0 - 2.0 * t)
        };
        let mut mass = std::array::from_fn(|_| Vec::new());
        let geometry = std::array::from_fn(|_| {
            (0..resolution * resolution)
                .flat_map(|_| [0.4, 2.0, 7.0, 11.0])
                .collect()
        });
        for face in 0..6 {
            for y in 0..resolution {
                for x in 0..resolution {
                    let p = cube_to_sphere(
                        face,
                        x as f32 / (resolution - 1) as f32,
                        y as f32 / (resolution - 1) as f32,
                    );
                    let low = smooth(
                        0.62,
                        0.12,
                        ((p[0] + 0.28).powi(2) + (p[1] + 0.08).powi(2) + (p[2] - 0.95).powi(2))
                            .sqrt(),
                    ) * 0.82;
                    let deep = smooth(
                        0.46,
                        0.10,
                        ((p[0] - 0.28).powi(2) + (p[1] + 0.08).powi(2) + (p[2] - 0.95).powi(2))
                            .sqrt(),
                    ) * 0.86;
                    let high = smooth(
                        0.50,
                        0.10,
                        (p[0].powi(2) + (p[1] - 0.33).powi(2) + (p[2] - 0.94).powi(2)).sqrt(),
                    ) * 0.90;
                    // Alpha is low/deep occupancy only: high must remain renderable without it.
                    mass[face as usize].extend_from_slice(&[low, deep, high, low.max(deep)]);
                }
            }
        }
        (mass, geometry)
    }

    fn srgb_to_linear(value: u8) -> f32 {
        let value = value as f32 / 255.0;
        if value <= 0.04045 {
            value / 12.92
        } else {
            ((value + 0.055) / 1.055).powf(2.4)
        }
    }

    fn density_values(pixels: &[u8]) -> Vec<f32> {
        pixels
            .chunks_exact(4)
            .map(|pixel| srgb_to_linear(pixel[0]))
            .collect()
    }

    fn optical_depth(opacity: f32) -> f32 {
        -(1.0 - opacity).max(f32::MIN_POSITIVE).ln()
    }

    fn mean_color_difference(a: &[u8], b: &[u8], size: usize) -> f32 {
        let (difference, count) = a
            .chunks_exact(4)
            .zip(b.chunks_exact(4))
            .enumerate()
            .filter(|(index, _)| sphere_mask(size, *index))
            .fold((0.0, 0usize), |(difference, count), (_, (a, b))| {
                let delta = (0..3)
                    .map(|channel| (srgb_to_linear(a[channel]) - srgb_to_linear(b[channel])).abs())
                    .sum::<f32>()
                    / 3.0;
                (difference + delta, count + 1)
            });
        difference / count.max(1) as f32
    }

    fn percentile(mut values: Vec<f32>, percentile: f32) -> f32 {
        values.sort_by(f32::total_cmp);
        values[((values.len() - 1) as f32 * percentile).round() as usize]
    }

    fn parse_u4_positive_p95(name: &str, value: &str) -> Result<f32, String> {
        let value = value
            .parse::<f32>()
            .map_err(|_| format!("{name} must be an f32"))?;
        if !value.is_finite() || value <= 0.0 {
            return Err(format!("{name} must be finite and > 0"));
        }
        Ok(value)
    }

    fn parse_u4_lower_hex_id(name: &str, value: &str) -> Result<u32, String> {
        let Some(digits) = value.strip_prefix("0x") else {
            return Err(format!("{name} must use lowercase 0x hexadecimal syntax"));
        };
        if digits.is_empty()
            || !digits
                .chars()
                .all(|c| c.is_ascii_digit() || ('a'..='f').contains(&c))
        {
            return Err(format!("{name} must use lowercase 0x hexadecimal syntax"));
        }
        u32::from_str_radix(digits, 16).map_err(|_| format!("{name} must fit in a u32"))
    }

    fn mean_optical_depth_difference(a: &[u8], b: &[u8], size: usize) -> f32 {
        let mut total = 0.0;
        let mut count = 0usize;
        for (index, (a, b)) in a.chunks_exact(4).zip(b.chunks_exact(4)).enumerate() {
            if sphere_mask(size, index) {
                total += (optical_depth(srgb_to_linear(a[0]))
                    - optical_depth(srgb_to_linear(b[0])))
                .abs();
                count += 1;
            }
        }
        total / count.max(1) as f32
    }

    fn sphere_mask(size: usize, index: usize) -> bool {
        let x = index % size;
        let y = index / size;
        let ndc_x = ((x as f32 + 0.5) / size as f32 - 0.5) * 2.0 / 0.85;
        let ndc_y = ((y as f32 + 0.5) / size as f32 - 0.5) * 2.0 / 0.85;
        ndc_x * ndc_x + ndc_y * ndc_y <= 1.0
    }

    fn box_blur(values: &[f32], size: usize, radius: usize) -> Vec<f32> {
        (0..values.len())
            .map(|index| {
                let x = index % size;
                let y = index / size;
                let mut sum = 0.0;
                let mut count = 0;
                for sample_y in y.saturating_sub(radius)..=(y + radius).min(size - 1) {
                    for sample_x in x.saturating_sub(radius)..=(x + radius).min(size - 1) {
                        sum += values[sample_y * size + sample_x];
                        count += 1;
                    }
                }
                sum / count as f32
            })
            .collect()
    }

    fn correlation(a: &[f32], b: &[f32], size: usize) -> f32 {
        let samples: Vec<_> = a
            .iter()
            .zip(b)
            .enumerate()
            .filter(|(index, _)| sphere_mask(size, *index))
            .map(|(_, (&a, &b))| (a, b))
            .collect();
        let mean_a = samples.iter().map(|sample| sample.0).sum::<f32>() / samples.len() as f32;
        let mean_b = samples.iter().map(|sample| sample.1).sum::<f32>() / samples.len() as f32;
        let covariance = samples
            .iter()
            .map(|sample| (sample.0 - mean_a) * (sample.1 - mean_b))
            .sum::<f32>();
        let variance_a = samples
            .iter()
            .map(|sample| (sample.0 - mean_a).powi(2))
            .sum::<f32>();
        let variance_b = samples
            .iter()
            .map(|sample| (sample.1 - mean_b).powi(2))
            .sum::<f32>();
        covariance / (variance_a * variance_b).sqrt().max(f32::EPSILON)
    }

    fn edge_energy(values: &[f32], size: usize) -> f32 {
        let mut energy = 0.0;
        let mut count = 0;
        for y in 1..size - 1 {
            for x in 1..size - 1 {
                let index = y * size + x;
                if sphere_mask(size, index) {
                    energy += (values[index + 1] - values[index - 1]).abs()
                        + (values[index + size] - values[index - size]).abs();
                    count += 1;
                }
            }
        }
        energy / count as f32
    }

    fn source_support(
        mass: &[Vec<f32>; 6],
        channel: usize,
        size: usize,
        resolution: usize,
    ) -> Vec<bool> {
        let face_pixel = |direction: [f32; 3]| {
            let (axis, value) = direction
                .iter()
                .enumerate()
                .max_by(|(_, a), (_, b)| a.abs().total_cmp(&b.abs()))
                .map(|(axis, value)| (axis, *value))
                .unwrap();
            let (face, s, t) = match (axis, value.is_sign_positive()) {
                (0, true) => (0, -direction[2] / value, -direction[1] / value),
                (0, false) => (1, direction[2] / -value, -direction[1] / -value),
                (1, true) => (2, direction[0] / value, direction[2] / value),
                (1, false) => (3, direction[0] / -value, -direction[2] / -value),
                (2, true) => (4, direction[0] / value, -direction[1] / value),
                (2, false) => (5, -direction[0] / -value, -direction[1] / -value),
                _ => unreachable!(),
            };
            let x =
                (((s + 1.0) * 0.5 * (resolution - 1) as f32).round() as usize).min(resolution - 1);
            let y =
                (((t + 1.0) * 0.5 * (resolution - 1) as f32).round() as usize).min(resolution - 1);
            (face, x, y)
        };
        (0..size * size)
            .map(|index| {
                if !sphere_mask(size, index) {
                    return false;
                }
                let x = index % size;
                let y = index / size;
                let ndc_x = ((x as f32 + 0.5) / size as f32 - 0.5) * 2.0 / 0.85;
                let ndc_y = ((y as f32 + 0.5) / size as f32 - 0.5) * 2.0 / 0.85;
                let direction = [ndc_x, ndc_y, (1.0 - ndc_x * ndc_x - ndc_y * ndc_y).sqrt()];
                let (face, x, y) = face_pixel(direction);
                (y.saturating_sub(3)..=(y + 3).min(resolution - 1)).any(|sample_y| {
                    (x.saturating_sub(3)..=(x + 3).min(resolution - 1)).any(|sample_x| {
                        mass[face][(sample_y * resolution + sample_x) * 4 + channel] > 0.0
                    })
                })
            })
            .collect()
    }

    fn masked_density_mae(a: &[f32], b: &[f32], mask: &[bool]) -> f32 {
        let (sum, count) = a
            .iter()
            .zip(b)
            .zip(mask)
            .filter(|(_, supported)| **supported)
            .fold((0.0, 0usize), |(sum, count), ((a, b), _)| {
                (sum + (a - b).abs(), count + 1)
            });
        sum / count.max(1) as f32
    }

    fn masked_edge_energy(values: &[f32], mask: &[bool], size: usize) -> f32 {
        let mut energy = 0.0;
        let mut count = 0;
        for y in 1..size - 1 {
            for x in 1..size - 1 {
                let index = y * size + x;
                if mask[index]
                    && mask[index + 1]
                    && mask[index - 1]
                    && mask[index + size]
                    && mask[index - size]
                {
                    energy += (values[index + 1] - values[index - 1]).abs()
                        + (values[index + size] - values[index - size]).abs();
                    count += 1;
                }
            }
        }
        energy / count.max(1) as f32
    }

    fn masked_centroid(values: &[f32], mask: &[bool], size: usize) -> (f32, f32) {
        let (weight, x_sum, y_sum) = values.iter().zip(mask).enumerate().fold(
            (0.0, 0.0, 0.0),
            |(weight, x_sum, y_sum), (index, (value, supported))| {
                if !*supported {
                    return (weight, x_sum, y_sum);
                }
                let x = (index % size) as f32;
                let y = (index / size) as f32;
                (weight + value, x_sum + x * value, y_sum + y * value)
            },
        );
        (
            x_sum / weight.max(f32::EPSILON),
            y_sum / weight.max(f32::EPSILON),
        )
    }

    #[derive(Debug)]
    struct LocalDetailMetrics {
        anisotropy_median: f32,
        axis_median_degrees: f32,
        axis_p90_degrees: f32,
        curvature_p95_degrees: f32,
        closed_winding_fraction: f32,
        autocorrelation: f32,
    }

    fn axis_delta(left: f32, right: f32) -> f32 {
        let delta = (left - right).abs().rem_euclid(std::f32::consts::PI);
        delta.min(std::f32::consts::PI - delta)
    }

    fn local_detail_metrics(values: &[f32], mask: &[bool], size: usize) -> LocalDetailMetrics {
        const RADIUS: usize = 12;
        let mut patches = Vec::new();
        for y in (RADIUS..size - RADIUS).step_by(RADIUS) {
            for x in (RADIUS..size - RADIUS).step_by(RADIUS) {
                let mut tensor = [0.0; 3];
                let mut valid = true;
                for sample_y in y - RADIUS..=y + RADIUS {
                    for sample_x in x - RADIUS..=x + RADIUS {
                        let index = sample_y * size + sample_x;
                        if !mask[index]
                            || sample_x == 0
                            || sample_x + 1 == size
                            || sample_y == 0
                            || sample_y + 1 == size
                        {
                            valid = false;
                            break;
                        }
                        let dx = values[index + 1] - values[index - 1];
                        let dy = values[index + size] - values[index - size];
                        tensor[0] += dx * dx;
                        tensor[1] += dx * dy;
                        tensor[2] += dy * dy;
                    }
                    if !valid {
                        break;
                    }
                }
                if valid {
                    patches.push((
                        0.5 * (2.0 * tensor[1]).atan2(tensor[0] - tensor[2]),
                        ((tensor[0] - tensor[2]).powi(2) + 4.0 * tensor[1] * tensor[1]).sqrt()
                            / (tensor[0] + tensor[2]).max(f32::EPSILON),
                    ));
                }
            }
        }
        let reference = patches.iter().fold([0.0; 2], |sum, (angle, anisotropy)| {
            [
                sum[0] + anisotropy * (2.0 * angle).cos(),
                sum[1] + anisotropy * (2.0 * angle).sin(),
            ]
        });
        let reference = 0.5 * reference[1].atan2(reference[0]);
        let mut anisotropy: Vec<_> = patches.iter().map(|(_, value)| *value).collect();
        let mut axes: Vec<_> = patches
            .iter()
            .map(|(angle, _)| axis_delta(*angle, reference).to_degrees())
            .collect();
        let mut curvature = Vec::new();
        for pair in patches.windows(2) {
            curvature.push(axis_delta(pair[0].0, pair[1].0).to_degrees());
        }
        let mut closed = 0usize;
        let mut windows = 0usize;
        for y in RADIUS..size - RADIUS {
            for x in RADIUS..size - RADIUS {
                let ring = [
                    (x - RADIUS, y - RADIUS),
                    (x, y - RADIUS),
                    (x + RADIUS, y - RADIUS),
                    (x + RADIUS, y),
                    (x + RADIUS, y + RADIUS),
                    (x, y + RADIUS),
                    (x - RADIUS, y + RADIUS),
                    (x - RADIUS, y),
                ];
                let gradients: Option<Vec<_>> = ring
                    .into_iter()
                    .map(|(sample_x, sample_y)| {
                        let index = sample_y * size + sample_x;
                        mask[index].then(|| {
                            (values[index + 1] - values[index - 1])
                                .atan2(values[index + size] - values[index - size])
                        })
                    })
                    .collect();
                let Some(gradients) = gradients else { continue };
                let winding: f32 = gradients
                    .iter()
                    .zip(gradients.iter().cycle().skip(1))
                    .take(gradients.len())
                    .map(|(a, b)| {
                        (b - a + std::f32::consts::PI).rem_euclid(std::f32::consts::TAU)
                            - std::f32::consts::PI
                    })
                    .sum();
                windows += 1;
                closed += usize::from(winding.abs() >= std::f32::consts::PI);
            }
        }
        let mut correlation = Vec::new();
        for y in 1..size - 1 {
            for x in 1..size - 1 {
                let index = y * size + x;
                if mask[index] && mask[index + 1] && mask[index + size] {
                    correlation.push((
                        values[index],
                        (values[index + 1] + values[index + size]) * 0.5,
                    ));
                }
            }
        }
        let mean = |index: usize| {
            correlation
                .iter()
                .map(|pair| [pair.0, pair.1][index])
                .sum::<f32>()
                / correlation.len().max(1) as f32
        };
        let mean_a = mean(0);
        let mean_b = mean(1);
        let covariance = correlation
            .iter()
            .map(|(a, b)| (a - mean_a) * (b - mean_b))
            .sum::<f32>();
        let variance_a = correlation
            .iter()
            .map(|(a, _)| (a - mean_a).powi(2))
            .sum::<f32>();
        let variance_b = correlation
            .iter()
            .map(|(_, b)| (b - mean_b).powi(2))
            .sum::<f32>();
        let percentile = |values: &mut Vec<f32>, percent: f32| {
            values.sort_by(f32::total_cmp);
            values[((values.len().saturating_sub(1) as f32 * percent).round() as usize)
                .min(values.len().saturating_sub(1))]
        };
        LocalDetailMetrics {
            anisotropy_median: percentile(&mut anisotropy, 0.50),
            axis_median_degrees: percentile(&mut axes, 0.50),
            axis_p90_degrees: percentile(&mut axes, 0.90),
            curvature_p95_degrees: percentile(&mut curvature, 0.95),
            closed_winding_fraction: closed as f32 / windows.max(1) as f32,
            autocorrelation: covariance / (variance_a * variance_b).sqrt().max(f32::EPSILON),
        }
    }

    fn centroid(values: &[f32], size: usize) -> (f32, f32) {
        let (weight, x_sum, y_sum) = values.iter().enumerate().fold(
            (0.0, 0.0, 0.0),
            |(weight, x_sum, y_sum), (index, value)| {
                if !sphere_mask(size, index) || *value <= 0.05 {
                    return (weight, x_sum, y_sum);
                }
                let x = (index % size) as f32;
                let y = (index / size) as f32;
                (weight + value, x_sum + x * value, y_sum + y * value)
            },
        );
        (
            x_sum / weight.max(f32::EPSILON),
            y_sum / weight.max(f32::EPSILON),
        )
    }

    #[test]
    fn cloud_renderer_preserves_weather_without_seeded_opacity_texture() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let detail_on = PreviewRenderer::new_with_cloud_detail(&gpu, 1.0);
        let detail_off = PreviewRenderer::new_with_cloud_detail(&gpu, 0.0);
        let resolution = 64;
        let size = 128usize;
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![0.0; (resolution * resolution) as usize]),
            resolution,
        };
        let terrain_view = detail_on.upload_terrain(&gpu, &terrain);
        let (mass, geometry) = contour_fixture(resolution);
        let mass_view = detail_on.upload_cubemap_rgba16(&gpu, &mass, resolution);
        let geometry_view = detail_on.upload_cubemap_rgba16(&gpu, &geometry, resolution);
        let zero_mass = std::array::from_fn(|_| vec![0.0; (resolution * resolution * 4) as usize]);
        let zero_mass_view = detail_on.upload_cubemap_rgba16(&gpu, &zero_mass, resolution);
        let mut settings = uniforms();
        settings.view_mode = 9;
        settings.show_clouds = 1.0;
        settings.cloud_coverage = 1.0;
        // Legacy presentation controls must not introduce another density field.
        settings.cloud_advection = 1.0;
        // Keep the optical-depth readback below sRGB8 saturation after the
        // extinction calibration (3.0 * 0.4 = the original 1.2 reference).
        settings.cloud_opacity = 0.4;

        let render = |renderer: &PreviewRenderer, seed, mass_view, render_size| {
            let settings = PreviewUniforms {
                cloud_seed: seed,
                ..settings
            };
            renderer.render(
                &gpu,
                &settings,
                &terrain_view,
                None,
                Some((mass_view, &geometry_view)),
                render_size,
            )
        };
        let leaked = render(&detail_on, u32::MAX, &zero_mass_view, size as u32);
        assert!(
            leaked
                .chunks_exact(4)
                .enumerate()
                .all(|(index, pixel)| { !sphere_mask(size, index) || pixel[0..3] == [0, 0, 0] }),
            "detail must not create density outside authored weather mass"
        );

        let coarse = density_values(&render(&detail_off, 42, &mass_view, size as u32));
        let occupied = |values: &[f32]| {
            values
                .iter()
                .enumerate()
                .filter(|(index, value)| sphere_mask(size, *index) && **value > 0.05)
                .count()
        };
        let coarse_energy = edge_energy(&coarse, size);
        let coarse_centroid = centroid(&coarse, size);
        for seed in [7, 19, 37, 73, 101, 211, 509, 997] {
            let detailed = density_values(&render(&detail_on, seed, &mass_view, size as u32));
            let blurred_correlation = correlation(
                &box_blur(&coarse, size, 4),
                &box_blur(&detailed, size, 4),
                size,
            );
            let occupied_ratio = occupied(&detailed) as f32 / occupied(&coarse) as f32;
            let detailed_centroid = centroid(&detailed, size);
            let centroid_drift = ((detailed_centroid.0 - coarse_centroid.0).powi(2)
                + (detailed_centroid.1 - coarse_centroid.1).powi(2))
            .sqrt()
                / size as f32;
            let detailed_energy = edge_energy(&detailed, size);
            let isolated = detailed
                .iter()
                .enumerate()
                .filter(|(index, value)| {
                    if **value <= 0.05 || !sphere_mask(size, *index) {
                        return false;
                    }
                    let x = *index % size;
                    let y = *index / size;
                    x > 0
                        && x + 1 < size
                        && y > 0
                        && y + 1 < size
                        && (y - 1..=y + 1).all(|sample_y| {
                            (x - 1..=x + 1).all(|sample_x| {
                                sample_x == x && sample_y == y
                                    || detailed[sample_y * size + sample_x] <= 0.05
                            })
                        })
                })
                .count();
            let (coarse_dense_sum, detailed_dense_sum, dense_count) = coarse
                .iter()
                .zip(&detailed)
                .filter(|(coarse, _)| optical_depth(**coarse) > 0.6)
                .map(|(coarse, detailed)| (optical_depth(*coarse), optical_depth(*detailed)))
                .fold(
                    (0.0, 0.0, 0usize),
                    |(coarse_sum, detailed_sum, count), (coarse, detailed)| {
                        (coarse_sum + coarse, detailed_sum + detailed, count + 1)
                    },
                );
            let dense_mean = coarse_dense_sum / dense_count.max(1) as f32;
            let detailed_dense_mean = detailed_dense_sum / dense_count.max(1) as f32;
            let dense_drift =
                (dense_mean - detailed_dense_mean).abs() / dense_mean.max(f32::EPSILON);
            let (core_residual_sq, core_count, fringe_residual_sq, fringe_count) = coarse
                .iter()
                .zip(&detailed)
                .fold((0.0, 0usize, 0.0, 0usize), |metrics, (coarse, detailed)| {
                    let residual = optical_depth(*coarse) - optical_depth(*detailed);
                    if optical_depth(*coarse) > 0.6 {
                        (
                            metrics.0 + residual * residual,
                            metrics.1 + 1,
                            metrics.2,
                            metrics.3,
                        )
                    } else if *coarse > 0.05 {
                        (
                            metrics.0,
                            metrics.1,
                            metrics.2 + residual * residual,
                            metrics.3 + 1,
                        )
                    } else {
                        metrics
                    }
                });
            let core_rms = (core_residual_sq / core_count.max(1) as f32).sqrt();
            let fringe_rms = (fringe_residual_sq / fringe_count.max(1) as f32).sqrt();
            println!(
                "cloud contour metrics seed={seed}: correlation={blurred_correlation:.4}, occupied={occupied_ratio:.4}, centroid={centroid_drift:.4}, edge={coarse_energy:.5}->{detailed_energy:.5}, isolated={isolated}, dense_tau_mean={dense_mean:.4}->{detailed_dense_mean:.4}, dense_tau_drift={dense_drift:.4}, core_tau_rms={core_rms:.4}, fringe_tau_rms={fringe_rms:.4}"
            );
            assert!(
                blurred_correlation >= 0.95,
                "seed={seed}: coarse systems changed"
            );
            assert!(
                (0.95..=1.05).contains(&occupied_ratio),
                "seed={seed}: occupied={occupied_ratio}"
            );
            let edge_ratio = detailed_energy / coarse_energy.max(f32::EPSILON);
            assert!(
                (0.95..=1.25).contains(&edge_ratio),
                "seed={seed}: edge ratio={edge_ratio}"
            );
            assert!(
                isolated == 0,
                "seed={seed}: detail created one-pixel speckle"
            );
            assert!(
                dense_drift <= 0.05,
                "seed={seed}: dense cores drifted by {dense_drift}"
            );
            assert!(
                core_rms <= 0.25,
                "seed={seed}: core optical-depth RMS={core_rms}"
            );
            assert!(
                centroid_drift < 0.05,
                "seed={seed}: centroid drifted by {centroid_drift}"
            );
            assert!(
                fringe_rms == 0.0 && core_rms == 0.0,
                "seed={seed}: renderer added texture to transported mass"
            );
        }

        if let Ok(output_dir) = std::env::var("CLOUD_CONTOUR_OUTPUT_DIR") {
            std::fs::create_dir_all(&output_dir).expect("create contour output directory");
            let render_size = 512;
            for seed in [7, 19, 37, 73, 101, 211, 509, 997] {
                let close_settings = PreviewUniforms {
                    cloud_seed: seed,
                    zoom: 1.55,
                    ..settings
                };
                let render_close = |renderer: &PreviewRenderer| {
                    renderer.render(
                        &gpu,
                        &close_settings,
                        &terrain_view,
                        None,
                        Some((&mass_view, &geometry_view)),
                        render_size,
                    )
                };
                let before = render_close(&detail_off);
                let after = render_close(&detail_on);
                let mut comparison = Vec::with_capacity((render_size * render_size * 8) as usize);
                for row in 0..render_size as usize {
                    let start = row * render_size as usize * 4;
                    let end = start + render_size as usize * 4;
                    comparison.extend_from_slice(&before[start..end]);
                    comparison.extend_from_slice(&after[start..end]);
                }
                image::save_buffer(
                    std::path::Path::new(&output_dir)
                        .join(format!("cloud_contours_seed_{seed}_before_after.png")),
                    &comparison,
                    render_size * 2,
                    render_size,
                    image::ColorType::Rgba8,
                )
                .expect("save contour comparison");
            }
        }

        let high_seed_outputs: Vec<_> = [(1u32 << 24) + 1, 714_003_000, u32::MAX]
            .map(|seed| {
                let first = render(&detail_on, seed, &mass_view, size as u32);
                assert_eq!(
                    first,
                    render(&detail_on, seed, &mass_view, size as u32),
                    "seed={seed}"
                );
                first
            })
            .into_iter()
            .collect();
        assert!(
            high_seed_outputs.windows(2).all(|pair| pair[0] == pair[1]),
            "cloud seed must change formation, not add a rendering texture"
        );
    }

    fn uniform_deck_renders(
        gpu: &GpuContext,
        renderer: &PreviewRenderer,
        column: [f32; 4],
        settings: &PreviewUniforms,
        size: usize,
    ) -> (Vec<f32>, Vec<f32>) {
        let resolution = 16;
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![-0.2; 16 * 16]),
            resolution,
        };
        let height = renderer.upload_terrain(gpu, &terrain);
        let geometry =
            std::array::from_fn(|_| (0..16 * 16).flat_map(|_| [1.0, 3.0, 7.0, 12.0]).collect());
        let geometry = renderer.upload_cubemap_rgba16(gpu, &geometry, resolution);
        let mass = std::array::from_fn(|_| (0..16 * 16).flat_map(|_| column).collect());
        let mass = renderer.upload_cubemap_rgba16(gpu, &mass, resolution);
        let render = |cloud_detail| {
            density_values(&renderer.render(
                gpu,
                &PreviewUniforms {
                    cloud_detail,
                    ..*settings
                },
                &height,
                None,
                Some((&mass, &geometry)),
                size as u32,
            ))
        };
        (render(0.0), render(1.0))
    }

    fn deck_center(size: usize) -> impl Iterator<Item = usize> {
        (size / 4..3 * size / 4)
            .flat_map(move |y| (size / 4..3 * size / 4).map(move |x| y * size + x))
    }

    #[test]
    fn thin_cloud_lift_raises_thin_columns_and_leaves_thick_decks_and_clear_sky() {
        let gpu = GpuContext::new().unwrap();
        let renderer = PreviewRenderer::new(&gpu);
        let size = 64usize;
        let settings = PreviewUniforms {
            view_mode: 9,
            show_clouds: 1.0,
            cloud_coverage: 1.0,
            ..uniforms()
        };
        let lifted = PreviewUniforms {
            cloud_thin_lift: 1.0,
            ..settings
        };
        // Mean optical depth over the deck centre, solver field (detail 0).
        let depth = |column, settings: &PreviewUniforms| {
            let (field, _) = uniform_deck_renders(&gpu, &renderer, column, settings, size);
            let center = deck_center(size).collect::<Vec<_>>();
            center.iter().map(|&i| optical_depth(field[i])).sum::<f32>() / center.len() as f32
        };
        let thin = [0.02, 0.0, 0.0, 0.02];
        let thin_ratio = depth(thin, &lifted) / depth(thin, &settings);
        assert!(thin_ratio > 1.8, "thin cloud barely lifted ({thin_ratio})");
        let thick = [0.4, 0.3, 0.0, 1.0];
        let thick_ratio = depth(thick, &lifted) / depth(thick, &settings);
        assert!(
            (1.0..1.01).contains(&thick_ratio),
            "thick deck changed ({thick_ratio})"
        );
        assert_eq!(depth([0.0; 4], &lifted), 0.0, "clear sky gained cloud");
    }

    #[test]
    fn cloud_detail_does_not_turn_uniform_decks_into_noise_masks() {
        let gpu = GpuContext::new().unwrap();
        let renderer = PreviewRenderer::new(&gpu);
        let size = 128usize;
        // A saturated white byte cannot measure small optical-depth drift, so
        // each layer's opacity keeps its deck mid-gray in the readback.
        for (channel, cloud_opacity) in [0.4, 0.12, 1.0].into_iter().enumerate() {
            let settings = PreviewUniforms {
                view_mode: 9,
                show_clouds: 1.0,
                cloud_advection: 1.0,
                cloud_coverage: 1.0,
                cloud_opacity,
                ..uniforms()
            };
            let mut column = [0.0; 4];
            column[channel] = 0.8;
            column[3] = if channel < 2 { 0.8 } else { 0.0 };
            let (reference, candidate) =
                uniform_deck_renders(&gpu, &renderer, column, &settings, size);
            // Detail rescales a thick deck's optical depth as a whole; it may
            // ripple it slightly but must not punch holes or texture it.
            let mut ratios = deck_center(size)
                .map(|i| {
                    let before = optical_depth(reference[i]);
                    let after = optical_depth(candidate[i]);
                    assert!(before > 0.01 && after > 0.01, "no punched-out core holes");
                    after / before
                })
                .collect::<Vec<_>>();
            ratios.sort_by(f32::total_cmp);
            let median = ratios[ratios.len() / 2];
            let max_relative_change = ratios
                .iter()
                .map(|ratio| (ratio / median - 1.0).abs())
                .fold(0.0_f32, f32::max);
            assert!(
                max_relative_change < 0.06,
                "layer {channel}: renderer textured a uniform deck ({max_relative_change})"
            );
        }
    }

    #[test]
    fn cloud_detail_breaks_thin_uniform_veils_into_cloud_and_clear_sky() {
        let gpu = GpuContext::new().unwrap();
        let renderer = PreviewRenderer::new(&gpu);
        let size = 128usize;
        let settings = PreviewUniforms {
            view_mode: 9,
            show_clouds: 1.0,
            cloud_coverage: 1.0,
            ..uniforms()
        };
        let (reference, candidate) =
            uniform_deck_renders(&gpu, &renderer, [0.04, 0.0, 0.0, 0.04], &settings, size);
        let center = deck_center(size).collect::<Vec<_>>();
        let mut depths = Vec::with_capacity(center.len());
        for &i in &center {
            assert!(
                optical_depth(reference[i]) > 0.005,
                "solver veil must cover the deck"
            );
            depths.push(optical_depth(candidate[i]));
        }
        let mut sorted = depths.clone();
        sorted.sort_by(f32::total_cmp);
        let peak = sorted[sorted.len() * 95 / 100];
        assert!(peak > 0.0, "thin veil vanished entirely");
        let clear = depths.iter().filter(|&&d| d < 0.25 * peak).count();
        let cloud = depths.iter().filter(|&&d| d > 0.5 * peak).count();
        // A thin column is a field of broken cloud, not a uniform haze: some
        // sky clears while much of the veil survives as cloud.
        let clear = clear as f32 / center.len() as f32;
        let cloud = cloud as f32 / center.len() as f32;
        assert!(clear > 0.03, "thin veil kept no clear sky ({clear})");
        assert!(cloud > 0.2, "thin veil kept too little cloud ({cloud})");
    }

    #[test]
    fn cloud_detail_adds_no_cloud_or_shadow_to_clear_sky_and_ignores_cloud_seed() {
        let gpu = GpuContext::new().unwrap();
        let renderer = PreviewRenderer::new(&gpu);
        let resolution = 64;
        let size = 128usize;
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![0.2; (resolution * resolution) as usize]),
            resolution,
        };
        let terrain_view = renderer.upload_terrain(&gpu, &terrain);
        let (mass, geometry) = contour_fixture(resolution);
        let mass_view = renderer.upload_cubemap_rgba16(&gpu, &mass, resolution);
        let geometry_view = renderer.upload_cubemap_rgba16(&gpu, &geometry, resolution);
        let zero_mass = std::array::from_fn(|_| vec![0.0; (resolution * resolution * 4) as usize]);
        let zero_mass_view = renderer.upload_cubemap_rgba16(&gpu, &zero_mass, resolution);
        let settings = PreviewUniforms {
            show_clouds: 1.0,
            show_cloud_shadows: 1.0,
            cloud_coverage: 1.0,
            cloud_advection: 1.0,
            atmosphere_density: 1.0,
            cloud_detail: 1.0,
            ..uniforms()
        };
        let render = |settings: &PreviewUniforms, mass_view| {
            renderer.render(
                &gpu,
                settings,
                &terrain_view,
                None,
                Some((mass_view, &geometry_view)),
                size as u32,
            )
        };
        let density = render(
            &PreviewUniforms {
                view_mode: 9,
                ..settings
            },
            &zero_mass_view,
        );
        assert!(
            density
                .chunks_exact(4)
                .enumerate()
                .all(|(index, pixel)| !sphere_mask(size, index) || pixel[0..3] == [0, 0, 0]),
            "detail created density outside weather mass"
        );
        assert_eq!(
            render(&settings, &zero_mass_view),
            render(
                &PreviewUniforms {
                    cloud_detail: 0.0,
                    ..settings
                },
                &zero_mass_view,
            ),
            "detail changed a cloudless planet (skylight or surface shadow leak)"
        );
        // The billow pattern belongs to the planet, not the cloud seed: the
        // same weather renders identically whatever seed the controls carry.
        let reference = render(&settings, &mass_view);
        for cloud_seed in [7, 9001, u32::MAX] {
            assert_eq!(
                render(
                    &PreviewUniforms {
                        cloud_seed,
                        ..settings
                    },
                    &mass_view,
                ),
                reference,
                "cloud seed {cloud_seed} changed the detailed render"
            );
        }
        assert_ne!(
            reference,
            render(
                &PreviewUniforms {
                    cloud_detail: 0.0,
                    ..settings
                },
                &mass_view,
            ),
            "detail must change cloudy weather"
        );
    }

    #[test]
    fn captured_image_shows_what_the_preview_renders() {
        let gpu = Arc::new(GpuContext::new().expect("GPU context"));
        let renderer = PreviewRenderer::new(&gpu);
        let resolution = 32;
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![-0.5; (resolution * resolution) as usize]),
            resolution,
        };
        let terrain_view = renderer.upload_terrain(&gpu, &terrain);
        // 100 pixels: rows need padding in the readback buffer.
        let size = 100;
        let rendered = renderer.render(&gpu, &uniforms(), &terrain_view, None, None, size);
        let captured = pollster::block_on(renderer.capture(
            &gpu,
            &uniforms(),
            &terrain_view,
            None,
            None,
            size,
        ))
        .expect("capture reads back");

        assert_eq!(captured.len(), (size * size * 4) as usize);
        assert!(captured.iter().any(|&value| value > 100), "image is black");
        for (index, (a, b)) in rendered.iter().zip(&captured).enumerate() {
            assert!(a.abs_diff(*b) <= 1, "byte {index}: {a} vs {b}");
        }
    }

    #[test]
    fn cloud_synthesis_restructures_the_preview_and_strength_zero_is_exact() {
        use crate::cloud_synthesis::weather_systems;
        use crate::weather::WeatherSnapshot;
        let gpu = GpuContext::new().unwrap();
        let renderer = PreviewRenderer::new(&gpu);
        let resolution = 32;
        let size = 128usize;
        // An ocean planet with a thin uniform low deck from the solver.
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![-0.5; (resolution * resolution) as usize]),
            resolution,
        };
        let terrain_view = renderer.upload_terrain(&gpu, &terrain);
        let mass = std::array::from_fn(|_| {
            (0..resolution * resolution)
                .flat_map(|_| [0.06, 0.0, 0.01, 0.06])
                .collect()
        });
        let geometry = std::array::from_fn(|_| {
            (0..resolution * resolution)
                .flat_map(|_| [0.6, 1.6, 4.0, 11.0])
                .collect()
        });
        let mass_view = renderer.upload_cubemap_rgba16(&gpu, &mass, resolution);
        let geometry_view = renderer.upload_cubemap_rgba16(&gpu, &geometry, resolution);
        let settings = PreviewUniforms {
            view_mode: 9,
            show_clouds: 1.0,
            cloud_coverage: 0.5,
            cloud_detail: 1.0,
            ..uniforms()
        };
        let render = || {
            renderer.render(
                &gpu,
                &settings,
                &terrain_view,
                None,
                Some((&mass_view, &geometry_view)),
                size as u32,
            )
        };
        let snapshot = WeatherSnapshot {
            seed: settings.cloud_seed,
            coverage: settings.cloud_coverage,
            moisture: 1.0,
            axial_tilt_rad: settings.axial_tilt_rad,
            base_temp_c: settings.base_temp_c,
            ocean_level: settings.ocean_level,
            ..WeatherSnapshot::default()
        };
        let solver = render();
        renderer.upload_cloud_synthesis(&gpu, &weather_systems(&snapshot, 0.0, |_| true));
        assert_eq!(
            render(),
            solver,
            "strength 0 must render the solver field exactly"
        );

        renderer.upload_cloud_synthesis(&gpu, &weather_systems(&snapshot, 1.0, |_| true));
        let synthesized = render();
        assert_ne!(synthesized, solver);
        // The solver's uniform veil becomes clear sky and dense cloud.
        let densities: Vec<u8> = synthesized
            .chunks_exact(4)
            .enumerate()
            .filter(|(index, _)| sphere_mask(size, *index))
            .map(|(_, pixel)| pixel[0])
            .collect();
        let share = |test: fn(u8) -> bool| {
            densities.iter().filter(|&&d| test(d)).count() as f32 / densities.len() as f32
        };
        let clear = share(|d| d < 10);
        let dense = share(|d| d > 200);
        assert!(clear > 0.1, "clear share {clear}");
        assert!(dense > 0.05, "dense share {dense}");

        // No moisture, no synthesized cloud.
        let dry = WeatherSnapshot {
            moisture: 0.0,
            ..snapshot
        };
        renderer.upload_cloud_synthesis(&gpu, &weather_systems(&dry, 1.0, |_| true));
        assert!(
            render()
                .chunks_exact(4)
                .enumerate()
                .all(|(index, pixel)| !sphere_mask(size, index) || pixel[0..3] == [0, 0, 0]),
            "a dry planet must stay clear"
        );
    }

    #[test]
    fn cloud_height_filter_does_not_turn_tiny_cirrus_into_altitude_spikes() {
        let gpu = GpuContext::new().unwrap();
        let renderer = PreviewRenderer::new(&gpu);
        let resolution = 16;
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![-0.2; 256]),
            resolution,
        };
        let terrain = renderer.upload_terrain(&gpu, &terrain);
        let mass = std::array::from_fn(|_| {
            (0..256)
                .flat_map(|i| {
                    if (i / 16 / 2 + i % 16 / 2) % 2 == 0 {
                        [0.3, 0.0, 0.0, 0.3]
                    } else {
                        [0.0, 0.0, 0.000001, 0.000001]
                    }
                })
                .collect()
        });
        let geometry =
            std::array::from_fn(|_| (0..256).flat_map(|_| [1.0, 3.0, 7.0, 16.0]).collect());
        let mass = renderer.upload_cubemap_rgba16(&gpu, &mass, resolution);
        let geometry = renderer.upload_cubemap_rgba16(&gpu, &geometry, resolution);
        let settings = PreviewUniforms {
            view_mode: 21,
            cloud_coverage: 1.0,
            ..uniforms()
        };
        let image = renderer.render(
            &gpu,
            &settings,
            &terrain,
            None,
            Some((&mass, &geometry)),
            256,
        );
        let mut min = u8::MAX;
        let mut max = 0;
        for y in 96..160 {
            for x in 96..160 {
                let value = image[(y * 256 + x) * 4];
                min = min.min(value);
                max = max.max(value);
            }
        }
        assert!(max < 120, "near-empty cirrus raised cloud height: {max}");
        assert!(max - min <= 3, "source grid remains visible: {min}..{max}");
    }

    #[test]
    fn cloud_texture_views_show_density_and_altitude_without_display_controls() {
        let gpu = GpuContext::new().unwrap();
        let renderer = PreviewRenderer::new(&gpu);
        let resolution = 16;
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![-0.2; 256]),
            resolution,
        };
        let terrain = renderer.upload_terrain(&gpu, &terrain);
        let render = |mode, density, base, top, visible| {
            let mass = std::array::from_fn(|_| {
                (0..256)
                    .flat_map(|_| [density, 0.0, 0.0, density])
                    .collect()
            });
            let geometry =
                std::array::from_fn(|_| (0..256).flat_map(|_| [base, top, top, top]).collect());
            let mass = renderer.upload_cubemap_rgba16(&gpu, &mass, resolution);
            let geometry = renderer.upload_cubemap_rgba16(&gpu, &geometry, resolution);
            renderer.render(
                &gpu,
                &PreviewUniforms {
                    view_mode: mode,
                    cloud_coverage: 1.0,
                    show_clouds: visible,
                    cloud_opacity: visible,
                    ..uniforms()
                },
                &terrain,
                None,
                Some((&mass, &geometry)),
                64,
            )
        };
        let center = |pixels: &[u8]| pixels[(32 * 64 + 32) * 4];
        for mode in [20, 21] {
            let empty = render(mode, 0.0, 1.0, 3.0, 1.0);
            assert_eq!(center(&empty), 0);
            let shown = render(mode, 0.3, 1.0, 3.0, 1.0);
            let hidden = render(mode, 0.3, 1.0, 3.0, 0.0);
            assert_eq!(shown, hidden, "map {mode} must ignore display controls");
            assert!(center(&shown) > 0);
        }
        let thin = render(20, 0.1, 1.0, 3.0, 0.0);
        let dense = render(20, 0.6, 1.0, 3.0, 0.0);
        assert!(center(&dense) > center(&thin));
        let low = render(21, 0.3, 1.0, 3.0, 0.0);
        let high = render(21, 0.3, 7.0, 9.0, 0.0);
        assert!(center(&high) > center(&low));
    }

    #[test]
    fn cloud_density_excludes_atmosphere_extinction() {
        let gpu = GpuContext::new().unwrap();
        let renderer = PreviewRenderer::new(&gpu);
        let resolution = 16;
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![-0.2; 16 * 16]),
            resolution,
        };
        let height = renderer.upload_terrain(&gpu, &terrain);
        let geometry =
            std::array::from_fn(|_| (0..16 * 16).flat_map(|_| [1.0, 3.0, 7.0, 12.0]).collect());
        let geometry = renderer.upload_cubemap_rgba16(&gpu, &geometry, resolution);
        let mut settings = PreviewUniforms {
            view_mode: 9,
            show_clouds: 1.0,
            cloud_coverage: 1.0,
            show_atmosphere_layer: 1.0,
            atmosphere_height: 0.015,
            ..uniforms()
        };
        for column in [0.0, 0.3] {
            let mass = std::array::from_fn(|_| {
                (0..16 * 16)
                    .flat_map(|_| [column, 0.0, 0.0, column])
                    .collect()
            });
            let mass = renderer.upload_cubemap_rgba16(&gpu, &mass, resolution);
            settings.atmosphere_density = 0.0;
            let clear_air = renderer.render(
                &gpu,
                &settings,
                &height,
                None,
                Some((&mass, &geometry)),
                128,
            );
            settings.atmosphere_density = 4.0;
            let thick_air = renderer.render(
                &gpu,
                &settings,
                &height,
                None,
                Some((&mass, &geometry)),
                128,
            );
            for index in 0..128 * 128 {
                if sphere_mask(128, index) {
                    assert_eq!(
                        &clear_air[index * 4..index * 4 + 3],
                        &thick_air[index * 4..index * 4 + 3],
                        "air must not change cloud density"
                    );
                    if column == 0.0 {
                        assert_eq!(
                            &thick_air[index * 4..index * 4 + 3],
                            &[0, 0, 0],
                            "empty weather must remain black even with atmosphere enabled"
                        );
                    }
                }
            }
        }
    }

    #[test]
    fn cloud_eight_samples_match_six_and_ten_sample_references() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let resolution = 64;
        let size = 128;
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![0.0; (resolution * resolution) as usize]),
            resolution,
        };
        let reference = PreviewRenderer::new_with_cloud_samples(&gpu, 8);
        let terrain_view = reference.upload_terrain(&gpu, &terrain);
        let (mass, geometry) = contour_fixture(resolution);
        let mass_view = reference.upload_cubemap_rgba16(&gpu, &mass, resolution);
        let geometry_view = reference.upload_cubemap_rgba16(&gpu, &geometry, resolution);
        let settings = PreviewUniforms {
            view_mode: 9,
            show_clouds: 1.0,
            cloud_coverage: 1.0,
            ..uniforms()
        };
        let render = |renderer: &PreviewRenderer| {
            renderer.render(
                &gpu,
                &settings,
                &terrain_view,
                None,
                Some((&mass_view, &geometry_view)),
                size as u32,
            )
        };
        let six = render(&PreviewRenderer::new_with_cloud_samples(&gpu, 6));
        let eight = render(&reference);
        let ten = render(&PreviewRenderer::new_with_cloud_samples(&gpu, 10));
        let six_to_eight = mean_optical_depth_difference(&six, &eight, size);
        let eight_to_ten = mean_optical_depth_difference(&eight, &ten, size);
        println!(
            "cloud sample metrics: 6_to_8_tau_mae={six_to_eight:.4}, 8_to_10_tau_mae={eight_to_ten:.4}"
        );
        // Below ~1e-3 all three counts agree and the two differences are
        // output quantisation, which need not shrink (5.0e-5 -> 6.8e-5).
        assert!(
            eight_to_ten < six_to_eight || eight_to_ten < 1.0e-3,
            "8 samples do not converge toward the 10-sample reference: {six_to_eight} -> {eight_to_ten}"
        );
    }

    #[test]
    fn cloud_low_mass_optical_depth_is_near_linear_and_zero_supported() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let resolution = 32;
        let size = 192usize;
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![0.0; (resolution * resolution) as usize]),
            resolution,
        };
        let renderer = PreviewRenderer::new(&gpu);
        let terrain_view = renderer.upload_terrain(&gpu, &terrain);
        let geometry = std::array::from_fn(|_| {
            (0..resolution * resolution)
                .flat_map(|_| [0.2, 2.2, 2.2, 2.2])
                .collect()
        });
        let render = |mass: &[Vec<f32>; 6]| {
            let mass_view = renderer.upload_cubemap_rgba16(&gpu, mass, resolution);
            let geometry_view = renderer.upload_cubemap_rgba16(&gpu, &geometry, resolution);
            let settings = PreviewUniforms {
                view_mode: 9,
                show_clouds: 1.0,
                cloud_coverage: 1.0,
                planet_radius_km: 500.0,
                ..uniforms()
            };
            density_values(&renderer.render(
                &gpu,
                &settings,
                &terrain_view,
                None,
                Some((&mass_view, &geometry_view)),
                size as u32,
            ))
        };
        let mean_tau = |mass: f32| {
            let mass = std::array::from_fn(|_| {
                (0..resolution * resolution)
                    .flat_map(|_| [mass, 0.0, 0.0, mass])
                    .collect()
            });
            let image = render(&mass);
            let samples: Vec<_> = image
                .into_iter()
                .enumerate()
                .filter(|(index, _)| sphere_mask(size, *index))
                .map(|(_, value)| optical_depth(value))
                .collect();
            percentile(samples, 0.50)
        };
        let zero = std::array::from_fn(|_| vec![0.0; (resolution * resolution * 4) as usize]);
        assert!(
            render(&zero)
                .iter()
                .enumerate()
                .filter(|(index, _)| sphere_mask(size, *index))
                .all(|(_, value)| *value == 0.0)
        );
        let tau_01 = mean_tau(0.01);
        let tau_02 = mean_tau(0.02);
        let tau_04 = mean_tau(0.04);
        let ratio_01_02 = tau_02 / tau_01.max(f32::EPSILON);
        let ratio_02_04 = tau_04 / tau_02.max(f32::EPSILON);
        println!(
            "cloud low-mass optical metrics: tau(0.01)={tau_01:.5}, tau(0.02)={tau_02:.5}, tau(0.04)={tau_04:.5}, ratios={ratio_01_02:.4}/{ratio_02_04:.4}"
        );
        assert!((1.8..=2.2).contains(&ratio_01_02));
        assert!((1.8..=2.2).contains(&ratio_02_04));
    }

    fn layer_profile_oracle(gpu: &GpuContext) -> Vec<f32> {
        let shader_source = format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
            include_str!("shaders/noise.wgsl"),
            include_str!("shaders/climate.wgsl"),
            include_str!("shaders/surface_material.wgsl"),
            concat!(
                include_str!("shaders/rocky.wgsl"),
                "\n",
                include_str!("shaders/giant.wgsl"),
                "\n",
                include_str!("shaders/plate_motion.wgsl"),
                "\n",
                include_str!("shaders/water_edges.wgsl")
            ),
            include_str!("shaders/cloud_density.wgsl"),
            include_str!("shaders/cloud_wind_fallback.wgsl"),
            include_str!("shaders/cloud_synthesis.wgsl"),
            include_str!("shaders/preview_cubemap.wgsl"),
            r#"
@group(1) @binding(0) var<storage, read_write> output: array<f32, 96>;

// Brightness of a smooth regolith globe, per area of its whole disk.
fn regolith_disk(phase_deg: f32) -> f32 {
    let sun = vec3<f32>(sin(radians(phase_deg)), 0.0, cos(radians(phase_deg)));
    var sum = 0.0;
    var count = 0.0;
    for (var i = 0u; i < 4096u; i += 1u) {
        let at = (vec2<f32>(f32(i % 64u), f32(i / 64u)) + 0.5) / 32.0 - 1.0;
        let z2 = 1.0 - dot(at, at);
        if (z2 > 0.0) {
            let n = vec3<f32>(at, sqrt(z2));
            sum += rk_regolith_light(vec3<f32>(0.13), dot(n, sun), n.z, sun.z, 0.0).x;
            count += 1.0;
        }
    }
    return sum / count;
}

@compute @workgroup_size(1)
fn layer_profile_oracle() {
    output[24] = regolith_disk(0.0);
    output[25] = regolith_disk(10.0);
    output[26] = regolith_disk(45.0);
    output[27] = regolith_disk(90.0);
    output[28] = regolith_disk(120.0);
    let moon = vec3<f32>(0.13);
    output[29] = rk_regolith_light(moon, 1.0, 1.0, 1.0, 0.0).x;
    output[30] = rk_regolith_light(moon, 0.3, 0.3, 1.0, 0.0).x;
    output[31] = rk_regolith_light(vec3<f32>(0.6), 1.0, 1.0, 1.0, 1.0).x;
    output[32] = rk_regolith_light(moon, 0.4, 0.8, 0.6, 0.0).x / 0.4;
    output[33] = rk_regolith_light(moon, 0.8, 0.4, 0.6, 0.0).x / 0.8;
    output[34] = rk_phase_exposure(1.0, 0.0);
    // Unresolved slopes, sun at 85 and viewer at 9 degrees: in line, then askew.
    let away = sin(radians(85.0)) * sin(radians(9.0));
    let across = cos(radians(85.0)) * cos(radians(9.0));
    output[35] = rk_rough(cos(radians(85.0)), cos(radians(9.0)), across + away, 0.4327).z;
    output[36] = rk_rough(cos(radians(85.0)), cos(radians(9.0)), across + away * cos(0.6), 0.4327).z;
    output[0] = layer_profile_segment_mean(vec3<f32>(2.0, 0.0, 0.0), vec3<f32>(3.0, 0.0, 0.0), 1.0, 2.0, 1.0);
    output[1] = layer_profile_segment_mean(vec3<f32>(2.0, 0.0, 0.0), vec3<f32>(2.09, 0.0, 0.0), 1.0, 2.0, 1.0);
    output[2] = layer_profile_segment_mean(vec3<f32>(2.18, 0.0, 0.0), vec3<f32>(2.78, 0.0, 0.0), 1.0, 2.0, 1.0);
    output[3] = layer_profile_segment_mean(vec3<f32>(2.89, 0.0, 0.0), vec3<f32>(3.0, 0.0, 0.0), 1.0, 2.0, 1.0);
    output[4] = layer_profile_segment_mean(vec3<f32>(3.0, 0.0, 0.0), vec3<f32>(2.0, 0.0, 0.0), 1.0, 2.0, 1.0);
    output[5] = layer_profile_segment_mean(vec3<f32>(2.5, 0.0, -1.9974984), vec3<f32>(2.5, 0.0, 1.9974984), 1.0, 2.0, 1.0);
    output[6] = layer_profile_segment_mean(vec3<f32>(2.5, 0.0, 0.0), vec3<f32>(2.5, 0.0, 0.0), 1.0, 2.0, 1.0);
    let pos = vec3<f32>(1.0, 0.0, 0.0);
    output[10] = climate_temperature(pos, 0.0, 0.0, 15.0, 0.0, 0.5, 1.0);
    output[11] = climate_temperature(pos, 0.2, 0.0, 15.0, 0.0, 0.5, 1.0);
    output[12] = climate_temperature(pos, 0.7, 0.5, 15.0, 0.0, 0.5, 1.0);
    output[13] = climate_temperature(pos, -0.5, 0.0, 15.0, 0.0, 0.5, 1.0);
    output[14] = climate_temperature(vec3<f32>(0.0, 1.0, 0.0), 0.0, 0.0, 15.0, 0.0, 0.5, 1.0);
    output[15] = climate_temperature(pos, 0.0, 0.0, 25.0, 0.0, 0.5, 1.0);
    output[16] = ggx_distribution(1.0, 0.1);
    output[17] = ggx_smith_visibility(0.0, 1.0, 0.1);
    let dx = vec2<f32>(0.002, 0.0);
    let dy = vec2<f32>(0.0, 0.002);
    output[18] = cloud_sphere_pixel_footprint(vec2<f32>(0.0), dx, dy);
    output[19] = cloud_sphere_pixel_footprint(vec2<f32>(0.8, 0.0), dx, dy);
    output[20] = cloud_sphere_pixel_footprint(vec2<f32>(0.0, 0.8), dx, dy);
    output[21] = cloud_sphere_pixel_footprint(vec2<f32>(1.0, 0.0), dx, dy);
    output[22] = cloud_sphere_pixel_footprint(vec2<f32>(0.8, 0.0), dx * 0.5, dy * 0.5);
    output[23] = cloud_sphere_pixel_footprint(vec2<f32>(1.01, 0.0), dx, dy);
    output[39] = low_cloud_segment(vec3<f32>(0.0, 0.0, 1.5), vec3<f32>(0.0, 0.0, 3.5), 0.5, 2.5, 1.0) * 2.0;
    output[40] = low_cloud_profile(0.85, 0.5, 2.5);
    output[41] = low_cloud_profile(1.22, 0.5, 2.5);
    output[42] = low_cloud_profile(1.7, 0.5, 2.5);
    let pole = vec3<f32>(0.0, 1.0, 0.0);
    let ice = climate_ice_surface(pole, 0.05, 0.0, 15.0, 0.1, 0.5, 42u, 0.7, 1.0);
    output[52] = ice.coverage;
    output[53] = ice.height;
    output[54] = climate_ice_surface(pole, 0.15, 0.0, 15.0, 0.1, 0.5, 42u, 0.7, 1.0).height;
    output[55] = climate_ice_surface(pole, 0.9, 0.0, 15.0, 0.1, 0.5, 42u, 0.7, 1.0).coverage;
    output[56] = climate_ice_surface(pole, 0.05, 0.0, 15.0, 0.1, 0.5, 42u, 0.0, 1.0).coverage;
    output[57] = climate_ice_surface(pos, 0.05, 0.0, 15.0, 0.1, 0.5, 42u, 0.7, 1.0).coverage;
    output[58] = climate_ice_surface(pole, 0.05, 0.0, 15.0, 0.85, 0.5, 42u, 0.7, 1.0).coverage;
    output[59] = climate_ice_surface(pole, 0.05, 0.0, 15.0, 0.1, 1.0, 42u, 0.7, 1.0).height;
    output[60] = ice.roughness;
    output[61] = climate_ice_surface(pole, -0.2, 0.0, 15.0, 0.1, 0.5, 42u, 0.7, 1.0).height;
    output[62] = climate_frozen_height(pole, -0.2, 0.0, 15.0, 0.1, 0.5, 42u, 0.7, 1.0);
    output[63] = mountain_snow_coverage(0.8, -20.0, 100.0, 0.0);
    output[64] = mountain_snow_coverage(0.8, -20.0, 100.0, 6.0);
    let equator = vec3<f32>(1.0, 0.0, 0.0);
    output[65] = climate_ice_surface(equator, 0.25, 0.0, -22.0, 0.1, 0.5, 42u, 0.2, 1.0).coverage;
    output[66] = climate_ice_surface(equator, 0.25, 0.0, -22.0, 0.1, 0.5, 42u, 0.0, 1.0).coverage;
    output[67] = climate_ice_surface(equator, 0.9, 0.0, -10.0, 0.1, 0.5, 42u, 0.2, 1.0).coverage;
    for (var i = 0u; i < 3u; i += 1u) {
        let bars = array<f32, 3>(0.25, 1.0, 10.0);
        let bar = bars[i];
        let at = 70u + i * 7u;
        output[at] = climate_temperature(pos, 0.0, 0.0, 15.0, 0.0, 0.5, bar);
        output[at + 1u] = climate_temperature(pole, 0.0, 0.0, 15.0, 0.0, 0.5, bar);
        // Lowland and sea at 70 degrees, with little tilt.
        let subpolar = vec3<f32>(0.0, cos(0.449), sin(0.449));
        output[at + 2u] = climate_ice_surface(subpolar, 0.05, 0.0, 15.0, 0.1, 0.5, 42u, 0.7, bar).coverage;
        output[at + 3u] = climate_ice_surface(subpolar, -0.2, 0.0, 15.0, 0.1, 0.5, 42u, 0.7, bar).coverage;
        output[at + 4u] = climate_hadley_edge(1.0, 15.0, bar);
        output[at + 5u] = climate_subpolar_low(1.0, bar);
        output[at + 6u] = climate_water_cycle(bar);
    }
    // Open ocean around the pole, along the edge of the sea ice.
    for (var i = 0u; i < 64u; i += 1u) {
        let angle = f32(i) * 0.0981748;
        let ring = vec3<f32>(0.34 * cos(angle), 0.9404254, 0.34 * sin(angle));
        let here = climate_ice_surface(ring, -0.2, 0.0, 15.0, 0.0, 0.5, 42u, 0.7, 1.0).coverage;
        let other = climate_ice_surface(ring, -0.2, 0.0, 15.0, 0.0, 0.5, 7u, 0.7, 1.0).coverage;
        output[91] += here / 64.0;
        output[92] += other / 64.0;
        output[93] += abs(here - other) / 64.0;
    }
}
"#,
        );
        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("layer profile oracle shader"),
                source: wgpu::ShaderSource::Wgsl(shader_source.into()),
            });
        let pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("layer profile oracle pipeline"),
                layout: None,
                module: &shader,
                entry_point: Some("layer_profile_oracle"),
                compilation_options: Default::default(),
                cache: None,
            });
        let output = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("layer profile oracle output"),
            size: 96 * std::mem::size_of::<f32>() as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("layer profile oracle readback"),
            size: 96 * std::mem::size_of::<f32>() as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let preview_bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("layer profile oracle preview bind group"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[],
        });
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("layer profile oracle bind group"),
            layout: &pipeline.get_bind_group_layout(1),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: output.as_entire_binding(),
            }],
        });
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("layer profile oracle encoder"),
            });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("layer profile oracle pass"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &preview_bind_group, &[]);
            pass.set_bind_group(1, &bind_group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, readback.size());
        gpu.queue.submit(Some(encoder.finish()));
        readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = gpu.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        let values = readback
            .slice(..)
            .get_mapped_range()
            .chunks_exact(4)
            .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
            .take(96)
            .collect();
        readback.unmap();
        values
    }

    fn cloud_sun_path_fragment_oracle(
        gpu: &GpuContext,
        renderer: &PreviewRenderer,
        terrain_view: &wgpu::TextureView,
        mass: &[Vec<f32>; 6],
        geometry: &[Vec<f32>; 6],
        resolution: u32,
    ) -> Vec<f32> {
        let shader_source = format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
            include_str!("shaders/noise.wgsl"),
            include_str!("shaders/climate.wgsl"),
            include_str!("shaders/surface_material.wgsl"),
            concat!(
                include_str!("shaders/rocky.wgsl"),
                "\n",
                include_str!("shaders/giant.wgsl"),
                "\n",
                include_str!("shaders/plate_motion.wgsl"),
                "\n",
                include_str!("shaders/water_edges.wgsl")
            ),
            include_str!("shaders/cloud_density.wgsl"),
            include_str!("shaders/cloud_wind_fallback.wgsl"),
            include_str!("shaders/cloud_synthesis.wgsl"),
            include_str!("shaders/preview_cubemap.wgsl"),
            r#"
@fragment fn cloud_sun_path_oracle(@builtin(position) position: vec4<f32>) -> @location(0) vec4<f32> {
    let index = u32(position.x);
    let geometry = textureSample(weather_geometry_tex, height_sampler, vec3<f32>(0.0, 0.0, 1.0));
    var world_pos = vec3<f32>(0.0, 0.0, 1.04);
    var sun_dir = vec3<f32>(0.0, 0.0, 1.0);
    if (index == 3u) {
        world_pos = vec3<f32>(0.0, 0.0, 1.0); sun_dir = vec3<f32>(0.0, 0.0, -1.0);
    } else if (index == 4u) {
        world_pos = vec3<f32>(0.0, 0.0, 1.03); sun_dir = vec3<f32>(1.0, 0.0, 0.0);
    } else if (index == 5u) {
        world_pos = vec3<f32>(0.0, 0.0, 1.06); sun_dir = vec3<f32>(1.0, 0.0, 0.0);
    } else if (index == 6u) {
        sun_dir = vec3<f32>(1.0, 0.0, 0.0);
    } else if (index == 8u) {
        world_pos = vec3<f32>(0.0, 0.0, 1.0 + geometry.g * 0.5 / 100.0);
    }
    let altitude_km = (length(world_pos) - 1.0) * 100.0;
    let sample = weather_cloud_sample(vec3<f32>(0.0, 0.0, 1.0), altitude_km, 0.0);
    let transmittance = cloud_sun_path_transmittance(world_pos, sun_dir, 100.0, sample);
    return vec4<f32>(transmittance, 0.0, 0.0, 1.0);
}"#,
        );
        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("cloud sun path fragment oracle shader"),
                source: wgpu::ShaderSource::Wgsl(shader_source.into()),
            });
        let pipeline = gpu
            .device
            .create_render_pipeline(&wgpu::RenderPipelineDescriptor {
                label: Some("cloud sun path fragment oracle pipeline"),
                layout: None,
                vertex: wgpu::VertexState {
                    module: &shader,
                    entry_point: Some("vs_main"),
                    buffers: &[],
                    compilation_options: Default::default(),
                },
                fragment: Some(wgpu::FragmentState {
                    module: &shader,
                    entry_point: Some("cloud_sun_path_oracle"),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: wgpu::TextureFormat::Rgba16Float,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                    compilation_options: Default::default(),
                }),
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                multiview: None,
                cache: None,
            });
        let uniform_buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("cloud sun path fragment oracle uniforms"),
                contents: bytemuck::bytes_of(&PreviewUniforms {
                    show_clouds: 1.0,
                    cloud_coverage: 1.0,
                    cloud_opacity: 1.0,
                    planet_radius_km: 100.0,
                    ..uniforms()
                }),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let mass_view = renderer.upload_cubemap_rgba16(gpu, mass, resolution);
        let geometry_view = renderer.upload_cubemap_rgba16(gpu, geometry, resolution);
        let target = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("cloud sun path fragment oracle target"),
            size: wgpu::Extent3d {
                width: 9,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let target_view = target.create_view(&Default::default());
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cloud sun path fragment oracle readback"),
            size: 256,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("cloud sun path fragment oracle bind group"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: uniform_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(terrain_view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&renderer.sampler),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(&mass_view),
                },
                wgpu::BindGroupEntry {
                    binding: 5,
                    resource: wgpu::BindingResource::TextureView(&geometry_view),
                },
            ],
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: Some("cloud sun path fragment oracle pass"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &target_view,
                    resolve_target: None,
                    depth_slice: None,
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes: None,
                occlusion_query_set: None,
            });
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind_group, &[]);
            pass.draw(0..3, 0..1);
        }
        encoder.copy_texture_to_buffer(
            wgpu::TexelCopyTextureInfo {
                texture: &target,
                mip_level: 0,
                origin: wgpu::Origin3d::ZERO,
                aspect: wgpu::TextureAspect::All,
            },
            wgpu::TexelCopyBufferInfo {
                buffer: &readback,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(256),
                    rows_per_image: Some(1),
                },
            },
            wgpu::Extent3d {
                width: 9,
                height: 1,
                depth_or_array_layers: 1,
            },
        );
        gpu.queue.submit(Some(encoder.finish()));
        readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = gpu.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        let values = readback
            .slice(..)
            .get_mapped_range()
            .chunks_exact(8)
            .take(9)
            .map(|pixel| half::f16::from_bits(u16::from_le_bytes([pixel[0], pixel[1]])).to_f32())
            .collect();
        readback.unmap();
        values
    }

    #[test]
    fn u4_benchmark_baseline_parsers_reject_invalid_values() {
        assert_eq!(parse_u4_positive_p95("p95", "1.5"), Ok(1.5));
        for value in ["NaN", "inf", "-inf", "0", "-1"] {
            assert!(parse_u4_positive_p95("p95", value).is_err(), "{value}");
        }
        assert_eq!(parse_u4_lower_hex_id("id", "0x1002"), Ok(0x1002));
        for value in ["1002", "0X1002", "0x", "0x100G", "0xABCD"] {
            assert!(parse_u4_lower_hex_id("id", value).is_err(), "{value}");
        }
    }

    #[test]
    fn u4_cloud_phase_is_normalized_bounded_and_forward_weighted() {
        let shader_source = format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
            include_str!("shaders/noise.wgsl"),
            include_str!("shaders/climate.wgsl"),
            include_str!("shaders/surface_material.wgsl"),
            concat!(
                include_str!("shaders/rocky.wgsl"),
                "\n",
                include_str!("shaders/giant.wgsl"),
                "\n",
                include_str!("shaders/plate_motion.wgsl"),
                "\n",
                include_str!("shaders/water_edges.wgsl")
            ),
            include_str!("shaders/cloud_density.wgsl"),
            include_str!("shaders/cloud_wind_fallback.wgsl"),
            include_str!("shaders/cloud_synthesis.wgsl"),
            include_str!("shaders/preview_cubemap.wgsl"),
            r#"@group(1) @binding(0) var<storage, read_write> output: array<f32, 80>;
@compute @workgroup_size(1) fn u4_phase_oracle() {
    output[0] = cloud_phase(-1.0); output[1] = cloud_phase(0.0); output[2] = cloud_phase(1.0);
    for (var i = 0u; i <= 64u; i++) { output[i + 3u] = cloud_phase(-1.0 + f32(i) / 32.0); }
    output[68] = cloud_beer_lambert(0.0); output[69] = cloud_beer_lambert(0.5); output[70] = cloud_beer_lambert(1.0);
    output[71] = ray_sphere_positive_intersection(vec3<f32>(0.0, 0.0, 1.2), vec3<f32>(0.0, 0.0, -1.0), 1.0);
    output[72] = ray_sphere_positive_intersection(vec3<f32>(0.0, 0.0, 1.2), vec3<f32>(0.0, 0.0, 1.0), 1.0);
    output[73] = ray_sphere_positive_intersection(vec3<f32>(1.0, 0.0, 0.0), vec3<f32>(0.0, 1.0, 0.0), 1.0);
    output[74] = cloud_surface_shadow_offset(2.0, 500.0); output[75] = cloud_surface_shadow_offset(8.0, 500.0);
    output[76] = cloud_surface_shadow_spread(1.0, 500.0); output[77] = cloud_surface_shadow_spread(5.0, 500.0);
    var integral = 0.0;
    for (var i = 0u; i < 512u; i++) { integral += cloud_phase(-1.0 + (f32(i) + 0.5) / 256.0); }
    output[78] = 2.0 * 3.14159 * integral / 256.0;
}"#,
        );
        let gpu = GpuContext::new().expect("GPU init failed");
        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("u4 phase oracle"),
                source: wgpu::ShaderSource::Wgsl(shader_source.into()),
            });
        let pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("u4 phase oracle"),
                layout: None,
                module: &shader,
                entry_point: Some("u4_phase_oracle"),
                compilation_options: Default::default(),
                cache: None,
            });
        let output = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("u4 phase output"),
            size: 80 * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("u4 phase readback"),
            size: output.size(),
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let empty = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[],
        });
        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(1),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: output.as_entire_binding(),
            }],
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &empty, &[]);
            pass.set_bind_group(1, &bind_group, &[]);
            pass.dispatch_workgroups(1, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, readback.size());
        gpu.queue.submit(Some(encoder.finish()));
        readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        let _ = gpu.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        let values: Vec<f32> = readback
            .slice(..)
            .get_mapped_range()
            .chunks_exact(4)
            .map(|bytes| f32::from_le_bytes(bytes.try_into().unwrap()))
            .collect();
        readback.unmap();
        assert!(
            values[..68]
                .iter()
                .all(|value| value.is_finite() && *value >= 0.0 && *value <= 0.62)
        );
        assert!(values[2] > values[1] && values[1] > values[0]);
        let integral = values[78];
        assert!((integral - 1.0).abs() <= 0.02, "integral={integral}");
        assert_eq!(values[68], 1.0);
        assert!(values[68] > values[69] && values[69] > values[70] && values[70].is_finite());
        assert!(values[71] > 0.0 && values[72] < 0.0);
        assert!(values[73].is_finite() && values[73] <= 0.0);
        assert!(values[75] > values[74] && values[77] > values[76] && values[77] <= 0.04);
    }

    /// The regolith law against the real Moon: Allen's phase curve in the form
    /// of Krisciunas & Schaefer (1991), which leaves the opposition surge out,
    /// so it is compared from 10 degrees on.
    #[test]
    fn regolith_light_gpu_follows_the_moons_phase_curve() {
        let values = layer_profile_oracle(&GpuContext::new().expect("GPU init failed"));
        let moon = |phase: f32| 10f32.powf(-0.4 * (0.026 * phase + 4.0e-9 * phase.powi(4)));
        for (index, phase) in [(26, 45.0), (27, 90.0), (28, 120.0)] {
            let model = values[index] / values[25];
            let measured = moon(phase) / moon(10.0);
            assert!(
                (model / measured - 1.0).abs() < 0.2,
                "phase {phase}: {model} against {measured}"
            );
        }
        // An opposition surge, and a full disk that is bright to its edge.
        assert!((1.3..1.8).contains(&(values[24] / values[25])));
        assert!((values[30] / values[29] - 1.0).abs() < 0.05);
        // Surface colours come back at full phase, for rock and for ice.
        assert!((values[29] / (0.13 * 1.4) - 1.0).abs() < 0.01);
        assert!((values[31] / (0.6 * 1.3) - 1.0).abs() < 0.01);
        // Swapping the sun and the viewer changes nothing (Helmholtz).
        assert!((values[32] / values[33] - 1.0).abs() < 0.001);
        assert_eq!(values[34], 1.0);
        // No bright line where the sun and the viewer stand on one bearing.
        assert!((1.0..1.06).contains(&(values[35] / values[36])));
    }

    #[test]
    fn cloud_layer_profile_gpu_oracle_matches_analytic_primitives() {
        let values = layer_profile_oracle(&GpuContext::new().expect("GPU init failed"));
        let expected = [1.0, 0.234_375, 1.25, 0.234_375, 1.0, 39.0 / 56.0, 0.0];

        assert!(values.len() >= expected.len());
        for (actual, expected) in values.into_iter().zip(expected) {
            assert!(
                (actual - expected).abs() <= 2.0e-4,
                "{actual} != {expected}"
            );
        }
    }

    #[test]
    fn cloud_layering_preserves_column_mass() {
        let values = layer_profile_oracle(&GpuContext::new().unwrap());
        assert!(
            (values[39] - 1.0).abs() < 1e-5,
            "layering changes column mass"
        );
        assert!(
            values[40] > values[41] && values[42] > values[41],
            "missing two-body vertical structure: {:?}",
            &values[40..43]
        );
    }

    #[test]
    fn cloud_pixel_footprint_tracks_sphere_projection_and_zoom() {
        let values = layer_profile_oracle(&GpuContext::new().expect("GPU init failed"));
        // Orthographic center: one image-plane pixel is one angular pixel.
        // At x=0.8, z=0.6, the radial differential grows by 1/z.
        assert!((values[18] - 0.002).abs() < 1.0e-6);
        assert!((values[19] - 0.002 / 0.6).abs() < 1.0e-6);
        assert!((values[19] - values[20]).abs() < 1.0e-6);
        assert!(values[21] > values[19]);
        assert!((values[22] * 2.0 - values[19]).abs() < 1.0e-6);
        assert!(values[18..24].iter().all(|v| v.is_finite() && *v > 0.0));
        assert!(
            values[23] >= values[21],
            "outer limb must not reintroduce fine aliased detail"
        );
    }

    #[test]
    fn cloud_sun_path_fragment_oracle_uses_local_shell_columns() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let renderer = PreviewRenderer::new(&gpu);
        let resolution = 2;
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![0.0; (resolution * resolution) as usize]),
            resolution,
        };
        let terrain_view = renderer.upload_terrain(&gpu, &terrain);
        let mass = |density| {
            std::array::from_fn(|_| {
                (0..resolution * resolution)
                    .flat_map(|_| [density, 0.0, 0.0, density])
                    .collect()
            })
        };
        let geometry = |base, top| {
            std::array::from_fn(|_| {
                (0..resolution * resolution)
                    .flat_map(|_| [base, top, top, top])
                    .collect()
            })
        };
        let clear = cloud_sun_path_fragment_oracle(
            &gpu,
            &renderer,
            &terrain_view,
            &mass(0.0),
            &geometry(0.0, 8.0),
            resolution,
        );
        let sparse = cloud_sun_path_fragment_oracle(
            &gpu,
            &renderer,
            &terrain_view,
            &mass(0.05),
            &geometry(0.0, 8.0),
            resolution,
        );
        let dense = cloud_sun_path_fragment_oracle(
            &gpu,
            &renderer,
            &terrain_view,
            &mass(0.20),
            &geometry(0.0, 8.0),
            resolution,
        );
        let thin_shell = cloud_sun_path_fragment_oracle(
            &gpu,
            &renderer,
            &terrain_view,
            &mass(0.20),
            &geometry(0.0, 4.0),
            resolution,
        );
        let thick_shell = cloud_sun_path_fragment_oracle(
            &gpu,
            &renderer,
            &terrain_view,
            &mass(0.20),
            &geometry(0.0, 12.0),
            resolution,
        );
        let detached = cloud_sun_path_fragment_oracle(
            &gpu,
            &renderer,
            &terrain_view,
            &mass(0.20),
            &geometry(6.0, 8.0),
            resolution,
        );
        // The oracle's first point is at 4 km, below this entire layer. Local
        // density is zero there, but the sun ray crosses its full column.
        let expected_detached = (-0.20_f32 * 0.50 * 0.90 * 4.5).exp();
        assert!(
            (detached[0] - expected_detached).abs() < 0.002,
            "detached layer missing from sun path: {} != {expected_detached}",
            detached[0]
        );
        println!(
            "U4 local shell-column metrics: clear={clear:?}, sparse={sparse:?}, dense={dense:?}, thin={thin_shell:?}, thick={thick_shell:?}"
        );
        assert!(
            clear[..3]
                .iter()
                .chain(clear[4..].iter())
                .all(|value| *value == 1.0),
            "clear={clear:?}"
        );
        assert_eq!(clear[3], 0.0);
        assert!(dense[1] < sparse[1] && sparse[1] < 1.0);
        assert_eq!(dense[3], 0.0);
        assert!(dense[4] < dense[5] && dense[5] < 1.0);
        assert!(dense[6].is_finite() && dense[6] > 0.0 && dense[6] <= dense[7]);
        assert!(
            (thin_shell[8] - thick_shell[8]).abs() <= 0.02,
            "thickness changed optical mass: thin={} thick={}",
            thin_shell[8],
            thick_shell[8]
        );
    }

    #[test]
    fn cloud_surface_shadows_follow_low_cloud_height_and_thickness() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let renderer = PreviewRenderer::new(&gpu);
        let resolution = 64;
        let size = 192usize;
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![0.0; (resolution * resolution) as usize]),
            resolution,
        };
        let terrain_view = renderer.upload_terrain(&gpu, &terrain);
        let mass = std::array::from_fn(|face| {
            (0..resolution)
                .flat_map(|y| {
                    (0..resolution).flat_map(move |x| {
                        let point = cube_to_sphere(
                            face as u32,
                            x as f32 / (resolution - 1) as f32,
                            y as f32 / (resolution - 1) as f32,
                        );
                        let distance =
                            (point[0] * point[0] + point[1] * point[1] + (point[2] - 1.0).powi(2))
                                .sqrt();
                        let t = ((0.30 - distance) / 0.18).clamp(0.0, 1.0);
                        let density = t * t * (3.0 - 2.0 * t) * 0.8;
                        [density, 0.0, 0.0, density]
                    })
                })
                .collect()
        });
        let geometry = |base, top| {
            std::array::from_fn(|_| {
                (0..resolution * resolution)
                    .flat_map(|_| [base, top, top, top])
                    .collect()
            })
        };
        let render = |mass: &[Vec<f32>; 6], geometry: &[Vec<f32>; 6], shadows| {
            let mass_view = renderer.upload_cubemap_rgba16(&gpu, mass, resolution);
            let geometry_view = renderer.upload_cubemap_rgba16(&gpu, geometry, resolution);
            renderer.render(
                &gpu,
                &PreviewUniforms {
                    light_dir: [0.7, 0.15, 1.0],
                    show_biomes: 0.0,
                    show_water: 0.0,
                    show_ice: 0.0,
                    show_ao: 0.0,
                    cloud_coverage: 1.0,
                    cloud_opacity: 1.0,
                    show_clouds: 0.0,
                    show_cloud_shadows: shadows,
                    planet_radius_km: 50.0,
                    ..uniforms()
                },
                &terrain_view,
                None,
                Some((&mass_view, &geometry_view)),
                size as u32,
            )
        };
        let metrics = |clear: &[u8], shadowed: &[u8]| {
            let values: Vec<_> = clear
                .chunks_exact(4)
                .zip(shadowed.chunks_exact(4))
                .map(|(clear, shadowed)| {
                    (0..3)
                        .map(|channel| {
                            srgb_to_linear(clear[channel]) - srgb_to_linear(shadowed[channel])
                        })
                        .sum::<f32>()
                        .max(0.0)
                        / 3.0
                })
                .collect();
            let maximum = values.iter().copied().fold(0.0f32, f32::max);
            let cutoff = maximum * 0.1;
            let transition = values
                .iter()
                .filter(|value| **value >= cutoff && **value <= maximum * 0.9)
                .count();
            let softness = edge_energy(&values, size).recip();
            let (weight, x_sum, y_sum) = values.iter().enumerate().fold(
                (0.0, 0.0, 0.0),
                |(weight, x_sum, y_sum), (index, value)| {
                    if !sphere_mask(size, index) || *value < cutoff {
                        return (weight, x_sum, y_sum);
                    }
                    (
                        weight + value,
                        x_sum + (index % size) as f32 * value,
                        y_sum + (index / size) as f32 * value,
                    )
                },
            );
            let centroid = (
                x_sum / weight.max(f32::EPSILON),
                y_sum / weight.max(f32::EPSILON),
            );
            let spread = (values.iter().enumerate().fold(0.0, |sum, (index, value)| {
                if !sphere_mask(size, index) || *value < cutoff {
                    return sum;
                }
                let dx = (index % size) as f32 - centroid.0;
                let dy = (index / size) as f32 - centroid.1;
                sum + value * (dx * dx + dy * dy)
            }) / weight.max(f32::EPSILON))
            .sqrt();
            let mut seen = vec![false; values.len()];
            let mut components = 0;
            for index in 0..values.len() {
                if seen[index] || !sphere_mask(size, index) || values[index] < maximum * 0.75 {
                    continue;
                }
                let mut stack = vec![index];
                let mut component_weight = 0.0;
                seen[index] = true;
                while let Some(current) = stack.pop() {
                    component_weight += values[current];
                    let x = current % size;
                    let y = current / size;
                    for neighbor in [
                        x.checked_sub(1).map(|x| y * size + x),
                        (x + 1 < size).then_some(y * size + x + 1),
                        y.checked_sub(1).map(|y| y * size + x),
                        (y + 1 < size).then_some((y + 1) * size + x),
                    ]
                    .into_iter()
                    .flatten()
                    {
                        if !seen[neighbor]
                            && sphere_mask(size, neighbor)
                            && values[neighbor] >= maximum * 0.75
                        {
                            seen[neighbor] = true;
                            stack.push(neighbor);
                        }
                    }
                }
                if component_weight >= weight * 0.02 {
                    components += 1;
                }
            }
            (centroid, spread, transition, components, maximum, softness)
        };
        let low = geometry(1.0, 3.0);
        let high = geometry(7.0, 9.0);
        let thin = geometry(4.0, 6.0);
        let thick = geometry(1.0, 9.0);
        let clear = render(&mass, &low, 0.0);
        let low_shadow = render(&mass, &low, 1.0);
        let high_shadow = render(&mass, &high, 1.0);
        let thin_shadow = render(&mass, &thin, 1.0);
        let thick_shadow = render(&mass, &thick, 1.0);
        let zero = std::array::from_fn(|_| vec![0.0; (resolution * resolution * 4) as usize]);
        let zero_shadow = render(&zero, &low, 1.0);
        let low_metrics = metrics(&clear, &low_shadow);
        let high_metrics = metrics(&clear, &high_shadow);
        let thin_metrics = metrics(&clear, &thin_shadow);
        let thick_metrics = metrics(&clear, &thick_shadow);
        println!(
            "U4 shadow metrics: low centroid={:?} spread={:.4} components={} peak={:.5}; high centroid={:?} spread={:.4} components={} peak={:.5}; thin softness={:.2} components={}; thick softness={:.2} components={}",
            low_metrics.0,
            low_metrics.1,
            low_metrics.3,
            low_metrics.4,
            high_metrics.0,
            high_metrics.1,
            high_metrics.3,
            high_metrics.4,
            thin_metrics.5,
            thin_metrics.3,
            thick_metrics.5,
            thick_metrics.3,
        );
        assert!(low_metrics.4 > 0.0);
        assert!(high_metrics.0.0 < low_metrics.0.0);
        assert!(thick_metrics.5 > thin_metrics.5);
        assert_eq!(thick_metrics.3, 1);
        assert_eq!(zero_shadow, clear);
        assert!(
            clear
                .chunks_exact(4)
                .zip(low_shadow.chunks_exact(4))
                .enumerate()
                .all(|(index, (clear, shadowed))| {
                    sphere_mask(size, index) || clear == shadowed
                })
        );
    }

    #[test]
    fn cloud_segment_profile_is_land_independent_and_preserves_thin_shell_mass() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let resolution = 32;
        let size = 192usize;
        // Lands in the middle of an 8-bit level (87.03). At 0.05 the exact value
        // is 87.42, so rounding alone could put a correct GPU one level higher.
        let low_mass = 0.0495_f32;
        let renderer = PreviewRenderer::new(&gpu);
        let render = |height: f32, geometry: [f32; 4]| {
            let terrain = TectonicTerrain {
                faces: std::array::from_fn(|_| vec![height; (resolution * resolution) as usize]),
                resolution,
            };
            let terrain_view = renderer.upload_terrain(&gpu, &terrain);
            let mass = std::array::from_fn(|_| {
                (0..resolution * resolution)
                    .flat_map(|_| [low_mass, 0.0, 0.0, low_mass])
                    .collect()
            });
            let geometry = std::array::from_fn(|_| {
                (0..resolution * resolution)
                    .flat_map(|_| geometry)
                    .collect()
            });
            let mass_view = renderer.upload_cubemap_rgba16(&gpu, &mass, resolution);
            let geometry_view = renderer.upload_cubemap_rgba16(&gpu, &geometry, resolution);
            let settings = PreviewUniforms {
                view_mode: 9,
                show_clouds: 1.0,
                cloud_coverage: 1.0,
                planet_radius_km: 6371.0,
                ocean_level: 0.0,
                ..uniforms()
            };
            density_values(&renderer.render(
                &gpu,
                &settings,
                &terrain_view,
                None,
                Some((&mass_view, &geometry_view)),
                size as u32,
            ))[size / 2 * size + size / 2]
        };
        let compact = optical_depth(render(0.10, [0.80, 1.50, 1.50, 1.50]));
        let tall = optical_depth(render(0.10, [0.80, 1.50, 2.00, 12.00]));
        let translated = optical_depth(render(0.10, [2.00, 2.70, 3.00, 12.00]));
        let ocean_tall = optical_depth(render(-0.10, [0.80, 1.50, 2.00, 12.00]));
        let coast = [0.01, 0.03, 0.05]
            .map(|height| optical_depth(render(height, [0.80, 1.50, 2.00, 12.00])));
        // Analytic column: mass * low optical weight * extinction weight *
        // calibrated extinction. Compare after the same sRGB8 quantization,
        // rather than pinning a pixel measured under the old calibration.
        let expected_tau = low_mass * 0.5 * 0.9 * 4.5;
        let expected_alpha = 1.0 - (-expected_tau).exp();
        let expected_byte =
            ((1.055 * expected_alpha.powf(1.0 / 2.4) - 0.055) * 255.0).round() as u8;
        let expected = optical_depth(srgb_to_linear(expected_byte));
        assert!(
            (compact - expected).abs() / expected <= 0.01,
            "{compact} != {expected}"
        );
        // Thin shell integration should preserve its column mass even when
        // unrelated high-cloud geometry expands the ray-march interval.
        assert!((0.95..=1.06).contains(&(tall / compact.max(f32::EPSILON))));
        assert!((translated - tall).abs() / tall.max(f32::EPSILON) <= 0.02);
        assert_eq!(
            ocean_tall, tall,
            "identical columns must not acquire a coastline"
        );
        assert!(coast.iter().all(|value| *value == tall));
        assert!(
            coast
                .iter()
                .all(|value| value.is_finite() && *value <= tall)
        );
    }

    #[test]
    fn cloud_sparse_partial_mass_has_exactly_zero_density_without_causal_support() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let resolution = 64;
        let size = 192usize;
        let renderer = PreviewRenderer::new(&gpu);
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![0.0; (resolution * resolution) as usize]),
            resolution,
        };
        let terrain_view = renderer.upload_terrain(&gpu, &terrain);
        let geometry = std::array::from_fn(|_| {
            (0..resolution * resolution)
                .flat_map(|_| [0.4, 2.0, 7.0, 11.0])
                .collect()
        });
        let mut mass = std::array::from_fn(|_| vec![0.0; (resolution * resolution * 4) as usize]);
        for y in 20..44 {
            for x in 20..44 {
                let pixel = (y * resolution + x) as usize * 4;
                mass[4][pixel..pixel + 4].copy_from_slice(&[0.2, 0.1, 0.15, 0.2]);
            }
        }
        let mass_view = renderer.upload_cubemap_rgba16(&gpu, &mass, resolution);
        let geometry_view = renderer.upload_cubemap_rgba16(&gpu, &geometry, resolution);
        let settings = PreviewUniforms {
            view_mode: 9,
            show_clouds: 1.0,
            cloud_coverage: 1.0,
            // Exercise boundary displacement at the edge of an authored patch.
            cloud_advection: 1.0,
            planet_radius_km: 500.0,
            ..uniforms()
        };
        let density = density_values(&renderer.render(
            &gpu,
            &settings,
            &terrain_view,
            None,
            Some((&mass_view, &geometry_view)),
            size as u32,
        ));
        let support = [0, 1, 2]
            .map(|channel| source_support(&mass, channel, size, resolution as usize))
            .into_iter()
            .reduce(|mut combined, family| {
                for (combined, family) in combined.iter_mut().zip(family) {
                    *combined |= family;
                }
                combined
            })
            .unwrap();
        assert!(support.iter().any(|supported| *supported));
        assert!(
            density
                .iter()
                .zip(&support)
                .enumerate()
                .all(|(index, (density, supported))| !sphere_mask(size, index)
                    || *supported
                    || *density == 0.0)
        );
    }

    #[test]
    fn cloud_layers_keep_high_mass_visible_and_materially_distinct() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let resolution = 64;
        let size = 192usize;
        let renderer = PreviewRenderer::new(&gpu);
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![0.0; (resolution * resolution) as usize]),
            resolution,
        };
        let terrain_view = renderer.upload_terrain(&gpu, &terrain);
        let (mass, geometry) = layered_fixture(resolution);
        let geometry_view = renderer.upload_cubemap_rgba16(&gpu, &geometry, resolution);
        let render = |mass: &[Vec<f32>; 6], view_mode| {
            let mass_view = renderer.upload_cubemap_rgba16(&gpu, mass, resolution);
            let settings = PreviewUniforms {
                light_dir: [0.0, 0.0, 1.0],
                view_mode,
                show_clouds: 1.0,
                cloud_coverage: 1.0,
                planet_radius_km: 500.0,
                ..uniforms()
            };
            renderer.render(
                &gpu,
                &settings,
                &terrain_view,
                None,
                Some((&mass_view, &geometry_view)),
                size as u32,
            )
        };
        let family_mass = |channel| {
            std::array::from_fn(|face| {
                mass[face]
                    .chunks_exact(4)
                    .flat_map(|sample| {
                        let value = sample[channel];
                        [
                            if channel == 0 { value } else { 0.0 },
                            if channel == 1 { value } else { 0.0 },
                            if channel == 2 { value } else { 0.0 },
                            if channel < 2 { value } else { 0.0 },
                        ]
                    })
                    .collect()
            })
        };
        let clear = std::array::from_fn(|_| vec![0.0; (resolution * resolution * 4) as usize]);
        let low_mass = family_mass(0);
        let deep_mass = family_mass(1);
        let high_mass = family_mass(2);
        let low_density = density_values(&render(&low_mass, 9));
        let deep_density = density_values(&render(&deep_mass, 9));
        let high_density = density_values(&render(&high_mass, 9));
        let low_centroid = centroid(&low_density, size);
        let deep_centroid = centroid(&deep_density, size);
        let high_centroid = centroid(&high_density, size);
        let separation = |a: (f32, f32), b: (f32, f32)| {
            ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt() / size as f32
        };
        let high_tau = high_density
            .iter()
            .map(|value| optical_depth(*value))
            .sum::<f32>()
            / high_density.len() as f32;
        let low_color = render(&low_mass, 0);
        let deep_color = render(&deep_mass, 0);
        let high_color = render(&high_mass, 0);
        let clear_color = render(&clear, 0);
        let low_material = mean_color_difference(&clear_color, &low_color, size);
        let deep_material = mean_color_difference(&clear_color, &deep_color, size);
        let high_material = mean_color_difference(&clear_color, &high_color, size);
        println!(
            "U3 layered metrics: high_tau={high_tau:.5}, separation low/deep={:.4}, low/high={:.4}, deep/high={:.4}, material low/deep/high={low_material:.5}/{deep_material:.5}/{high_material:.5}",
            separation(low_centroid, deep_centroid),
            separation(low_centroid, high_centroid),
            separation(deep_centroid, high_centroid),
        );
        assert!(
            high_tau > 0.001,
            "high-only mass with zero alpha must render"
        );
        assert!(separation(low_centroid, deep_centroid) > 0.10);
        assert!(separation(low_centroid, high_centroid) > 0.10);
        assert!(separation(deep_centroid, high_centroid) > 0.10);
        assert!(low_material > 0.001 && deep_material > 0.001 && high_material > 0.001);
        assert!((low_material - deep_material).abs() > 0.0005);
        assert!((high_material - deep_material).abs() > 0.0005);
    }

    #[test]
    fn u3_wind_detail_rotation_and_wind2_preserve_each_family() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let resolution = 64;
        let size = 192usize;
        let renderer = PreviewRenderer::new(&gpu);
        let detail_off = PreviewRenderer::new_with_cloud_detail(&gpu, 0.0);
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![0.0; (resolution * resolution) as usize]),
            resolution,
        };
        let terrain_view = renderer.upload_terrain(&gpu, &terrain);
        let (mass, geometry) = layered_fixture(resolution);
        let geometry_view = renderer.upload_cubemap_rgba16(&gpu, &geometry, resolution);
        let wind_pipeline = WindFieldPipeline::new(&gpu).expect("wind init failed");
        let wind = |direction: [f32; 3], scale: f32| {
            wind_pipeline.create_test_textures(&gpu, resolution, move |_| {
                (
                    [
                        direction[0] * scale,
                        direction[1] * scale,
                        direction[2] * scale,
                        0.0,
                    ],
                    1013.0,
                )
            })
        };
        let wind_x = wind([1.0, 0.0, 0.0], 1.0);
        let wind_y = wind([0.0, 1.0, 0.0], 1.0);
        let wind_2 = wind([1.0, 0.0, 0.0], 2.0);
        let family_mass = |channel: usize| {
            std::array::from_fn(|face| {
                mass[face]
                    .chunks_exact(4)
                    .flat_map(|sample| {
                        let value = sample[channel];
                        [
                            if channel == 0 { value } else { 0.0 },
                            if channel == 1 { value } else { 0.0 },
                            if channel == 2 { value } else { 0.0 },
                            if channel < 2 { value } else { 0.0 },
                        ]
                    })
                    .collect()
            })
        };
        let render = |renderer: &PreviewRenderer,
                      mass: &[Vec<f32>; 6],
                      wind: &crate::terrain_compute::DynamicsTextures| {
            let mass_view = renderer.upload_cubemap_rgba16(&gpu, mass, resolution);
            let settings = PreviewUniforms {
                view_mode: 9,
                show_clouds: 1.0,
                cloud_coverage: 1.0,
                cloud_advection: 1.0,
                planet_radius_km: 500.0,
                ..uniforms()
            };
            density_values(&renderer.render(
                &gpu,
                &settings,
                &terrain_view,
                Some(&wind.wind_continentality),
                Some((&mass_view, &geometry_view)),
                size as u32,
            ))
        };
        let mut failures = Vec::new();
        for (family, name) in [(0, "low"), (1, "deep"), (2, "high")] {
            let mass = family_mass(family);
            let coarse_x = render(&detail_off, &mass, &wind_x);
            let coarse_y = render(&detail_off, &mass, &wind_y);
            let source_support = source_support(&mass, family, size, resolution as usize);
            let x = render(&renderer, &mass, &wind_x);
            let y = render(&renderer, &mass, &wind_y);
            let strong = render(&renderer, &mass, &wind_2);
            let x_residual: Vec<_> = x
                .iter()
                .zip(&coarse_x)
                .map(|(detail, coarse)| detail - coarse)
                .collect();
            let y_residual: Vec<_> = y
                .iter()
                .zip(&coarse_y)
                .map(|(detail, coarse)| detail - coarse)
                .collect();
            let x_metrics = local_detail_metrics(&x_residual, &source_support, size);
            let y_metrics = local_detail_metrics(&y_residual, &source_support, size);
            let coarse_x = box_blur(&coarse_x, size, 4);
            let coarse_y = box_blur(&coarse_y, size, 4);
            let macro_correlation = correlation(&coarse_x, &coarse_y, size);
            let macro_mae = masked_density_mae(&coarse_x, &coarse_y, &source_support);
            let occupied_delta = (x.iter().filter(|value| **value > 0.05).count() as f32
                - y.iter().filter(|value| **value > 0.05).count() as f32)
                .abs()
                / source_support
                    .iter()
                    .filter(|supported| **supported)
                    .count()
                    .max(1) as f32;
            let edge_ratio = masked_edge_energy(&strong, &source_support, size)
                / masked_edge_energy(&x, &source_support, size).max(f32::EPSILON);
            let centroid_distance = |a: (f32, f32), b: (f32, f32)| {
                ((a.0 - b.0).powi(2) + (a.1 - b.1).powi(2)).sqrt() / size as f32
            };
            let centroid_drift = centroid_distance(
                masked_centroid(&x, &source_support, size),
                masked_centroid(&y, &source_support, size),
            );
            println!(
                "U3 {name} local metrics: anisotropy={:.5}/{:.5}, axis_median={:.3}/{:.3}, axis_p90={:.3}/{:.3}, curvature_p95={:.3}/{:.3}, closed_winding={:.4}/{:.4}, autocorrelation={:.5}/{:.5}, macro_corr={macro_correlation:.5}, macro_mae={macro_mae:.5}, occupied_delta={occupied_delta:.5}, centroid_drift={centroid_drift:.5}, wind2_edge_ratio={edge_ratio:.5}",
                x_metrics.anisotropy_median,
                y_metrics.anisotropy_median,
                x_metrics.axis_median_degrees,
                y_metrics.axis_median_degrees,
                x_metrics.axis_p90_degrees,
                y_metrics.axis_p90_degrees,
                x_metrics.curvature_p95_degrees,
                y_metrics.curvature_p95_degrees,
                x_metrics.closed_winding_fraction,
                y_metrics.closed_winding_fraction,
                x_metrics.autocorrelation,
                y_metrics.autocorrelation,
            );
            let metrics = [&x_metrics, &y_metrics];
            if metrics.iter().any(|metrics| {
                !metrics.anisotropy_median.is_finite()
                    || !metrics.axis_median_degrees.is_finite()
                    || !metrics.axis_p90_degrees.is_finite()
                    || !metrics.curvature_p95_degrees.is_finite()
                    || !metrics.closed_winding_fraction.is_finite()
                    || !metrics.autocorrelation.is_finite()
            }) {
                failures.push(format!("{name}: non-finite local patch metric"));
            }
            if macro_correlation < 0.995
                || macro_mae > 0.01
                || occupied_delta > 0.02
                || centroid_drift >= 0.005
            {
                failures.push(format!("{name}: macro support changed"));
            }
            if !(0.80..=1.15).contains(&edge_ratio) {
                failures.push(format!("{name}: wind2 edge ratio={edge_ratio:.5}"));
            }
        }
        assert!(failures.is_empty(), "{}", failures.join("; "));
    }

    #[test]
    fn u3_wind_basis_handles_calm_pole_and_cube_edge() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let resolution = 32;
        let size = 96;
        let renderer = PreviewRenderer::new(&gpu);
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![0.0; (resolution * resolution) as usize]),
            resolution,
        };
        let terrain_view = renderer.upload_terrain(&gpu, &terrain);
        let mass = std::array::from_fn(|_| {
            (0..resolution * resolution)
                .flat_map(|_| [0.4, 0.25, 0.15, 0.4])
                .collect()
        });
        let geometry = std::array::from_fn(|_| {
            (0..resolution * resolution)
                .flat_map(|_| [0.4, 2.0, 7.0, 11.0])
                .collect()
        });
        let mass_view = renderer.upload_cubemap_rgba16(&gpu, &mass, resolution);
        let geometry_view = renderer.upload_cubemap_rgba16(&gpu, &geometry, resolution);
        let wind_pipeline = WindFieldPipeline::new(&gpu).expect("wind init failed");
        let cases = [
            ("calm", [0.0, 0.0, 0.0], uniforms().rotation),
            (
                "pole",
                [0.0, 1.0, 0.000_001],
                [
                    [1.0, 0.0, 0.0, 0.0],
                    [0.0, 0.0, 1.0, 0.0],
                    [0.0, -1.0, 0.0, 0.0],
                    [0.0, 0.0, 0.0, 1.0],
                ],
            ),
            (
                "cube_edge",
                [1.0, 0.0, 1.0],
                [
                    [
                        std::f32::consts::FRAC_1_SQRT_2,
                        0.0,
                        std::f32::consts::FRAC_1_SQRT_2,
                        0.0,
                    ],
                    [0.0, 1.0, 0.0, 0.0],
                    [
                        -std::f32::consts::FRAC_1_SQRT_2,
                        0.0,
                        std::f32::consts::FRAC_1_SQRT_2,
                        0.0,
                    ],
                    [0.0, 0.0, 0.0, 1.0],
                ],
            ),
        ];
        for (name, wind, rotation) in cases {
            let dynamics = wind_pipeline.create_test_textures(&gpu, resolution, move |_| {
                ([wind[0], wind[1], wind[2], 0.0], 1013.0)
            });
            let settings = PreviewUniforms {
                rotation,
                view_mode: 9,
                show_clouds: 1.0,
                cloud_coverage: 1.0,
                cloud_advection: 1.0,
                planet_radius_km: 500.0,
                ..uniforms()
            };
            let first = renderer.render(
                &gpu,
                &settings,
                &terrain_view,
                Some(&dynamics.wind_continentality),
                Some((&mass_view, &geometry_view)),
                size,
            );
            assert_eq!(
                first,
                renderer.render(
                    &gpu,
                    &settings,
                    &terrain_view,
                    Some(&dynamics.wind_continentality),
                    Some((&mass_view, &geometry_view)),
                    size,
                ),
                "{name}"
            );
            assert!(first.chunks_exact(4).any(|pixel| pixel[0] > 0), "{name}");
        }
    }

    #[test]
    fn weather_sampling_preserves_gradients_across_all_cube_edges() {
        use wgpu::util::DeviceExt;

        let gpu = GpuContext::new().expect("GPU init failed");
        let renderer = PreviewRenderer::new(&gpu);
        let resolution = 32;
        let field = |p: [f32; 3]| 0.4 + 0.15 * p[0] + 0.10 * p[1] + 0.05 * p[2];
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|face| {
                (0..resolution * resolution)
                    .map(|index| {
                        field(cube_to_sphere(
                            face as u32,
                            (index % resolution) as f32 / (resolution - 1) as f32,
                            (index / resolution) as f32 / (resolution - 1) as f32,
                        ))
                    })
                    .collect()
            }),
            resolution,
        };
        let view = renderer.upload_terrain(&gpu, &terrain);
        let mut directions = Vec::new();
        for (a, b) in [(0, 1), (0, 2), (1, 2)] {
            for sign_a in [-1.0, 1.0] {
                for sign_b in [-1.0, 1.0] {
                    for delta in [-0.04, -0.02, 0.0, 0.02, 0.04] {
                        let mut p = [0.0_f32; 4];
                        p[a] = sign_a * (1.0 + delta);
                        p[b] = sign_b;
                        let length = (p[0] * p[0] + p[1] * p[1] + p[2] * p[2]).sqrt();
                        p[..3].iter_mut().for_each(|v| *v /= length);
                        directions.push(p);
                    }
                }
            }
        }
        let source = format!(
            "{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}\n{}",
            include_str!("shaders/noise.wgsl"),
            include_str!("shaders/climate.wgsl"),
            include_str!("shaders/surface_material.wgsl"),
            concat!(
                include_str!("shaders/rocky.wgsl"),
                "\n",
                include_str!("shaders/giant.wgsl"),
                "\n",
                include_str!("shaders/plate_motion.wgsl"),
                "\n",
                include_str!("shaders/water_edges.wgsl")
            ),
            include_str!("shaders/cloud_density.wgsl"),
            include_str!("shaders/cloud_wind_fallback.wgsl"),
            include_str!("shaders/cloud_synthesis.wgsl"),
            include_str!("shaders/preview_cubemap.wgsl"),
            r#"
@group(1) @binding(0) var<storage, read> directions: array<vec4<f32>>;
@group(1) @binding(1) var<storage, read_write> samples: array<vec2<f32>>;
@compute @workgroup_size(1)
fn seam_oracle(@builtin(global_invocation_id) id: vec3<u32>) {
    let p = directions[id.x].xyz;
    samples[id.x] = vec2<f32>(sample_weather_cube(height_tex, p).r,
        textureSampleLevel(height_tex, height_sampler, p, 0.0).r);
}
"#,
        );
        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("weather cube edge oracle"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
        let pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("weather cube edge oracle"),
                layout: None,
                module: &shader,
                entry_point: Some("seam_oracle"),
                compilation_options: Default::default(),
                cache: None,
            });
        let input = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("cube edge directions"),
                contents: bytemuck::cast_slice(&directions),
                usage: wgpu::BufferUsages::STORAGE,
            });
        let bytes = (directions.len() * 8) as u64;
        let output = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cube edge samples"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("cube edge readback"),
            size: bytes,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let textures = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: wgpu::BindingResource::TextureView(&view),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: wgpu::BindingResource::Sampler(&renderer.sampler),
                },
            ],
        });
        let buffers = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(1),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: input.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: output.as_entire_binding(),
                },
            ],
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &textures, &[]);
            pass.set_bind_group(1, &buffers, &[]);
            pass.dispatch_workgroups(directions.len() as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, bytes);
        gpu.queue.submit(Some(encoder.finish()));
        readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        gpu.device
            .poll(wgpu::PollType::wait_indefinitely())
            .unwrap();
        let mapped = readback.slice(..).get_mapped_range();
        let samples: &[[f32; 2]] = bytemuck::cast_slice(&mapped);
        let mut old_max_error = 0.0_f32;
        let mut new_max_error = 0.0_f32;
        for (p, [actual, old]) in directions.iter().zip(samples) {
            let expected = field([p[0], p[1], p[2]]);
            old_max_error = old_max_error.max((old - expected).abs());
            new_max_error = new_max_error.max((actual - expected).abs());
            assert!(
                (actual - expected).abs() < 0.0007,
                "edge {p:?}: {actual} vs {expected}"
            );
        }
        assert!(
            old_max_error > new_max_error * 3.0,
            "{old_max_error} vs {new_max_error}"
        );
    }

    #[test]
    fn height_closeup_filters_texel_noise_at_4k() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let renderer = PreviewRenderer::new(&gpu);
        let resolution = 64;
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| {
                (0..resolution * resolution)
                    .map(|index| {
                        if (index % resolution + index / resolution) % 2 == 0 {
                            0.2
                        } else {
                            0.6
                        }
                    })
                    .collect()
            }),
            resolution,
        };
        let view = renderer.upload_terrain(&gpu, &terrain);
        let settings = PreviewUniforms {
            view_mode: 1,
            zoom: 20.0,
            show_clouds: 0.0,
            show_atmosphere_layer: 0.0,
            ..uniforms()
        };
        let pixels = renderer.render(&gpu, &settings, &view, None, None, 4096);
        assert_eq!(pixels.len(), 4096 * 4096 * 4);
        let (mut darkest, mut lightest) = (1.0_f32, 0.0_f32);
        for pixel in pixels.chunks_exact(4) {
            let value = srgb_to_linear(pixel[0]);
            darkest = darkest.min(value);
            lightest = lightest.max(value);
        }
        // A two-texel alternating signal must not become large squares when
        // magnified. Raw bilinear reconstruction spans 0.60..0.80 here.
        assert!(darkest > 0.68 && lightest < 0.72, "{darkest}..{lightest}");
        assert!(lightest > darkest, "filter must retain resolved relief");
    }

    #[test]
    fn test_preview_renders_non_empty() {
        let gpu = GpuContext::new().expect("GPU init failed");

        // Generate terrain via compute pipeline
        let compute = TerrainComputePipeline::new(&gpu);
        let plates = generate_plates(&PlateGenParams {
            seed: 42,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 0.85,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 0,
            continent_size_variety: 0.0,
        });
        let terrain = compute.generate(
            &gpu, &plates, 64, 42, 1.0, 1.2, 8, 0.5, 2.0, 1.0, 0.10, 1.0, 1.0, 9.81, 0.85, 0.2, 1.0,
        );

        // Upload and render
        let renderer = PreviewRenderer::new(&gpu);
        let cubemap_view = renderer.upload_terrain(&gpu, &terrain);

        // Visibility smoke test uses daylight; a realistic unlit hemisphere is dark.
        let uniforms = PreviewUniforms {
            light_dir: [0.5, 0.7, 1.0],
            ..uniforms()
        };

        let size = 256;
        let pixels = renderer.render(&gpu, &uniforms, &cubemap_view, None, None, size);
        assert_eq!(pixels.len(), (size * size * 4) as usize);

        let non_background: usize = pixels
            .chunks(4)
            .filter(|px| px[0] > 10 || px[1] > 10 || px[2] > 10)
            .count();

        let total_pixels = (size * size) as usize;
        assert!(
            non_background > total_pixels / 4,
            "preview should have visible sphere pixels ({non_background}/{total_pixels})"
        );
    }

    #[test]
    fn plate_motion_bytes_match_shader_layout() {
        assert_eq!(std::mem::size_of::<PlateMotionHeader>(), 16);
        assert_eq!(std::mem::size_of::<PreviewUniforms>() % 16, 0);
        let empty = plate_motion_bytes(&[], 7, 0.5);
        assert_eq!(empty.len(), 16 + 32, "empty upload keeps one array element");
        assert_eq!(&empty[0..4], &0u32.to_ne_bytes());

        let plates = [
            PlateGpu {
                center: [1.0, 0.0, 0.0],
                plate_type: 1.0,
                velocity: [0.0, 0.3, 0.4],
                _pad: 0.0,
            },
            PlateGpu {
                center: [0.0, 1.0, 0.0],
                plate_type: 0.0,
                velocity: [0.0, 0.0, 0.2],
                _pad: 0.0,
            },
        ];
        let bytes = plate_motion_bytes(&plates, 42, 1.0);
        assert_eq!(bytes.len(), 16 + 2 * 32);
        let header: PlateMotionHeader = bytemuck::pod_read_unaligned(&bytes[0..16]);
        assert_eq!(header.count, 2);
        assert_eq!(header.seed, 42);
        assert_eq!(header.warp_strength, 1.0);
        assert!((header.max_speed - 0.5).abs() < 1e-6);
        assert_eq!(&bytes[16..], bytemuck::cast_slice::<PlateGpu, u8>(&plates));
    }

    #[test]
    fn plates_view_draws_boundary_types_and_velocity_arrows() {
        let gpu = GpuContext::new().unwrap();
        let compute = TerrainComputePipeline::new(&gpu);
        let plates = generate_plates(&PlateGenParams {
            seed: 42,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 0.85,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 0,
            continent_size_variety: 0.0,
        });
        let terrain = compute.generate(
            &gpu, &plates, 64, 42, 1.0, 1.2, 8, 0.5, 2.0, 1.0, 0.10, 1.0, 1.0, 9.81, 0.85, 0.2, 1.0,
        );
        let mut renderer = PreviewRenderer::new(&gpu);
        let cubemap_view = renderer.upload_terrain(&gpu, &terrain);
        let settings = PreviewUniforms {
            view_mode: 6,
            ..uniforms()
        };
        let size = 256;
        let count = |pixels: &[u8], test: fn(&[u8]) -> bool| {
            pixels.chunks_exact(4).filter(|px| test(px)).count()
        };
        let convergent = |px: &[u8]| px[0] > 220 && px[1] < 150 && px[2] < 120;
        let divergent = |px: &[u8]| px[0] < 150 && px[1] > 200 && px[2] > 220;
        let arrow = |px: &[u8]| px[0] > 230 && px[1] > 230 && px[2] > 225;

        let without = renderer.render(&gpu, &settings, &cubemap_view, None, None, size);
        assert_eq!(count(&without, arrow), 0, "no arrows without plate data");

        renderer.upload_plates(&gpu, &plates, 42, 1.0);
        let with = renderer.render(&gpu, &settings, &cubemap_view, None, None, size);
        let (c, d, a) = (
            count(&with, convergent),
            count(&with, divergent),
            count(&with, arrow),
        );
        assert!(c > 20, "convergent boundaries drawn: {c}");
        assert!(d > 20, "divergent boundaries drawn: {d}");
        assert!(a > 100, "velocity arrows drawn: {a}");
    }

    #[test]
    fn plates_view_draws_plate_history_features() {
        let gpu = GpuContext::new().unwrap();
        let compute = TerrainComputePipeline::new(&gpu);
        let plates = generate_plates(&PlateGenParams {
            seed: 42,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 0.85,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 0,
            continent_size_variety: 0.0,
        });
        let records = crate::tectonic_history::plate_records(&plates, 42, 1500.0);
        let terrain = compute.generate(
            &gpu, &records, 64, 42, 1.0, 1.2, 8, 0.5, 2.0, 1.0, 0.10, 1.0, 1.0, 9.81, 0.85, 0.2,
            1.0,
        );
        let mut renderer = PreviewRenderer::new(&gpu);
        let cubemap_view = renderer.upload_terrain(&gpu, &terrain);
        renderer.upload_plates(&gpu, &records, 42, 1.0);
        let size = 256;
        let history_pixels = |rotation: [[f32; 4]; 4]| {
            let settings = PreviewUniforms {
                view_mode: 6,
                rotation,
                ..uniforms()
            };
            let pixels = renderer.render(&gpu, &settings, &cubemap_view, None, None, size);
            pixels
                .chunks_exact(4)
                .filter(|px| {
                    let suture = px[0] > 170 && px[1] < 180 && px[2] > 230;
                    let arc = px[0] > 230 && px[1] > 140 && px[1] < 200 && px[2] < 110;
                    let rift = px[0] < 120 && px[1] > 210 && px[2] > 160 && px[2] < 210;
                    suture || arc || rift
                })
                .count()
        };
        let front = history_pixels(uniforms().rotation);
        let back = history_pixels([
            [-1.0, 0.0, 0.0, 0.0],
            [0.0, 1.0, 0.0, 0.0],
            [0.0, 0.0, -1.0, 0.0],
            [0.0, 0.0, 0.0, 1.0],
        ]);
        assert!(
            front + back > 40,
            "history lines drawn: {front} front, {back} back"
        );
    }

    #[test]
    fn polar_cap_previews_are_deterministic_and_respect_the_ice_toggle() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let compute = TerrainComputePipeline::new(&gpu);
        let renderer = PreviewRenderer::new(&gpu);
        let mut coverage_counts = Vec::new();
        let cases = [
            ("earth_seed42", 42, 15.0, 0.41, 0.7),
            ("ice_world_seed7777", 7777, -28.0, 0.41, 0.8),
            ("mars_like_seed42", 42, -42.0, 0.44, 0.1),
            ("warm_high_tilt_seed42", 42, 25.0, 0.85, 0.7),
        ];

        for (name, seed, base_temp_c, axial_tilt_rad, ocean_fraction) in cases {
            let plates = generate_plates(&PlateGenParams {
                seed,
                mass_earth: 1.0,
                ocean_fraction,
                tectonics_factor: 0.85,
                continental_scale: 1.0,
                num_plates_override: 0,
                num_continents: 0,
                continent_size_variety: 0.0,
            });
            let terrain = compute.generate(
                &gpu, &plates, 64, seed, 1.0, 1.2, 8, 0.5, 2.0, 1.0, 0.10, 1.0, 1.0, 9.81, 0.85,
                0.2, 1.0,
            );
            let terrain_view = renderer.upload_terrain(&gpu, &terrain);
            let settings = PreviewUniforms {
                base_temp_c,
                axial_tilt_rad,
                ocean_fraction,
                light_dir: [0.5, 0.7, 1.0],
                view_mode: 12,
                show_clouds: 0.0,
                show_atmosphere_layer: 0.0,
                ..uniforms()
            };
            let first = renderer.render(&gpu, &settings, &terrain_view, None, None, 128);
            assert_eq!(
                first,
                renderer.render(&gpu, &settings, &terrain_view, None, None, 128),
                "{name}"
            );
            let covered: Vec<_> = first
                .chunks_exact(4)
                .enumerate()
                .filter(|(index, pixel)| sphere_mask(128, *index) && pixel[0] > 8)
                .map(|(index, _)| index)
                .collect();
            assert!(
                !covered.is_empty() || name == "warm_high_tilt_seed42",
                "{name}: qualifying climate must form a cap"
            );
            let polar_covered = covered
                .iter()
                .filter(|index| {
                    let y = **index / 128;
                    !(32..96).contains(&y)
                })
                .count();
            if base_temp_c > 0.0 && !covered.is_empty() {
                assert!(
                    polar_covered * 2 > covered.len(),
                    "{name}: temperate-world coverage must remain polar"
                );
            }
            coverage_counts.push((name, covered.len()));

            let no_ice = PreviewUniforms {
                show_ice: 0.0,
                ..settings
            };
            let hidden = renderer.render(&gpu, &no_ice, &terrain_view, None, None, 128);
            assert!(
                hidden
                    .chunks_exact(4)
                    .enumerate()
                    .all(|(index, pixel)| { !sphere_mask(128, index) || pixel[0..3] == [0, 0, 0] }),
                "{name}: show_ice=false must retain base materials"
            );

            let material_settings = PreviewUniforms {
                view_mode: 0,
                ..settings
            };
            let material =
                renderer.render(&gpu, &material_settings, &terrain_view, None, None, 128);
            let base_material = renderer.render(
                &gpu,
                &PreviewUniforms {
                    show_ice: 0.0,
                    ..material_settings
                },
                &terrain_view,
                None,
                None,
                128,
            );
            assert_eq!(
                base_material,
                renderer.render(
                    &gpu,
                    &PreviewUniforms {
                        show_ice: 0.0,
                        ..material_settings
                    },
                    &terrain_view,
                    None,
                    None,
                    128,
                ),
                "{name}: show_ice=false material must be deterministic"
            );
            if !covered.is_empty() {
                assert_ne!(
                    material, base_material,
                    "{name}: cap must affect normal materials"
                );
            }

            let elevation = PreviewUniforms {
                show_biomes: 0.0,
                show_water: 0.0,
                ..material_settings
            };
            assert_eq!(
                renderer.render(&gpu, &elevation, &terrain_view, None, None, 128),
                renderer.render(
                    &gpu,
                    &PreviewUniforms {
                        show_ice: 0.0,
                        ..elevation
                    },
                    &terrain_view,
                    None,
                    None,
                    128,
                ),
                "{name}: pure elevation must ignore polar ice albedo"
            );

            if let Ok(output_dir) = std::env::var("POLAR_CAP_CAPTURE_OUTPUT_DIR") {
                std::fs::create_dir_all(&output_dir).expect("create polar-cap capture directory");
                let preview = renderer.render(
                    &gpu,
                    &PreviewUniforms {
                        view_mode: 0,
                        ..settings
                    },
                    &terrain_view,
                    None,
                    None,
                    512,
                );
                image::save_buffer(
                    std::path::Path::new(&output_dir).join(format!("{name}.png")),
                    &preview,
                    512,
                    512,
                    image::ColorType::Rgba8,
                )
                .expect("save polar-cap preview");
                let coverage = renderer.render(&gpu, &settings, &terrain_view, None, None, 512);
                image::save_buffer(
                    std::path::Path::new(&output_dir).join(format!("{name}_ice_coverage.png")),
                    &coverage,
                    512,
                    512,
                    image::ColorType::Rgba8,
                )
                .expect("save polar-cap coverage");
            }
        }

        let coverage_for = |name| {
            coverage_counts
                .iter()
                .find_map(|(case, count)| (*case == name).then_some(*count))
                .expect("known polar-cap scenario")
        };
        assert!(coverage_for("ice_world_seed7777") > coverage_for("earth_seed42"));
        assert!(coverage_for("mars_like_seed42") < coverage_for("ice_world_seed7777"));
        assert!(coverage_for("warm_high_tilt_seed42") < coverage_for("earth_seed42"));
    }

    #[test]
    fn polar_cap_mask_excludes_highlands_and_keeps_qualifying_lowlands() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let renderer = PreviewRenderer::new(&gpu);
        let resolution = 16;
        let settings = PreviewUniforms {
            // Cold, but short of a snowball, which buries its highlands.
            base_temp_c: -12.0,
            axial_tilt_rad: 0.0,
            view_mode: 12,
            show_clouds: 0.0,
            show_atmosphere_layer: 0.0,
            ..uniforms()
        };
        let render_mask = |height| {
            let terrain = TectonicTerrain {
                faces: std::array::from_fn(|_| vec![height; (resolution * resolution) as usize]),
                resolution,
            };
            let terrain_view = renderer.upload_terrain(&gpu, &terrain);
            renderer.render(&gpu, &settings, &terrain_view, None, None, 128)
        };

        let lowland = render_mask(0.0);
        let highland = render_mask(0.8);
        let highland_without_ice = {
            let terrain = TectonicTerrain {
                faces: std::array::from_fn(|_| vec![0.8; (resolution * resolution) as usize]),
                resolution,
            };
            let terrain_view = renderer.upload_terrain(&gpu, &terrain);
            renderer.render(
                &gpu,
                &PreviewUniforms {
                    show_ice: 0.0,
                    ..settings
                },
                &terrain_view,
                None,
                None,
                128,
            )
        };

        assert!(
            lowland
                .chunks_exact(4)
                .enumerate()
                .any(|(index, pixel)| sphere_mask(128, index) && pixel[0] > 8),
            "qualifying polar lowland must retain cap coverage"
        );
        assert!(
            highland == highland_without_ice,
            "high-altitude polar terrain must be unchanged when only the polar cap mask is enabled"
        );
        assert_eq!(
            highland,
            render_mask(0.8),
            "highland cap mask must be deterministic"
        );
    }

    /// Past the terminator only the sky lights the ground, and ozone leaves
    /// that light blue.
    #[test]
    fn twilight_reaches_past_the_terminator() {
        let gpu = GpuContext::new().unwrap();
        let renderer = PreviewRenderer::new(&gpu);
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![0.1; 32 * 32]),
            resolution: 32,
        };
        let terrain_view = renderer.upload_terrain(&gpu, &terrain);
        let size = 200usize;
        let pixel = |density: f32| {
            let settings = PreviewUniforms {
                light_dir: [1.0, 0.0, 0.0],
                atmosphere_density: density,
                atmosphere_height: 0.015,
                show_atmosphere_layer: 1.0,
                ozone: 1.0,
                ..uniforms()
            };
            let pixels = renderer.render(&gpu, &settings, &terrain_view, None, None, size as u32);
            // Four degrees into the night: sin 4 degrees left of the centre.
            let x = (size as f32 * (0.5 - 0.5 * 0.85 * 0.07)) as usize;
            let index = (size / 2 * size + x) * 4;
            [pixels[index], pixels[index + 1], pixels[index + 2]]
        };
        let (bare, aired) = (pixel(0.0), pixel(1.0));
        assert!(aired[2] > bare[2] + 3, "{bare:?} {aired:?}");
        assert!(aired[2] > aired[0], "{aired:?}");
    }

    #[test]
    fn a_close_star_melts_the_day_side_and_the_night_side_keeps_glowing_cracks() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let renderer = PreviewRenderer::new(&gpu);
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![0.1; 256]),
            resolution: 16,
        };
        let terrain_view = renderer.upload_terrain(&gpu, &terrain);
        // Mean colour of the left (night) and right (day) half of the disk.
        let halves = |insolation: f32| {
            let settings = PreviewUniforms {
                show_clouds: 0.0,
                ocean_level: -1.0,
                atmosphere_density: 0.0,
                light_dir: [1.0, 0.0, 0.0],
                rocky: RockyUniforms {
                    regolith: 1.0,
                    airless: 1.0,
                    insolation,
                    ..Default::default()
                },
                ..uniforms()
            };
            let image = renderer.render(&gpu, &settings, &terrain_view, None, None, 128);
            [40..60, 72..100].map(|columns: std::ops::Range<usize>| {
                let mut sum = [0.0f32; 3];
                for y in 50..78 {
                    for x in columns.clone() {
                        for (channel, total) in sum.iter_mut().enumerate() {
                            *total += f32::from(image[(y * 128 + x) * 4 + channel]);
                        }
                    }
                }
                sum.map(|total| total / (28 * columns.len()) as f32)
            })
        };
        let [cold_night, cold_day] = halves(7.0);
        let [hot_night, hot_day] = halves(3500.0);
        assert!(
            hot_day[0] > 1.8 * hot_day[2],
            "magma glows orange: {hot_day:?}"
        );
        assert!(
            cold_day[0] < 1.4 * cold_day[2],
            "Mercury stays grey: {cold_day:?}"
        );
        assert!(
            hot_night[0] > cold_night[0] + 1.0,
            "{hot_night:?} {cold_night:?}"
        );
        assert!(hot_night[0] < 0.5 * hot_day[0], "{hot_night:?} {hot_day:?}");
    }

    #[test]
    fn haze_hides_the_ground_and_reaches_past_the_limb() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let renderer = PreviewRenderer::new(&gpu);
        let render = |height: f32, haze: f32| {
            let terrain = TectonicTerrain {
                faces: std::array::from_fn(|_| vec![height; 256]),
                resolution: 16,
            };
            let terrain_view = renderer.upload_terrain(&gpu, &terrain);
            let settings = PreviewUniforms {
                show_clouds: 0.0,
                atmosphere_density: 0.1,
                atmosphere_height: 0.1,
                light_dir: [0.0, 0.0, 1.0],
                haze,
                haze_tint: 1.0,
                ..uniforms()
            };
            renderer.render(&gpu, &settings, &terrain_view, None, None, 128)
        };
        let largest_step = |a: &[u8], b: &[u8]| {
            a.iter()
                .zip(b)
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .expect("pixels")
        };
        let (land, sea) = (render(0.5, 0.0), render(-0.9, 0.0));
        assert!(largest_step(&land, &sea) > 20, "clear air shows the ground");
        let (hazy_land, hazy_sea) = (render(0.5, 1.0), render(-0.9, 1.0));
        assert!(
            largest_step(&hazy_land, &hazy_sea) <= 3,
            "opaque haze hides what lies below"
        );
        let lit = |image: &[u8]| image.chunks_exact(4).filter(|p| p[0] > 60).count();
        assert!(lit(&hazy_land) > lit(&land), "smog stands above the limb");
    }

    #[test]
    fn a_near_camera_sees_the_ground_and_the_sun_where_they_are() {
        use crate::camera::Camera;

        let gpu = GpuContext::new().expect("GPU init failed");
        let renderer = PreviewRenderer::new(&gpu);
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![0.2; 1024]),
            resolution: 32,
        };
        let view = renderer.upload_terrain(&gpu, &terrain);
        let size = 256;
        let (distance, zoom, pan) = (1.5f32, 2.0, [0.3, 1.8]);
        let edge = (1.0 / distance).asin();
        let planet = PreviewUniforms {
            camera_distance: distance,
            zoom,
            pan_x: pan[0],
            pan_y: pan[1],
            show_clouds: 0.0,
            show_cloud_shadows: 0.0,
            atmosphere_density: 0.0,
            // Two degrees above the edge at the top of the picture.
            star_radius: 0.01,
            light_dir: [0.0, -(edge + 0.035).sin(), -(edge + 0.035).cos()],
            ..uniforms()
        };
        let camera = Camera {
            distance,
            zoom,
            pan,
        };
        let place = |index: usize| {
            [index as u32 % size, index as u32 / size]
                .map(|pixel| (pixel as f32 + 0.5) / size as f32)
        };

        let albedo = PreviewUniforms {
            view_mode: 19,
            star_radius: 0.0,
            ..planet
        };
        let ground = renderer.render(&gpu, &albedo, &view, None, None, size);
        let wrong = ground
            .chunks(4)
            .enumerate()
            .filter(|(index, pixel)| {
                // Stars are bright too, so look at the ground only.
                camera.ground_at(place(*index)).is_some() && pixel[1] < 20
            })
            .count();
        assert!(wrong < 40, "{wrong} pixels show no ground");

        let sky = renderer.render(&gpu, &planet, &view, None, None, size);
        let bright: Vec<[f32; 2]> = sky
            .chunks(4)
            .enumerate()
            .filter(|(_, pixel)| pixel[..3].iter().all(|&channel| channel > 245))
            .map(|(index, _)| place(index))
            .collect();
        assert!(!bright.is_empty(), "no sun");
        let count = bright.len() as f32;
        let middle = [0, 1].map(|axis| bright.iter().map(|at| at[axis]).sum::<f32>() / count);
        // Straight above the planet's edge, which stands 1 from the middle.
        let below = |tangent: f32| {
            let y = middle[1] + tangent;
            camera.ground_at([middle[0], y]).is_some()
        };
        assert!(
            (middle[0] - (0.5 + 0.425 * pan[0])).abs() < 0.03,
            "{middle:?}"
        );
        assert!(!below(0.0) && below(0.1), "{middle:?}");

        // The disk is far brighter than white, and its edge is smooth still.
        let large = PreviewUniforms {
            star_radius: 0.03,
            light_dir: [0.0, -(edge + 0.1).sin(), -(edge + 0.1).cos()],
            ..planet
        };
        let around = |star_glare: f32| {
            let glare = PreviewUniforms {
                star_glare,
                ..large
            };
            let sky = renderer.render(&gpu, &glare, &view, None, None, size);
            let inside = sky.chunks(4).filter(|pixel| pixel[1] > 235).count();
            let partly = sky
                .chunks(4)
                .filter(|pixel| (20..220).contains(&pixel[1]))
                .count();
            (inside as f32, partly as f32)
        };
        let (inside, partly) = around(0.0);
        // About one pixel all around the disk.
        let rim = (inside * 4.0 * std::f32::consts::PI).sqrt();
        assert!(partly > 0.5 * rim, "{inside} {partly}");
        assert!(around(1.0).1 > 2.0 * partly, "no glare");

        // A sun off to the side leaves nothing in the sky, not even where it
        // is a quarter turn away.
        let wide = Camera {
            zoom: 0.4,
            pan: [0.0, 0.0],
            ..camera
        };
        let sky_with = |star_radius: f32| {
            let aside = PreviewUniforms {
                star_radius,
                light_dir: [0.93, 0.19, 0.28],
                zoom: wide.zoom,
                pan_x: 0.0,
                pan_y: 0.0,
                ..planet
            };
            let picture = renderer.render(&gpu, &aside, &view, None, None, size);
            (0..picture.len() / 4)
                .filter(|&index| {
                    let [x, y] = place(index);
                    // Clear of the planet's edge, which the disk's size lights.
                    (x - 0.5).hypot(y - 0.5) > 0.2 && wide.ground_at([x, y]).is_none()
                })
                .map(|index| u32::from(picture[index * 4]))
                .sum::<u32>()
        };
        assert_eq!(sky_with(0.01), sky_with(0.0));
    }

    #[test]
    fn high_layers_brighten_the_edge_of_the_night_side() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let renderer = PreviewRenderer::new(&gpu);
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![-0.4; 1024]),
            resolution: 32,
        };
        let view = renderer.upload_terrain(&gpu, &terrain);
        let size = 192;
        let picture = |layer: AirLayer, light_dir: [f32; 3]| {
            let mut planet = PreviewUniforms {
                show_clouds: 0.0,
                show_cloud_shadows: 0.0,
                axial_tilt_rad: 0.0,
                light_dir,
                ..uniforms()
            };
            planet.high_layers[0] = layer;
            renderer.render(&gpu, &planet, &view, None, None, size)
        };
        // Green light added per pixel where `inside` holds, from the middle
        // of the disk in planet radii.
        let added = |layer: AirLayer, light_dir: [f32; 3], inside: &dyn Fn(f32, f32) -> bool| {
            let with = picture(layer, light_dir);
            let without = picture(AirLayer::default(), light_dir);
            let (mut sum, mut count) = (0.0, 0.0);
            for (index, (a, b)) in with.chunks(4).zip(without.chunks(4)).enumerate() {
                let x = (index as u32 % size) as f32 + 0.5 - size as f32 * 0.5;
                let y = (index as u32 / size) as f32 + 0.5 - size as f32 * 0.5;
                let unit = size as f32 * 0.425;
                if inside(x / unit, y / unit) {
                    sum += f32::from(a[1]) - f32::from(b[1]);
                    count += 1.0;
                }
            }
            sum / count
        };
        let edge = |x: f32, y: f32| (1.0..1.02).contains(&x.hypot(y));
        let middle = |x: f32, y: f32| x.hypot(y) < 0.5;
        let night = [0.0, 0.0, -1.0];
        let glow = AirLayer {
            radius: 1.015,
            spread: 0.004,
            color: [0.3, 1.0, 0.3],
            glow: 0.01,
            ..AirLayer::default()
        };
        let (rim, disk) = (added(glow, night, &edge), added(glow, night, &middle));
        assert!(rim > 2.0 * disk && disk > 1.0, "{rim} {disk}");
        assert_eq!(added(glow, [0.0, 0.0, 1.0], &middle), 0.0, "by day");

        // Ice over one pole, lit by a sun just behind the planet's edge.
        let ice = AirLayer {
            radius: 1.015,
            spread: 0.001,
            depth: 0.05,
            color: [0.4, 0.7, 1.0],
            from_latitude: 0.8,
            hemisphere: 1.0,
            ..AirLayer::default()
        };
        let sun = [1.0, 0.0, -0.05];
        let north = added(ice, sun, &|x, y| edge(x, y) && y > 0.95);
        let south = added(ice, sun, &|x, y| edge(x, y) && y < -0.95);
        assert!(north > 5.0, "{north}");
        assert_eq!(south, 0.0);
    }

    #[test]
    fn auroras_glow_over_the_night_side_in_the_colours_of_the_air() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let renderer = PreviewRenderer::new(&gpu);
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![-0.4; 1024]),
            resolution: 32,
        };
        let view = renderer.upload_terrain(&gpu, &terrain);
        // The magnetic pole faces the viewer.
        let earth = PreviewUniforms {
            show_clouds: 0.0,
            show_cloud_shadows: 0.0,
            light_dir: [0.0, 0.0, -1.0],
            ..uniforms()
        };
        let aurora = AuroraUniforms {
            strength: 1.0,
            pole: [0.0, 0.0, 1.0],
            inner_night: 0.30,
            inner_noon: 0.26,
            outer_night: 0.52,
            outer_noon: 0.34,
            base: 0.0165,
            scale: 0.0038,
            top: 1.055,
            oxygen: 1.0,
            nitrogen: 1.0,
            ..AuroraUniforms::default()
        };
        let size = 192;
        let picture = |aurora: AuroraUniforms, light_dir: [f32; 3]| {
            let planet = PreviewUniforms {
                aurora,
                light_dir,
                ..earth
            };
            renderer.render(&gpu, &planet, &view, None, None, size)
        };
        // Light added in a ring around the pole and at the pole itself.
        let added = |aurora: AuroraUniforms, light_dir: [f32; 3]| {
            let with = picture(aurora, light_dir);
            let without = picture(AuroraUniforms::default(), light_dir);
            let mut ring = [0i32; 3];
            let mut cap = 0i32;
            for (index, (a, b)) in with.chunks(4).zip(without.chunks(4)).enumerate() {
                let x = (index as u32 % size) as f32 + 0.5 - size as f32 * 0.5;
                let y = (index as u32 / size) as f32 + 0.5 - size as f32 * 0.5;
                let radius = x.hypot(y) / (size as f32 * 0.425);
                for channel in 0..3 {
                    let more = i32::from(a[channel]) - i32::from(b[channel]);
                    if (0.2..0.6).contains(&radius) {
                        ring[channel] += more;
                    } else if radius < 0.1 {
                        cap += more;
                    }
                }
            }
            (ring, cap)
        };
        let night = [0.0, 0.0, -1.0];
        let (green, cap) = added(aurora, night);
        assert!(green[1] > 10_000, "{green:?}");
        assert!(
            2 * green[1] > 3 * green[0] && green[1] > green[2],
            "{green:?}"
        );
        assert!(
            cap * 20 < green[1],
            "{cap} at the pole, {green:?} in the oval"
        );
        let hydrogen = AuroraUniforms {
            oxygen: 0.0,
            nitrogen: 0.0,
            hydrogen: 1.0,
            ..aurora
        };
        let (rose, _) = added(hydrogen, night);
        assert!(rose[0] > rose[2] && rose[2] > rose[1], "{rose:?}");
        assert_eq!(added(aurora, [0.0, 0.0, 1.0]).0, [0; 3], "by day");
    }

    #[test]
    fn the_first_picture_shows_the_same_planet_without_clouds() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let complete = PreviewRenderer::new(&gpu);
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|face| {
                (0..1024)
                    .map(|i| ((i * 37 + face * 11) % 97) as f32 / 97.0 - 0.4)
                    .collect()
            }),
            resolution: 32,
        };
        let earth = uniforms();
        let planets = [
            earth,
            PreviewUniforms {
                rocky: RockyUniforms {
                    regolith: 1.0,
                    airless: 1.0,
                    crater_age_gyr: 4.0,
                    ..earth.rocky
                },
                ring_inner: 1.3,
                ring_outer: 2.0,
                ..earth
            },
            PreviewUniforms {
                giant: GiantUniforms {
                    envelope: 1.0,
                    ..earth.giant
                },
                haze: 0.3,
                ..earth
            },
        ];
        for planet in planets {
            let key = PipelineKey {
                format: wgpu::TextureFormat::Rgba8UnormSrgb,
                view_mode: 0,
                parts: Parts::without_clouds(&planet),
            };
            let first = PreviewRenderer::new(&gpu);
            first.pipelines.borrow_mut().insert(
                key,
                PipelineSlot::Ready(create_pipeline(
                    &gpu.device,
                    &first.shader_source,
                    &first.pipeline_layout,
                    key,
                )),
            );
            let clouds_hidden = PreviewUniforms {
                show_clouds: 0.0,
                show_cloud_shadows: 0.0,
                ..planet
            };
            let view = first.upload_terrain(&gpu, &terrain);
            let expected = complete.render(&gpu, &clouds_hidden, &view, None, None, 128);
            let shown = first.render(&gpu, &planet, &view, None, None, 128);
            let largest_step = shown
                .iter()
                .zip(&expected)
                .map(|(a, b)| a.abs_diff(*b))
                .max();
            assert!(largest_step <= Some(1), "{:?}: {largest_step:?}", key.parts);
        }
    }

    #[test]
    fn kept_clouds_look_the_same_as_newly_drawn_ones() {
        const SIZE: u32 = 128;
        let gpu = Arc::new(GpuContext::new().expect("GPU init failed"));
        let mut renderer = PreviewRenderer::new(&gpu);
        renderer.resize_target(&gpu, SIZE, |_| {});
        renderer.upload_cloud_synthesis(
            &gpu,
            &CloudSynthesisGpu {
                control: [1.0, 0.0, 1.0, 1.0],
                climate: [30.0, 60.0, 45.0, 1.0],
                ..CloudSynthesisGpu::disabled()
            },
        );
        let terrain = renderer.upload_cubemap_r16(&gpu, &std::array::from_fn(|_| vec![0.0; 4]), 2);
        let faces = |texel: [f32; 4]| std::array::from_fn(|_| texel.repeat(4));
        let mass = renderer.upload_cubemap_rgba16(&gpu, &faces([0.05, 0.02, 0.01, 0.5]), 2);
        let geometry = renderer.upload_cubemap_rgba16(&gpu, &faces([1.0, 2.5, 8.0, 12.0]), 2);
        let weather = Some((&mass, &geometry));

        // Draws one interactive frame, and returns it with a picture that
        // never reuses clouds.
        let frames = |uniforms: &PreviewUniforms| {
            renderer.render_interactive(&gpu, uniforms, &terrain, None, weather, None);
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            let readback = encode_readback(&gpu, &mut encoder, &renderer.target, SIZE);
            gpu.queue.submit(Some(encoder.finish()));
            let kept = async {
                crate::gpu::map_read(&gpu, readback.slice(..), None).await?;
                Ok::<_, String>(read_rows(&readback, SIZE))
            };
            let new = renderer.capture(&gpu, uniforms, &terrain, None, weather, SIZE);
            (
                pollster::block_on(kept).expect("interactive frame"),
                pollster::block_on(new).expect("captured frame"),
            )
        };
        let columns = || {
            let kept = renderer.cloud_columns.borrow();
            kept.as_ref().map(|(_, columns)| columns.depth.clone())
        };
        let start = PreviewUniforms {
            show_clouds: 1.0,
            show_cloud_shadows: 1.0,
            zoom: 3.0,
            ..uniforms()
        };
        let (kept, new) = frames(&start);
        assert_eq!(kept, new);
        let first = columns().expect("synthesized clouds are kept");

        let relit = PreviewUniforms {
            light_dir: [0.9, 0.1, 0.4],
            ..start
        };
        let (kept, new) = frames(&relit);
        assert_eq!(kept, new, "another light");
        assert_eq!(columns(), Some(first));

        for (change, uniforms) in [
            (
                "pan",
                PreviewUniforms {
                    pan_x: 0.3,
                    ..relit
                },
            ),
            ("zoom", PreviewUniforms { zoom: 9.0, ..relit }),
            (
                "cover",
                PreviewUniforms {
                    cloud_coverage: 0.9,
                    ..relit
                },
            ),
        ] {
            let (kept, new) = frames(&uniforms);
            assert_eq!(kept, new, "{change}");
        }
        renderer.clouds_changed();
        assert_eq!(columns(), None);
    }

    #[test]
    fn hidden_synthesized_clouds_still_cast_shadows() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let renderer = PreviewRenderer::new(&gpu);
        renderer.upload_cloud_synthesis(
            &gpu,
            &CloudSynthesisGpu {
                control: [1.0, 0.0, 1.0, 1.0],
                climate: [30.0, 60.0, 45.0, 1.0],
                ..CloudSynthesisGpu::disabled()
            },
        );
        let terrain = renderer.upload_cubemap_r16(&gpu, &std::array::from_fn(|_| vec![0.0; 4]), 2);
        let faces = |texel: [f32; 4]| std::array::from_fn(|_| texel.repeat(4));
        let mass = renderer.upload_cubemap_rgba16(&gpu, &faces([0.05, 0.02, 0.01, 0.5]), 2);
        let geometry = renderer.upload_cubemap_rgba16(&gpu, &faces([1.0, 2.5, 8.0, 12.0]), 2);
        let brightness = |show_cloud_shadows| {
            let settings = PreviewUniforms {
                show_clouds: 0.0,
                show_cloud_shadows,
                ..uniforms()
            };
            let weather = Some((&mass, &geometry));
            let pixels = renderer.render(&gpu, &settings, &terrain, None, weather, 128);
            pixels.iter().map(|&value| u64::from(value)).sum::<u64>()
        };
        let (shaded, open) = (brightness(1.0), brightness(0.0));
        assert!(shaded < open, "with shadows {shaded}, without {open}");
    }

    #[test]
    fn the_shader_has_every_part_that_can_be_left_out() {
        let source = include_str!("shaders/preview_cubemap.wgsl");
        assert_eq!(Parts::ALL.apply(source), source);
        let none = Parts {
            clouds: false,
            cloud_columns: false,
            giant: false,
            rock: false,
            haze: false,
            rings: false,
            aurora: false,
            high_layers: false,
        };
        assert_eq!(none.apply(source).matches(": bool = false;").count(), 8);
    }

    #[test]
    fn land_material_fixtures_are_deterministic_and_keep_dry_summits_rougher() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let renderer = PreviewRenderer::new(&gpu);
        let resolution = 32;
        let render_fixture = |height, settings: PreviewUniforms| {
            let terrain = TectonicTerrain {
                faces: std::array::from_fn(|_| vec![height; (resolution * resolution) as usize]),
                resolution,
            };
            let terrain_view = renderer.upload_terrain(&gpu, &terrain);
            renderer.render(&gpu, &settings, &terrain_view, None, None, 128)
        };
        let fixture = |base_temp_c, ocean_fraction| PreviewUniforms {
            base_temp_c,
            ocean_fraction,
            show_clouds: 0.0,
            show_atmosphere_layer: 0.0,
            ..uniforms()
        };

        let cases = [
            ("earth", fixture(15.0, 0.7), 0.20),
            ("mars", fixture(8.0, 0.05), 0.65),
            ("ice_world", fixture(-25.0, 0.8), 0.45),
            ("high_altitude", fixture(15.0, 0.8), 0.80),
        ];
        let mut rendered = Vec::new();
        for (name, settings, height) in cases {
            let first = render_fixture(height, settings);
            assert_eq!(first, render_fixture(height, settings), "{name}");
            rendered.push(first);
        }
        for pair in rendered.windows(2) {
            assert_ne!(pair[0], pair[1], "fixture materials must remain distinct");
        }

        let albedo = PreviewUniforms {
            view_mode: 19,
            ..fixture(22.0, 0.7)
        };
        let first = render_fixture(0.20, albedo);
        assert_ne!(
            first,
            render_fixture(
                0.20,
                PreviewUniforms {
                    surface_seed: 73,
                    ..albedo
                }
            ),
            "planet seed must alter the surface with fixed terrain"
        );
        assert_eq!(
            first,
            render_fixture(
                0.20,
                PreviewUniforms {
                    cloud_seed: 999,
                    ..albedo
                }
            ),
            "cloud seed must not recolor the ground"
        );

        let mean_roughness = |pixels: &[u8]| {
            pixels
                .chunks_exact(4)
                .enumerate()
                .filter(|(index, _)| sphere_mask(128, *index))
                .map(|(_, pixel)| srgb_to_linear(pixel[0]))
                .sum::<f32>()
                / pixels
                    .chunks_exact(4)
                    .enumerate()
                    .filter(|(index, _)| sphere_mask(128, *index))
                    .count() as f32
        };
        let roughness_settings = PreviewUniforms {
            view_mode: 7,
            ..fixture(15.0, 0.8)
        };
        let flat_roughness = render_fixture(0.80, roughness_settings);
        let dry_roughness = render_fixture(
            0.80,
            PreviewUniforms {
                show_ice: 0.0,
                ..roughness_settings
            },
        );
        assert!(
            mean_roughness(&flat_roughness) < mean_roughness(&dry_roughness),
            "bare rock must remain rougher than retained mountain snow"
        );

        let high_altitude = fixture(15.0, 0.8);
        let snow_on = render_fixture(0.80, high_altitude);
        let snow_off = render_fixture(
            0.80,
            PreviewUniforms {
                show_ice: 0.0,
                ..high_altitude
            },
        );
        assert_ne!(snow_on, snow_off, "show_ice must control mountain snow");
        assert_eq!(
            snow_off,
            render_fixture(
                0.80,
                PreviewUniforms {
                    show_ice: 0.0,
                    ..high_altitude
                },
            ),
            "show_ice=false mountain material must be deterministic"
        );

        let pure_elevation = PreviewUniforms {
            show_biomes: 0.0,
            show_water: 0.0,
            ..high_altitude
        };
        assert_eq!(
            render_fixture(0.80, pure_elevation),
            render_fixture(
                0.80,
                PreviewUniforms {
                    show_ice: 0.0,
                    ..pure_elevation
                },
            ),
            "pure elevation must be bit-identical with mountain snow disabled"
        );

        let luminance = |pixel: &[u8]| {
            0.2126 * srgb_to_linear(pixel[0])
                + 0.7152 * srgb_to_linear(pixel[1])
                + 0.0722 * srgb_to_linear(pixel[2])
        };
        let p99 = percentile(
            snow_on
                .chunks_exact(4)
                .enumerate()
                .filter(|(index, _)| sphere_mask(128, *index))
                .map(|(_, pixel)| luminance(pixel))
                .collect(),
            0.99,
        );
        assert!(p99 < 0.95, "high-altitude snow p99 luminance={p99:.3}");

        let white = |index: usize| {
            sphere_mask(128, index) && luminance(&snow_on[index * 4..index * 4 + 4]) > 0.85
        };
        let mut visited = vec![false; 128 * 128];
        let mut largest_white_region = 0;
        for index in 0..visited.len() {
            if visited[index] || !white(index) {
                continue;
            }
            let mut region = 0;
            let mut frontier = vec![index];
            visited[index] = true;
            while let Some(current) = frontier.pop() {
                region += 1;
                let x = current % 128;
                let y = current / 128;
                for neighbor in [
                    x.checked_sub(1).map(|x| y * 128 + x),
                    (x + 1 < 128).then_some(y * 128 + x + 1),
                    y.checked_sub(1).map(|y| y * 128 + x),
                    (y + 1 < 128).then_some((y + 1) * 128 + x),
                ]
                .into_iter()
                .flatten()
                {
                    if !visited[neighbor] && white(neighbor) {
                        visited[neighbor] = true;
                        frontier.push(neighbor);
                    }
                }
            }
            largest_white_region = largest_white_region.max(region);
        }
        assert!(
            largest_white_region < 128 * 128 / 3,
            "mountain snow must not form a contiguous white-out ({largest_white_region} pixels)"
        );
    }

    #[test]
    fn cloud_visibility_and_shadow_toggle_plumbing_are_independent() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![0.0; 16 * 16]),
            resolution: 16,
        };
        let renderer = PreviewRenderer::new(&gpu);
        let terrain_view = renderer.upload_terrain(&gpu, &terrain);
        let wind = WindFieldPipeline::new(&gpu).expect("dynamics unavailable");
        let dynamics = wind.create_textures(&gpu, 16, &terrain, 0.0);
        wind.generate_gpu(
            &gpu, &terrain, &dynamics, 42, 0.0, 0.4, 0.5, 1.0, 15.0, 1.0, 1.0,
        );
        let weather_pipeline = WeatherFieldPipeline::new(&gpu).expect("weather unavailable");

        let mut cloud_off = uniforms();
        cloud_off.cloud_coverage = 1.0;
        cloud_off.show_cities = 1.0;
        cloud_off.night_lights = 1.0;
        cloud_off.light_dir = [-1.0, 0.0, -0.2];
        cloud_off.show_cloud_shadows = 0.0;
        let expected = renderer.render(
            &gpu,
            &cloud_off,
            &terrain_view,
            Some(&dynamics.wind_continentality),
            None,
            64,
        );

        let mut cloud_on_without_weather = cloud_off;
        cloud_on_without_weather.show_clouds = 1.0;
        assert_eq!(
            renderer.render(
                &gpu,
                &cloud_on_without_weather,
                &terrain_view,
                Some(&dynamics.wind_continentality),
                None,
                64,
            ),
            expected
        );

        for (moisture, coverage) in [(0.0, 1.0), (1.0, 0.0)] {
            let weather = weather_pipeline.create_textures(&gpu, 16);
            weather_pipeline.generate(
                &gpu,
                WeatherSnapshot {
                    face: 0,
                    resolution: 16,
                    seed: 42,
                    storm_count: 8,
                    surface_seed: 42,
                    ocean_fraction: 0.7,
                    transport_resolution: 384,
                    coverage,
                    moisture,
                    surface_pressure_bar: 1.0,
                    base_temp_c: 15.0,
                    ocean_level: 0.0,
                    axial_tilt_rad: 0.4,
                    season: 0.5,
                    storm_size: 2.0,
                    radius_km: 6371.0,
                    rotation_rate_rad_s: std::f32::consts::TAU / 86400.0,
                    wind_scale: 1.0,
                },
                &terrain,
                &dynamics,
                &weather,
            );
            let mut cloud_on = cloud_off;
            cloud_on.show_clouds = 1.0;
            cloud_on.cloud_coverage = coverage;
            let actual = renderer.render(
                &gpu,
                &cloud_on,
                &terrain_view,
                Some(&dynamics.wind_continentality),
                Some((&weather.mass, &weather.geometry)),
                64,
            );
            assert_eq!(actual, expected, "moisture={moisture}, coverage={coverage}");
        }

        // This is a plumbing fixture: use a physically sourced marine deck rather
        // than relying on vapor generation over the flat land render surface.
        let dense_terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![-0.1; 16 * 16]),
            resolution: 16,
        };
        let dense_dynamics =
            wind.create_test_textures(&gpu, 16, |_| ([0.0, 0.0, 0.0, 0.0], 1025.0));
        let dense_snapshot = WeatherSnapshot {
            face: 0,
            resolution: 16,
            seed: 42,
            storm_count: 0,
            surface_seed: 42,
            ocean_fraction: 0.7,
            transport_resolution: 384,
            coverage: 0.75,
            moisture: 1.0,
            surface_pressure_bar: 1.0,
            base_temp_c: 5.0,
            ocean_level: 0.0,
            axial_tilt_rad: 0.4,
            season: 0.5,
            storm_size: 1.0,
            radius_km: 6371.0,
            rotation_rate_rad_s: std::f32::consts::TAU / 86400.0,
            wind_scale: 0.0,
        };
        let dense_weather = weather_pipeline.create_textures(&gpu, 16);
        weather_pipeline.generate(
            &gpu,
            dense_snapshot,
            &dense_terrain,
            &dense_dynamics,
            &dense_weather,
        );
        assert!(
            dense_weather
                .read_mass(&gpu)
                .chunks_exact(4)
                .any(|mass| mass[0] > 0.01),
            "dense shadow fixture must contain low cloud mass"
        );

        let mut hidden_cloud_shadows = cloud_off;
        hidden_cloud_shadows.show_cloud_shadows = 1.0;
        let hidden_shadow = renderer.render(
            &gpu,
            &hidden_cloud_shadows,
            &terrain_view,
            Some(&dynamics.wind_continentality),
            Some((&dense_weather.mass, &dense_weather.geometry)),
            64,
        );
        assert!(
            hidden_shadow
                .chunks_exact(4)
                .zip(expected.chunks_exact(4))
                .enumerate()
                .any(|(index, (shadowed, clear))| sphere_mask(64, index) && shadowed != clear)
        );
        assert!(
            hidden_shadow
                .chunks_exact(4)
                .zip(expected.chunks_exact(4))
                .enumerate()
                .all(|(index, (shadowed, clear))| sphere_mask(64, index) || shadowed == clear)
        );

        assert_eq!(
            renderer.render(
                &gpu,
                &cloud_off,
                &terrain_view,
                Some(&dynamics.wind_continentality),
                Some((&dense_weather.mass, &dense_weather.geometry)),
                64,
            ),
            expected,
            "hidden clouds must not block city lights"
        );

        let mut transparent_clouds = cloud_off;
        transparent_clouds.show_clouds = 1.0;
        transparent_clouds.cloud_opacity = 0.0;
        assert_eq!(
            renderer.render(
                &gpu,
                &transparent_clouds,
                &terrain_view,
                Some(&dynamics.wind_continentality),
                Some((&dense_weather.mass, &dense_weather.geometry)),
                64,
            ),
            expected,
            "zero-opacity clouds must not cast shadows or block city lights"
        );

        let mut limb_clear = cloud_off;
        limb_clear.planet_radius_km = 500.0;
        limb_clear.atmosphere_density = 1.0;
        limb_clear.atmosphere_height = 0.05;
        limb_clear.show_atmosphere_layer = 1.0;
        let size = 128;
        let clear_limb = renderer.render(
            &gpu,
            &limb_clear,
            &terrain_view,
            Some(&dynamics.wind_continentality),
            Some((&dense_weather.mass, &dense_weather.geometry)),
            size,
        );
        let mut cloudy_uniforms = limb_clear;
        cloudy_uniforms.show_clouds = 1.0;
        cloudy_uniforms.show_cloud_shadows = 1.0;
        let cloudy_limb = renderer.render(
            &gpu,
            &cloudy_uniforms,
            &terrain_view,
            Some(&dynamics.wind_continentality),
            Some((&dense_weather.mass, &dense_weather.geometry)),
            size,
        );
        let limb_radius_squared = |index: usize| {
            let x = (index % size as usize) as f32 + 0.5;
            let y = (index / size as usize) as f32 + 0.5;
            let ndc = [
                ((x / size as f32 - 0.5) * 2.0) / 0.85,
                ((y / size as f32 - 0.5) * 2.0) / 0.85,
            ];
            ndc[0] * ndc[0] + ndc[1] * ndc[1]
        };
        let changed_limb_pixels = clear_limb
            .chunks_exact(4)
            .zip(cloudy_limb.chunks_exact(4))
            .enumerate()
            .filter(|(index, (clear, cloudy))| limb_radius_squared(*index) > 1.0 && clear != cloudy)
            .count();
        assert!(
            changed_limb_pixels > 0,
            "clouds must contribute outside the solid planet limb"
        );

        cloudy_uniforms.show_cloud_shadows = 0.0;
        let no_surface_shadows = renderer.render(
            &gpu,
            &cloudy_uniforms,
            &terrain_view,
            Some(&dynamics.wind_continentality),
            Some((&dense_weather.mass, &dense_weather.geometry)),
            size,
        );
        let surface_changes = cloudy_limb
            .chunks_exact(4)
            .zip(no_surface_shadows.chunks_exact(4))
            .enumerate()
            .filter(|(index, (with_shadows, without_shadows))| {
                limb_radius_squared(*index) < 1.0 && with_shadows != without_shadows
            })
            .count();
        assert!(
            surface_changes > 0,
            "cloud shadow toggle must have a bounded nonzero surface effect; strength and low-sun quality belong to U4"
        );

        // A pixel across the edge also shows some shaded ground.
        let half_diagonal = std::f32::consts::FRAC_1_SQRT_2 * 2.0 / 0.85 / size as f32;
        for (index, (with_shadows, without_shadows)) in cloudy_limb
            .chunks_exact(4)
            .zip(no_surface_shadows.chunks_exact(4))
            .enumerate()
        {
            if limb_radius_squared(index).sqrt() > 1.0 + half_diagonal {
                assert_eq!(with_shadows, without_shadows, "limb clouds changed");
            }
        }
    }

    #[test]
    #[ignore]
    fn u4_visual_and_perf_evidence_768() {
        use std::time::Instant;

        const SIZE: u32 = 768;
        const WEATHER_RESOLUTION: u32 = 64;
        const FRAME_COUNT: usize = 20;

        let gpu = GpuContext::new().expect("GPU init failed");
        println!(
            "U4 visual/perf adapter={} backend={:?} vendor={:#06x} device={:#06x} type={:?} driver={} driver_info={}",
            gpu.adapter_info.name,
            gpu.adapter_info.backend,
            gpu.adapter_info.vendor,
            gpu.adapter_info.device,
            gpu.adapter_info.device_type,
            gpu.adapter_info.driver,
            gpu.adapter_info.driver_info,
        );
        let normalize_fingerprint = |value: &str| {
            value
                .split_whitespace()
                .collect::<Vec<_>>()
                .join(" ")
                .to_ascii_lowercase()
        };
        let required_env =
            |name: &str| std::env::var(name).unwrap_or_else(|_| panic!("{name} is required"));
        for (name, current) in [
            ("PLANET_GEN_U16_ADAPTER_NAME", gpu.adapter_info.name.clone()),
            (
                "PLANET_GEN_U16_ADAPTER_BACKEND",
                format!("{:?}", gpu.adapter_info.backend),
            ),
            (
                "PLANET_GEN_U16_ADAPTER_DEVICE_TYPE",
                format!("{:?}", gpu.adapter_info.device_type),
            ),
            (
                "PLANET_GEN_U16_ADAPTER_DRIVER",
                gpu.adapter_info.driver.clone(),
            ),
            (
                "PLANET_GEN_U16_ADAPTER_DRIVER_INFO",
                gpu.adapter_info.driver_info.clone(),
            ),
        ] {
            let expected = required_env(name);
            assert_eq!(
                normalize_fingerprint(&expected),
                normalize_fingerprint(&current),
                "U16 baseline fingerprint mismatch for {name}: expected={expected:?} current={current:?}",
            );
        }
        for (name, current) in [
            ("PLANET_GEN_U16_ADAPTER_VENDOR_ID", gpu.adapter_info.vendor),
            ("PLANET_GEN_U16_ADAPTER_DEVICE_ID", gpu.adapter_info.device),
        ] {
            let expected = required_env(name);
            assert_eq!(
                parse_u4_lower_hex_id(name, &expected).unwrap_or_else(|error| panic!("{error}")),
                current,
                "U16 baseline fingerprint mismatch for {name}: expected={expected:?} current={current:#06x}",
            );
        }

        let plates = generate_plates(&PlateGenParams {
            seed: 42,
            mass_earth: 1.0,
            ocean_fraction: 0.7,
            tectonics_factor: 0.85,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 0,
            continent_size_variety: 0.0,
        });
        let terrain = TerrainComputePipeline::new(&gpu).generate(
            &gpu,
            &plates,
            WEATHER_RESOLUTION,
            42,
            1.0,
            1.2,
            8,
            0.5,
            2.0,
            1.0,
            0.10,
            1.0,
            1.0,
            9.81,
            0.85,
            0.2,
            1.0,
        );
        let mut renderer = PreviewRenderer::new(&gpu);
        renderer.resize_target(&gpu, SIZE, |_| {});
        let terrain_view = renderer.upload_terrain(&gpu, &terrain);
        let wind = WindFieldPipeline::new(&gpu).expect("wind init failed");
        let dynamics = wind.create_textures(&gpu, WEATHER_RESOLUTION, &terrain, 0.0);
        wind.generate_gpu(
            &gpu,
            &terrain,
            &dynamics,
            42,
            -0.1,
            0.41,
            0.5,
            std::f32::consts::TAU / 86_400.0,
            15.0,
            0.7,
            1.0,
        );
        let weather_pipeline = WeatherFieldPipeline::new(&gpu).expect("weather init failed");
        let weather = weather_pipeline.create_textures(&gpu, WEATHER_RESOLUTION);
        weather_pipeline.generate(
            &gpu,
            WeatherSnapshot {
                face: 0,
                resolution: WEATHER_RESOLUTION,
                seed: 42,
                storm_count: 8,
                surface_seed: 42,
                ocean_fraction: 0.7,
                transport_resolution: 384,
                coverage: 0.8,
                moisture: 0.8,
                surface_pressure_bar: 0.7,
                base_temp_c: 15.0,
                ocean_level: -0.1,
                axial_tilt_rad: 0.41,
                season: 0.5,
                storm_size: 2.0,
                radius_km: 6371.0,
                rotation_rate_rad_s: std::f32::consts::TAU / 86_400.0,
                wind_scale: 1.0,
            },
            &terrain,
            &dynamics,
            &weather,
        );
        let mass = weather.read_mass(&gpu);
        let geometry = weather.read_geometry(&gpu);
        assert!(!mass.is_empty() && !geometry.is_empty());
        assert!(mass.iter().chain(&geometry).all(|value| value.is_finite()));
        assert!(mass.iter().any(|value| *value > 0.0));

        let clouds_on = PreviewUniforms {
            cloud_coverage: 0.8,
            cloud_opacity: 1.0,
            show_clouds: 1.0,
            show_cloud_shadows: 1.0,
            atmosphere_density: 1.0,
            atmosphere_height: 0.05,
            show_atmosphere_layer: 1.0,
            show_cities: 1.0,
            night_lights: 1.0,
            planet_radius_km: 6371.0,
            ..uniforms()
        };
        let render = |settings: PreviewUniforms| {
            renderer.render(
                &gpu,
                &settings,
                &terrain_view,
                Some(&dynamics.wind_continentality),
                Some((&weather.mass, &weather.geometry)),
                SIZE,
            )
        };
        let low_sun = PreviewUniforms {
            light_dir: [1.0, 0.08, 0.25],
            ..clouds_on
        };
        let backlit = PreviewUniforms {
            light_dir: [0.7, 0.1, -1.0],
            ..clouds_on
        };
        let night_side = PreviewUniforms {
            light_dir: [-0.8, 0.0, -1.0],
            ..clouds_on
        };
        let shadow_off = PreviewUniforms {
            show_cloud_shadows: 0.0,
            ..low_sun
        };
        let atmosphere_off = PreviewUniforms {
            show_atmosphere_layer: 0.0,
            ..low_sun
        };
        let clouds_off = PreviewUniforms {
            show_clouds: 0.0,
            show_cloud_shadows: 0.0,
            ..low_sun
        };
        let baseline_p95 = |name: &str| {
            parse_u4_positive_p95(name, &required_env(name))
                .unwrap_or_else(|error| panic!("{error}"))
        };
        let baseline_on = baseline_p95("PLANET_GEN_U16_CLOUDS_ON_P95_MS");
        let baseline_off = baseline_p95("PLANET_GEN_U16_CLOUDS_OFF_P95_MS");
        assert!(baseline_on.is_finite() && baseline_on > 0.0);
        assert!(baseline_off.is_finite() && baseline_off > 0.0);
        let measure_p95 = |settings: PreviewUniforms| {
            for _ in 0..3 {
                renderer.render_interactive(
                    &gpu,
                    &settings,
                    &terrain_view,
                    Some(&dynamics.wind_continentality),
                    Some((&weather.mass, &weather.geometry)),
                    None,
                );
                let _ = gpu.device.poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: None,
                });
            }
            let mut timings_ms = Vec::with_capacity(FRAME_COUNT);
            for _ in 0..FRAME_COUNT {
                let start = Instant::now();
                renderer.render_interactive(
                    &gpu,
                    &settings,
                    &terrain_view,
                    Some(&dynamics.wind_continentality),
                    Some((&weather.mass, &weather.geometry)),
                    None,
                );
                let _ = gpu.device.poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: None,
                });
                timings_ms.push(start.elapsed().as_secs_f32() * 1000.0);
            }
            (timings_ms.clone(), percentile(timings_ms, 0.95))
        };

        let (on_timings_ms, on_p95_ms) = measure_p95(low_sun);
        let (off_timings_ms, off_p95_ms) = measure_p95(clouds_off);
        let on_ratio = on_p95_ms / baseline_on;
        let off_ratio = off_p95_ms / baseline_off;
        println!(
            "U4 768 p95_ms on={on_p95_ms:.3} off={off_p95_ms:.3}; baseline_ms on={baseline_on:.3} off={baseline_off:.3}; ratios on={on_ratio:.4} off={off_ratio:.4}; on_timings={on_timings_ms:?}; off_timings={off_timings_ms:?}"
        );
        assert!(on_ratio <= 1.05, "U4 clouds-on ratio={on_ratio:.4}");
        assert!(off_ratio <= 1.05, "U4 clouds-off ratio={off_ratio:.4}");
        if baseline_on <= 33.3 {
            assert!(on_p95_ms <= 33.3, "U4 clouds-on p95={on_p95_ms:.3}ms");
        }

        let low_sun_pixels = render(low_sun);
        let backlit_pixels = render(backlit);
        let night_side_pixels = render(night_side);
        let shadow_on_pixels = low_sun_pixels.clone();
        let shadow_off_pixels = render(shadow_off);
        let atmosphere_on_pixels = low_sun_pixels.clone();
        let atmosphere_off_pixels = render(atmosphere_off);
        let size = SIZE as usize;
        let expected_len = size * size * 4;
        let non_empty = |pixels: &[u8]| {
            assert_eq!(pixels.len(), expected_len);
            pixels
                .chunks_exact(4)
                .enumerate()
                .filter(|(index, pixel)| {
                    sphere_mask(size, *index) && (pixel[0] > 0 || pixel[1] > 0 || pixel[2] > 0)
                })
                .count()
        };
        for pixels in [
            &low_sun_pixels,
            &backlit_pixels,
            &night_side_pixels,
            &shadow_on_pixels,
            &shadow_off_pixels,
            &atmosphere_on_pixels,
            &atmosphere_off_pixels,
        ] {
            assert!(non_empty(pixels) > size * size / 16);
        }

        let low_backlit_difference = mean_color_difference(&low_sun_pixels, &backlit_pixels, size);
        let backlit_night_difference =
            mean_color_difference(&backlit_pixels, &night_side_pixels, size);
        let shadow_differences = shadow_on_pixels
            .chunks_exact(4)
            .zip(shadow_off_pixels.chunks_exact(4))
            .enumerate()
            .filter(|(index, _)| sphere_mask(size, *index))
            .map(|(_, (on, off))| {
                (0..3)
                    .map(|channel| {
                        (srgb_to_linear(on[channel]) - srgb_to_linear(off[channel])).abs()
                    })
                    .sum::<f32>()
                    / 3.0
            })
            .collect::<Vec<_>>();
        let shadow_difference =
            shadow_differences.iter().sum::<f32>() / shadow_differences.len().max(1) as f32;
        let shadow_p95_difference = percentile(shadow_differences, 0.95);
        let atmosphere_difference =
            mean_color_difference(&atmosphere_on_pixels, &atmosphere_off_pixels, size);
        println!(
            "U4 768 image differences: low_backlit={low_backlit_difference:.6} backlit_night={backlit_night_difference:.6} shadow_mean={shadow_difference:.6} shadow_p95={shadow_p95_difference:.6} atmosphere={atmosphere_difference:.6}"
        );
        assert!(low_backlit_difference > 0.001);
        assert!(backlit_night_difference > 0.001);
        assert!(
            (0.0025..=0.008).contains(&shadow_difference),
            "U4 shadow mean difference={shadow_difference:.6}"
        );
        assert!(
            (0.010..=0.040).contains(&shadow_p95_difference),
            "U4 shadow p95 difference={shadow_p95_difference:.6}"
        );
        assert!(atmosphere_difference > 0.000_01);
        assert!(
            shadow_on_pixels
                .chunks_exact(4)
                .zip(shadow_off_pixels.chunks_exact(4))
                .enumerate()
                .all(|(index, (on, off))| sphere_mask(size, index) || on == off)
        );

        let artifact_dir = std::path::Path::new("/tmp/planet-gen-u4-corrected-768");
        let _ = std::fs::remove_dir_all(artifact_dir);
        std::fs::create_dir_all(artifact_dir).expect("create U4 artifact directory");
        let write = |name: &str, pixels: &[u8]| {
            let path = artifact_dir.join(name);
            image::RgbaImage::from_raw(SIZE, SIZE, pixels.to_vec())
                .expect("valid U4 image")
                .save(&path)
                .expect("write U4 image");
            path
        };
        let artifacts = [
            write("low-sun.png", &low_sun_pixels),
            write("backlit.png", &backlit_pixels),
            write("night-side.png", &night_side_pixels),
            write("shadow-on.png", &shadow_on_pixels),
            write("shadow-off.png", &shadow_off_pixels),
            write("atmosphere-on.png", &atmosphere_on_pixels),
            write("atmosphere-off.png", &atmosphere_off_pixels),
        ];
        for artifact in &artifacts {
            assert!(artifact.is_file());
        }
        println!("U4 768 artifacts={artifacts:?}");
    }

    #[test]
    fn test_preview_target_resize_rebinds_once() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let mut renderer = PreviewRenderer::new(&gpu);
        let mut rebinds = 0;

        renderer.resize_target(&gpu, DEFAULT_PREVIEW_SIZE, |_| rebinds += 1);
        renderer.resize_target(&gpu, 256, |_| rebinds += 1);

        assert_eq!(renderer.size, 256);
        assert_eq!(rebinds, 1);
    }

    #[test]
    fn realism_climate_and_microfacet_gpu_contracts() {
        let gpu = GpuContext::new().unwrap();
        let output = layer_profile_oracle(&gpu);
        assert!(
            (output[10] - output[11] - 6.5).abs() < 0.001,
            "1 km lapse rate"
        );
        assert!(
            (output[11] - output[12]).abs() < 0.001,
            "sea level must not rescale elevation"
        );
        assert_eq!(output[10], output[13], "no submarine lapse rate");
        assert!(output[10] - output[14] > 40.0, "equator/pole baseline");
        assert!((output[15] - output[10] - 10.0).abs() < 0.001);
        assert!(
            output[16] > 3000.0 && output[16] < 3300.0,
            "GGX peak is not crushed by epsilon"
        );
        assert_eq!(output[17], 0.0, "masking removes grazing energy");
    }

    #[test]
    fn ice_envelope_buries_relief_and_obeys_mass_balance() {
        let gpu = GpuContext::new().unwrap();
        let o = layer_profile_oracle(&gpu);
        assert!(o[52] > 0.95, "cold wet lowland must freeze: {o:?}");
        assert!(o[53] > 0.15 && o[53] <= 0.64, "bounded sheet thickness");
        assert!(
            (o[53] - o[54]).abs() < 1e-6,
            "buried relief must share the ice surface"
        );
        assert_eq!(o[55], 0.0, "high peaks must emerge");
        assert_eq!(o[56], 0.0, "no water supply cannot accumulate ice");
        assert_eq!(o[57], 0.0, "warm equator must stay ice-free");
        assert!(o[58] < o[52], "hot summers reduce perennial ice");
        assert!(
            (o[53] - o[59]).abs() < 1e-6,
            "land sheet cannot regrow each season"
        );
        assert!(o[60] > 0.7, "snow-covered ice must be matte");
        assert!(
            (0.0..=0.00008).contains(&o[61]),
            "sea ice has metre-scale freeboard"
        );
        assert_eq!(o[62], -0.2, "height export retains ocean bathymetry");
        assert!(
            o[91] > 0.05 && o[91] < 0.95 && o[92] > 0.05 && o[92] < 0.95,
            "the ring follows the ice edge: {} {}",
            o[91],
            o[92]
        );
        assert!(
            o[93] > 0.15,
            "sea ice has its own outline on every seed: {}",
            o[93]
        );
        assert!(
            o[63] > 0.9 && o[64] == 0.0,
            "steep slopes cannot retain mountain snow"
        );
        assert!(
            o[65] > 0.95,
            "a snowball freezes its equatorial land: {o:?}"
        );
        assert_eq!(o[66], 0.0, "a dry frozen world stays bare");
        assert_eq!(
            o[67], 0.0,
            "only global glaciation buries tropical highlands"
        );
    }

    #[test]
    fn ground_climate_follows_the_air_pressure() {
        use crate::climate::{
            hadley_edge_deg, subpolar_low_deg, temperature_contrast, water_cycle,
        };
        let gpu = GpuContext::new().unwrap();
        let o = layer_profile_oracle(&gpu);
        let [thin, earth, thick] = [&o[70..77], &o[77..84], &o[84..91]];
        let contrast = |at: &[f32]| at[0] - at[1];
        assert!((earth[0] - o[10]).abs() < 1e-6 && (earth[1] - o[14]).abs() < 1e-6);
        // The global mean stays: heavy air cools the equator and warms the poles.
        assert!(thick[0] < earth[0] && thick[1] > earth[1] + 15.0);
        assert!(thin[0] > earth[0] && thin[1] < earth[1] - 10.0);
        for (at, bar) in [(thin, 0.25), (earth, 1.0), (thick, 10.0)] {
            // The rivers and glaciers on the CPU follow the same rules.
            let anomalies = contrast(earth) - 50.0;
            let expected = 50.0 * temperature_contrast(bar) + anomalies;
            assert!((contrast(at) - expected).abs() < 0.01, "{bar} bar: {at:?}");
            assert!((at[4] - hadley_edge_deg(1.0, 15.0, bar)).abs() < 0.001);
            assert!((at[5] - subpolar_low_deg(1.0, bar)).abs() < 0.001);
            assert!((at[6] - water_cycle(bar)).abs() < 0.001);
        }
        // Land ice and sea ice reach further from the poles under thin air.
        for surface in [2, 3] {
            assert!(thin[surface] > earth[surface] + 0.1, "{thin:?} {earth:?}");
            assert_eq!(thick[surface], 0.0, "{thick:?}");
        }
    }

    #[test]
    fn realism_live_color_parity_and_night_cloud_lighting() {
        let gpu = GpuContext::new().unwrap();
        let size = 64u32;
        let mut renderer = PreviewRenderer::new(&gpu);
        renderer.resize_target(&gpu, size, |_| {});
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![-0.25; 16 * 16]),
            resolution: 16,
        };
        let height = renderer.upload_terrain(&gpu, &terrain);
        let mass =
            std::array::from_fn(|_| (0..16 * 16).flat_map(|_| [0.8, 0.0, 0.0, 0.8]).collect());
        let geometry =
            std::array::from_fn(|_| (0..16 * 16).flat_map(|_| [0.8, 2.0, 3.0, 12.0]).collect());
        let mass = renderer.upload_cubemap_rgba16(&gpu, &mass, 16);
        let geometry = renderer.upload_cubemap_rgba16(&gpu, &geometry, 16);
        let day = PreviewUniforms {
            light_dir: [0.0, 0.0, 1.0],
            show_clouds: 1.0,
            show_cloud_shadows: 0.0,
            ..uniforms()
        };
        let render = |settings: &PreviewUniforms| {
            renderer.render(
                &gpu,
                settings,
                &height,
                None,
                Some((&mass, &geometry)),
                size,
            )
        };
        for settings in [
            day,
            PreviewUniforms {
                view_mode: 9,
                ..day
            },
        ] {
            let saved = render(&settings);
            renderer.render_interactive(
                &gpu,
                &settings,
                &height,
                None,
                Some((&mass, &geometry)),
                None,
            );
            let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("live color parity"),
                size: (size * size * 4) as u64,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            });
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            encoder.copy_texture_to_buffer(
                wgpu::TexelCopyTextureInfo {
                    texture: renderer.target_view().texture(),
                    mip_level: 0,
                    origin: wgpu::Origin3d::ZERO,
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::TexelCopyBufferInfo {
                    buffer: &buffer,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(size * 4),
                        rows_per_image: Some(size),
                    },
                },
                wgpu::Extent3d {
                    width: size,
                    height: size,
                    depth_or_array_layers: 1,
                },
            );
            gpu.queue.submit(Some(encoder.finish()));
            let (tx, rx) = std::sync::mpsc::channel();
            buffer
                .slice(..)
                .map_async(wgpu::MapMode::Read, move |r| tx.send(r).unwrap());
            gpu.device
                .poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: None,
                })
                .unwrap();
            rx.recv().unwrap().unwrap();
            let mapped = buffer.slice(..).get_mapped_range();
            let max_delta = saved
                .iter()
                .zip(mapped.iter())
                .map(|(a, b)| a.abs_diff(*b))
                .max()
                .unwrap();
            assert!(max_delta <= 2, "live/PNG delta = {max_delta}");
        }
        let day_image = render(&day);
        let night_image = render(&PreviewUniforms {
            light_dir: [0.0, 0.0, -1.0],
            ..day
        });
        let central_mean = |pixels: &[u8]| -> f32 {
            (24..40)
                .flat_map(|y| (24..40).map(move |x| (y * size as usize + x) * 4))
                .map(|i| {
                    srgb_to_linear(pixels[i])
                        + srgb_to_linear(pixels[i + 1])
                        + srgb_to_linear(pixels[i + 2])
                })
                .sum::<f32>()
                / (16.0 * 16.0 * 3.0)
        };
        assert!(
            central_mean(&day_image) > 0.08,
            "day clouds must receive direct light"
        );
        assert!(
            central_mean(&night_image) < 0.01 * central_mean(&day_image),
            "no bright night cloud floor"
        );
    }
}
