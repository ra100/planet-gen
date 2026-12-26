use crate::gpu::GpuContext;
use crate::plates::PlateGpu;
use crate::rivers::{Rivers, Winds};
use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

/// Convert a physical angular velocity to the wind model's documented
/// Earth-relative convention (1.0 = the app's 24-hour Earth reference).
pub fn earth_relative_rotation_rate(rotation_rate_rad_s: f32) -> f32 {
    rotation_rate_rad_s / (std::f32::consts::TAU / 86_400.0)
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
pub struct TerrainGenParams {
    pub face: u32,
    pub resolution: u32,
    pub num_plates: u32,
    pub seed: u32,
    pub amplitude: f32,
    pub frequency: f32,
    pub octaves: u32,
    pub gain: f32,
    pub lacunarity: f32,
    pub tile_offset_x: u32,
    pub tile_offset_y: u32,
    pub full_resolution: u32,
    pub mountain_scale: f32, // multiplier for tectonic mountain height (1.0 = default)
    pub boundary_width: f32, // sigma for boundary influence spread (0.10 = default)
    pub warp_strength: f32,  // domain warp intensity (1.0 = default)
    pub detail_scale: f32,   // fBm detail noise intensity (1.0 = default)
    pub surface_gravity: f32, // m/s² (9.81 for Earth, 3.72 for Mars)
    pub tectonics_factor: f32, // [0,1]: 0=stagnant lid, 1=vigorous tectonics
    pub surface_age: f32,    // [0,1]: 0=young/sharp, 1=old/smooth
    pub continental_scale: f32, // noise frequency multiplier for continent size (1.0 = default)
    // Stagnant-lid surface history (rocky.wgsl); all zero leaves plate terrain untouched.
    pub crater_age_gyr: f32,
    pub crater_erosion: f32,
    pub mare_flooding: f32,
    pub shield_volcanism: f32,
    pub dichotomy: f32,
    pub stagnant_lid: f32,
    pub radius_km: f32,
    pub airless: f32,
    pub gullies: f32,
    pub _pad: [f32; 3],
}

/// Surface history of a stagnant-lid world: impact craters and basins,
/// volcanic plains and shields, and a crustal dichotomy (rocky.wgsl). The
/// default (all zero) generates plate terrain only.
#[derive(Copy, Clone, Debug, Default, PartialEq)]
pub struct RockyTerrainParams {
    pub crater_age_gyr: f32,
    pub crater_erosion: f32,
    pub mare_flooding: f32,
    pub shield_volcanism: f32,
    pub dichotomy: f32,
    pub stagnant_lid: f32,
    pub radius_km: f32,
    pub airless: f32,
}

impl RockyTerrainParams {
    pub fn from_derived(derived: &crate::planet::DerivedProperties) -> Self {
        Self {
            crater_age_gyr: derived.crater_age_gyr,
            crater_erosion: derived.crater_erosion,
            mare_flooding: derived.mare_flooding,
            shield_volcanism: derived.shield_volcanism,
            dichotomy: derived.dichotomy,
            stagnant_lid: derived.stagnant_lid,
            radius_km: derived.radius_km,
            airless: derived.airless,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq)]
pub struct TerrainGenerationParams {
    pub seed: u32,
    pub amplitude: f32,
    pub frequency: f32,
    pub octaves: u32,
    pub gain: f32,
    pub lacunarity: f32,
    pub mountain_scale: f32,
    pub boundary_width: f32,
    pub warp_strength: f32,
    pub detail_scale: f32,
    pub surface_gravity: f32,
    pub tectonics_factor: f32,
    pub surface_age: f32,
    pub continental_scale: f32,
    pub num_plates_override: u32,
    pub num_continents: u32,
    pub continent_size_variety: f32,
    /// Simulated plate motion history in Myr (0 = present-day plates only).
    pub geologic_time_myr: f32,
    /// Plates and hotspots follow a convecting mantle (`mantle.rs`).
    pub mantle_flow: bool,
    /// Depth of the gullies on terrain finer than the preview's, 1 = Earth-like.
    pub gullies: f32,
    pub rocky: RockyTerrainParams,
}

impl TerrainGenParams {
    pub fn for_tile(
        terrain: &TerrainGenerationParams,
        face: u32,
        resolution: u32,
        num_plates: u32,
        tile_offset_x: u32,
        tile_offset_y: u32,
        full_resolution: u32,
    ) -> Self {
        Self {
            face,
            resolution,
            num_plates,
            seed: terrain.seed,
            amplitude: terrain.amplitude,
            frequency: terrain.frequency,
            octaves: terrain.octaves,
            gain: terrain.gain,
            lacunarity: terrain.lacunarity,
            tile_offset_x,
            tile_offset_y,
            full_resolution,
            mountain_scale: terrain.mountain_scale,
            boundary_width: terrain.boundary_width,
            warp_strength: terrain.warp_strength,
            detail_scale: terrain.detail_scale,
            surface_gravity: terrain.surface_gravity,
            tectonics_factor: terrain.tectonics_factor,
            surface_age: terrain.surface_age,
            continental_scale: terrain.continental_scale,
            crater_age_gyr: terrain.rocky.crater_age_gyr,
            crater_erosion: terrain.rocky.crater_erosion,
            mare_flooding: terrain.rocky.mare_flooding,
            shield_volcanism: terrain.rocky.shield_volcanism,
            dichotomy: terrain.rocky.dichotomy,
            stagnant_lid: terrain.rocky.stagnant_lid,
            radius_km: terrain.rocky.radius_km,
            airless: terrain.rocky.airless,
            gullies: terrain.gullies,
            _pad: [0.0; 3],
        }
    }
}

/// Generated tectonic heightmap for all 6 cube faces.
#[derive(Clone)]
pub struct TectonicTerrain {
    pub faces: [Vec<f32>; 6],
    pub resolution: u32,
}

impl TectonicTerrain {
    /// Height in a direction from the centre, between the four points around it.
    pub fn height_at(&self, direction: [f32; 3]) -> f32 {
        let resolution = self.resolution as usize;
        let (face, u, v) =
            crate::export::direction_to_face_uv(direction[0], direction[1], direction[2]);
        let last = (resolution - 1) as f32;
        let (x, y) = (u * last, v * last);
        let (left, top) = (
            (x as usize).min(resolution - 2),
            (y as usize).min(resolution - 2),
        );
        let row = |row: usize| {
            let start = row * resolution + left;
            let ends = &self.faces[face][start..start + 2];
            ends[0] + (ends[1] - ends[0]) * (x - left as f32)
        };
        let (above, below) = (row(top), row(top + 1));
        above + (below - above) * (y - top as f32)
    }

    /// Fraction of the sphere below `ocean_level`, weighted by cubemap texel
    /// solid angle rather than treating all face pixels as equal-area samples.
    pub fn solid_angle_ocean_coverage(&self, ocean_level: f32) -> f32 {
        if self.resolution == 0 {
            return 0.0;
        }
        let denominator = self.resolution.saturating_sub(1).max(1) as f64;
        let mut wet_weight = 0.0_f64;
        let mut total_weight = 0.0_f64;
        // Each face uses the same solid-angle weights; evaluate the expensive
        // weight once per face coordinate, not six times per terrain readback.
        for index in 0..(self.resolution as usize).pow(2) {
            let x = 2.0 * (index % self.resolution as usize) as f64 / denominator - 1.0;
            let y = 2.0 * (index / self.resolution as usize) as f64 / denominator - 1.0;
            let weight = (1.0 + x * x + y * y).powf(-1.5);
            for face in &self.faces {
                if let Some(height) = face.get(index) {
                    total_weight += weight;
                    if *height < ocean_level {
                        wet_weight += weight;
                    }
                }
            }
        }
        if total_weight > 0.0 {
            (wet_weight / total_weight) as f32
        } else {
            0.0
        }
    }
}

#[derive(Clone)]
pub struct TerrainComputePipeline {
    pipeline: wgpu::ComputePipeline,
    bind_group_layout: wgpu::BindGroupLayout,
}

impl TerrainComputePipeline {
    pub fn new(gpu: &GpuContext) -> Self {
        let shader_source = format!(
            "{}\n{}\n{}\n{}\n{}",
            include_str!("shaders/cube_sphere.wgsl"),
            include_str!("shaders/noise.wgsl"),
            include_str!("shaders/terrain_profiles.wgsl"),
            include_str!("shaders/rocky.wgsl"),
            include_str!("shaders/plates.wgsl"),
        );

        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("tectonic terrain shader"),
                source: wgpu::ShaderSource::Wgsl(shader_source.into()),
            });

        let bind_group_layout =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("terrain compute bgl"),
                    entries: &[
                        // Plates buffer (read-only)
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
                        // Params uniform
                        wgpu::BindGroupLayoutEntry {
                            binding: 1,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Uniform,
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        // Heightmap output (read-write)
                        wgpu::BindGroupLayoutEntry {
                            binding: 2,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Storage { read_only: false },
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
                label: Some("terrain compute pipeline layout"),
                bind_group_layouts: &[&bind_group_layout],
                push_constant_ranges: &[],
            });

        let pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("terrain compute pipeline"),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });

        Self {
            pipeline,
            bind_group_layout,
        }
    }

    /// Create a reusable plates buffer for tiled generation.
    pub fn create_plates_buffer(&self, gpu: &GpuContext, plates: &[PlateGpu]) -> wgpu::Buffer {
        gpu.device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("plates buffer"),
                contents: bytemuck::cast_slice(plates),
                usage: wgpu::BufferUsages::STORAGE,
            })
    }

    /// Encodes the terrain shader for one tile, writing its heights to
    /// `output`, row by row.
    pub fn encode_tile(
        &self,
        gpu: &GpuContext,
        encoder: &mut wgpu::CommandEncoder,
        plates_buffer: &wgpu::Buffer,
        params: &TerrainGenParams,
        output: &wgpu::Buffer,
    ) {
        let params_buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("terrain tile params"),
                contents: bytemuck::bytes_of(params),
                usage: wgpu::BufferUsages::UNIFORM,
            });

        let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("terrain tile bind group"),
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: plates_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: params_buffer.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: output.as_entire_binding(),
                },
            ],
        });

        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("terrain tile pass"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &bind_group, &[]);
        let groups = params.resolution.div_ceil(16);
        pass.dispatch_workgroups(groups, groups, 1);
    }

    /// Dispatch a single tile and read back the heightmap data.
    pub async fn dispatch_tile(
        &self,
        gpu: &GpuContext,
        plates_buffer: &wgpu::Buffer,
        params: &TerrainGenParams,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<Vec<f32>, String> {
        let tile_size = params.resolution;
        let total_pixels = (tile_size * tile_size) as usize;
        let buffer_size = (total_pixels * std::mem::size_of::<f32>()) as u64;

        let output_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain tile output"),
            size: buffer_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });

        let staging_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain tile staging"),
            size: buffer_size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("terrain tile encoder"),
            });

        self.encode_tile(gpu, &mut encoder, plates_buffer, params, &output_buffer);
        encoder.copy_buffer_to_buffer(&output_buffer, 0, &staging_buffer, 0, buffer_size);
        gpu.queue.submit(Some(encoder.finish()));

        crate::gpu::map_read(gpu, staging_buffer.slice(..), Some(cancel))
            .await
            .map_err(|error| format!("terrain readback: {error}"))?;

        let mapped = staging_buffer.slice(..).get_mapped_range();
        let result: Vec<f32> = bytemuck::cast_slice(&mapped).to_vec();
        drop(mapped);
        staging_buffer.unmap();

        Ok(result)
    }

    /// Generate tectonic terrain for all 6 cube faces.
    #[cfg(not(target_arch = "wasm32"))]
    #[expect(
        clippy::too_many_arguments,
        reason = "terrain passes take the GPU context, grid layout and generation inputs explicitly"
    )]
    pub fn generate(
        &self,
        gpu: &GpuContext,
        plates: &[PlateGpu],
        resolution: u32,
        seed: u32,
        amplitude: f32,
        frequency: f32,
        octaves: u32,
        gain: f32,
        lacunarity: f32,
        mountain_scale: f32,
        boundary_width: f32,
        warp_strength: f32,
        detail_scale: f32,
        surface_gravity: f32,
        tectonics_factor: f32,
        surface_age: f32,
        continental_scale: f32,
    ) -> TectonicTerrain {
        self.generate_params(
            gpu,
            plates,
            resolution,
            &TerrainGenerationParams {
                seed,
                amplitude,
                frequency,
                octaves,
                gain,
                lacunarity,
                mountain_scale,
                boundary_width,
                warp_strength,
                detail_scale,
                surface_gravity,
                tectonics_factor,
                surface_age,
                continental_scale,
                num_plates_override: 0,
                num_continents: 0,
                continent_size_variety: 0.0,
                geologic_time_myr: 0.0,
                mantle_flow: false,
                gullies: 0.0,
                rocky: RockyTerrainParams::default(),
            },
        )
    }

    /// Generate all 6 cube faces at `resolution` from the derived terrain
    /// parameters, including any stagnant-lid surface history.
    #[cfg(not(target_arch = "wasm32"))]
    pub fn generate_params(
        &self,
        gpu: &GpuContext,
        plates: &[PlateGpu],
        resolution: u32,
        terrain: &TerrainGenerationParams,
    ) -> TectonicTerrain {
        pollster::block_on(self.generate_params_async(gpu, plates, resolution, terrain))
            .expect("terrain readback failed")
    }

    /// [`Self::generate_params`] for callers that cannot block on the GPU (the
    /// browser): each face's readback yields until the buffer is mapped.
    pub async fn generate_params_async(
        &self,
        gpu: &GpuContext,
        plates: &[PlateGpu],
        resolution: u32,
        terrain: &TerrainGenerationParams,
    ) -> Result<TectonicTerrain, String> {
        let total_pixels = (resolution * resolution) as usize;
        let buffer_size = (total_pixels * std::mem::size_of::<f32>()) as u64;

        // Upload plates buffer (shared across all faces)
        let plates_buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("plates buffer"),
                contents: bytemuck::cast_slice(plates),
                usage: wgpu::BufferUsages::STORAGE,
            });

        let output_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain output"),
            size: buffer_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });

        let staging_buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain staging"),
            size: buffer_size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let mut faces: [Vec<f32>; 6] = Default::default();

        for face_idx in 0..6u32 {
            let params = TerrainGenParams::for_tile(
                terrain,
                face_idx,
                resolution,
                crate::tectonic_history::plate_count(plates) as u32,
                0,
                0,
                resolution,
            );

            let params_buffer = gpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: Some("terrain params"),
                    contents: bytemuck::bytes_of(&params),
                    usage: wgpu::BufferUsages::UNIFORM,
                });

            let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("terrain compute bind group"),
                layout: &self.bind_group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: plates_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: params_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: output_buffer.as_entire_binding(),
                    },
                ],
            });

            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("terrain compute encoder"),
                });

            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("terrain compute pass"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.pipeline);
                pass.set_bind_group(0, &bind_group, &[]);
                pass.dispatch_workgroups(resolution.div_ceil(16), resolution.div_ceil(16), 1);
            }

            encoder.copy_buffer_to_buffer(&output_buffer, 0, &staging_buffer, 0, buffer_size);
            gpu.queue.submit(Some(encoder.finish()));

            crate::gpu::map_read(gpu, staging_buffer.slice(..), None)
                .await
                .map_err(|error| format!("terrain readback: {error}"))?;

            let mapped = staging_buffer.slice(..).get_mapped_range();
            faces[face_idx as usize] = bytemuck::cast_slice(&mapped).to_vec();
            drop(mapped);
            staging_buffer.unmap();
        }

        Ok(TectonicTerrain { faces, resolution })
    }
}

// ---- Multi-Pass Plate Terrain Pipeline ----
// Pass 1: Voronoi plate assignment + boundary seed init
// Pass 2: JFA distance field (ping-pong, O(log n) passes)
// Pass 3: Terrain from plate data + distance fields

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
pub struct AssignParams {
    pub face: u32,
    pub resolution: u32,
    pub num_plates: u32,
    pub seed: u32,
    pub warp_strength: f32,
    pub _pad0: u32,
    pub _pad1: u32,
    pub _pad2: u32,
}

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
pub struct JfaParams {
    pub resolution: u32,
    pub step_size: u32,
    pub _pad0: u32,
    pub _pad1: u32,
}

pub struct MultiPassTerrainPipeline {
    assign_pipeline: wgpu::ComputePipeline,
    assign_bgl: wgpu::BindGroupLayout,
    jfa_pipeline: wgpu::ComputePipeline,
    jfa_bgl: wgpu::BindGroupLayout,
    terrain_pipeline: wgpu::ComputePipeline,
    terrain_bgl: wgpu::BindGroupLayout,
}

fn create_storage_entry(binding: u32, read_only: bool) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    }
}

fn create_uniform_entry(binding: u32) -> wgpu::BindGroupLayoutEntry {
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

impl MultiPassTerrainPipeline {
    pub fn new(gpu: &GpuContext) -> Self {
        let cube_sphere = include_str!("shaders/cube_sphere.wgsl");
        let noise = include_str!("shaders/noise.wgsl");

        // Pass 1: plate assignment
        let assign_src = format!(
            "{cube_sphere}\n{noise}\n{}",
            include_str!("shaders/plate_assign.wgsl")
        );
        let assign_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("plate assign shader"),
                source: wgpu::ShaderSource::Wgsl(assign_src.into()),
            });
        let assign_bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("assign bgl"),
                entries: &[
                    create_storage_entry(0, true),  // plates
                    create_uniform_entry(1),        // params
                    create_storage_entry(2, false), // plate_idx output
                    create_storage_entry(3, false), // jfa_seeds output
                ],
            });
        let assign_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("assign layout"),
                bind_group_layouts: &[&assign_bgl],
                push_constant_ranges: &[],
            });
        let assign_pipeline =
            gpu.device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some("assign pipeline"),
                    layout: Some(&assign_layout),
                    module: &assign_shader,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    cache: None,
                });

        // Pass 2: JFA
        let jfa_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("jfa shader"),
                source: wgpu::ShaderSource::Wgsl(include_str!("shaders/jfa.wgsl").into()),
            });
        let jfa_bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("jfa bgl"),
                entries: &[
                    create_storage_entry(0, true),  // jfa_src
                    create_storage_entry(1, false), // jfa_dst
                    create_uniform_entry(2),        // params
                ],
            });
        let jfa_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("jfa layout"),
                bind_group_layouts: &[&jfa_bgl],
                push_constant_ranges: &[],
            });
        let jfa_pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("jfa pipeline"),
                layout: Some(&jfa_layout),
                module: &jfa_shader,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });

        // Pass 3: terrain from plates
        let terrain_src = format!(
            "{cube_sphere}\n{noise}\n{}\n{}",
            include_str!("shaders/terrain_profiles.wgsl"),
            include_str!("shaders/terrain_from_plates.wgsl")
        );
        let terrain_shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("terrain from plates shader"),
                source: wgpu::ShaderSource::Wgsl(terrain_src.into()),
            });
        let terrain_bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("terrain from plates bgl"),
                entries: &[
                    create_storage_entry(0, true),  // plates
                    create_uniform_entry(1),        // params
                    create_storage_entry(2, true),  // plate_idx
                    create_storage_entry(3, true),  // jfa_data
                    create_storage_entry(4, false), // heightmap output
                ],
            });
        let terrain_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("terrain from plates layout"),
                bind_group_layouts: &[&terrain_bgl],
                push_constant_ranges: &[],
            });
        let terrain_pipeline =
            gpu.device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some("terrain from plates pipeline"),
                    layout: Some(&terrain_layout),
                    module: &terrain_shader,
                    entry_point: Some("main"),
                    compilation_options: Default::default(),
                    cache: None,
                });

        Self {
            assign_pipeline,
            assign_bgl,
            jfa_pipeline,
            jfa_bgl,
            terrain_pipeline,
            terrain_bgl,
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "terrain passes take the GPU context, grid layout and generation inputs explicitly"
    )]
    pub fn generate(
        &self,
        gpu: &GpuContext,
        plates: &[PlateGpu],
        resolution: u32,
        seed: u32,
        amplitude: f32,
        frequency: f32,
        octaves: u32,
        gain: f32,
        lacunarity: f32,
        mountain_scale: f32,
        boundary_width: f32,
        warp_strength: f32,
        detail_scale: f32,
        surface_gravity: f32,
        tectonics_factor: f32,
        surface_age: f32,
        continental_scale: f32,
    ) -> TectonicTerrain {
        let total_pixels = (resolution * resolution) as usize;
        let f32_size = std::mem::size_of::<f32>() as u64;
        let u32_size = std::mem::size_of::<u32>() as u64;
        // JfaSeed = 4 x i32 = 16 bytes
        let jfa_seed_size = 16u64;

        let plates_buffer = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("plates buffer"),
                contents: bytemuck::cast_slice(plates),
                usage: wgpu::BufferUsages::STORAGE,
            });

        // Buffers reused across faces
        let plate_idx_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("plate_idx"),
            size: total_pixels as u64 * u32_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let jfa_buf_a = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("jfa_a"),
            size: total_pixels as u64 * jfa_seed_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let jfa_buf_b = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("jfa_b"),
            size: total_pixels as u64 * jfa_seed_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let heightmap_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("heightmap"),
            size: total_pixels as u64 * f32_size,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let staging_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("staging"),
            size: total_pixels as u64 * f32_size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });

        let workgroups = resolution.div_ceil(16);
        let num_jfa_passes = (resolution as f32).log2().ceil() as u32;
        let mut faces: [Vec<f32>; 6] = Default::default();

        for face_idx in 0..6u32 {
            // --- Pass 1: Plate assignment ---
            let assign_params = AssignParams {
                face: face_idx,
                resolution,
                num_plates: crate::tectonic_history::plate_count(plates) as u32,
                seed,
                warp_strength,
                _pad0: 0,
                _pad1: 0,
                _pad2: 0,
            };
            let assign_params_buf =
                gpu.device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("assign params"),
                        contents: bytemuck::bytes_of(&assign_params),
                        usage: wgpu::BufferUsages::UNIFORM,
                    });
            let assign_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("assign bg"),
                layout: &self.assign_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: plates_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: assign_params_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: plate_idx_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: jfa_buf_a.as_entire_binding(),
                    },
                ],
            });

            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("multipass encoder"),
                });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("pass1: assign"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.assign_pipeline);
                pass.set_bind_group(0, &assign_bg, &[]);
                pass.dispatch_workgroups(workgroups, workgroups, 1);
            }
            gpu.queue.submit(Some(encoder.finish()));

            // --- Pass 2: JFA iterations ---
            // Ping-pong between jfa_buf_a and jfa_buf_b
            let mut src_is_a = true;
            for i in 0..num_jfa_passes {
                let step = 1u32 << (num_jfa_passes - 1 - i);
                let jfa_params = JfaParams {
                    resolution,
                    step_size: step,
                    _pad0: 0,
                    _pad1: 0,
                };
                let jfa_params_buf =
                    gpu.device
                        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                            label: Some("jfa params"),
                            contents: bytemuck::bytes_of(&jfa_params),
                            usage: wgpu::BufferUsages::UNIFORM,
                        });

                let (src_buf, dst_buf) = if src_is_a {
                    (&jfa_buf_a, &jfa_buf_b)
                } else {
                    (&jfa_buf_b, &jfa_buf_a)
                };

                let jfa_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("jfa bg"),
                    layout: &self.jfa_bgl,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: src_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: dst_buf.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: jfa_params_buf.as_entire_binding(),
                        },
                    ],
                });

                let mut encoder =
                    gpu.device
                        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                            label: Some("jfa encoder"),
                        });
                {
                    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("pass2: jfa"),
                        timestamp_writes: None,
                    });
                    pass.set_pipeline(&self.jfa_pipeline);
                    pass.set_bind_group(0, &jfa_bg, &[]);
                    pass.dispatch_workgroups(workgroups, workgroups, 1);
                }
                gpu.queue.submit(Some(encoder.finish()));
                src_is_a = !src_is_a;
            }

            // The final JFA result is in whichever buffer was last written to
            let final_jfa_buf = if src_is_a { &jfa_buf_a } else { &jfa_buf_b };

            // --- Pass 3: Terrain generation ---
            let terrain_params = TerrainGenParams {
                face: face_idx,
                resolution,
                num_plates: crate::tectonic_history::plate_count(plates) as u32,
                seed,
                amplitude,
                frequency,
                octaves,
                gain,
                lacunarity,
                tile_offset_x: 0,
                tile_offset_y: 0,
                full_resolution: resolution,
                mountain_scale,
                boundary_width,
                warp_strength,
                detail_scale,
                surface_gravity,
                tectonics_factor,
                surface_age,
                continental_scale,
                crater_age_gyr: 0.0,
                crater_erosion: 0.0,
                mare_flooding: 0.0,
                shield_volcanism: 0.0,
                dichotomy: 0.0,
                stagnant_lid: 0.0,
                radius_km: 0.0,
                airless: 0.0,
                gullies: 0.0,
                _pad: [0.0; 3],
            };
            let terrain_params_buf =
                gpu.device
                    .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                        label: Some("terrain params"),
                        contents: bytemuck::bytes_of(&terrain_params),
                        usage: wgpu::BufferUsages::UNIFORM,
                    });
            let terrain_bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("terrain bg"),
                layout: &self.terrain_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: plates_buffer.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: terrain_params_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: plate_idx_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: final_jfa_buf.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: heightmap_buf.as_entire_binding(),
                    },
                ],
            });

            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("terrain encoder"),
                });
            {
                let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                    label: Some("pass3: terrain"),
                    timestamp_writes: None,
                });
                pass.set_pipeline(&self.terrain_pipeline);
                pass.set_bind_group(0, &terrain_bg, &[]);
                pass.dispatch_workgroups(workgroups, workgroups, 1);
            }

            // Readback
            encoder.copy_buffer_to_buffer(
                &heightmap_buf,
                0,
                &staging_buf,
                0,
                total_pixels as u64 * f32_size,
            );
            gpu.queue.submit(Some(encoder.finish()));

            staging_buf.slice(..).map_async(wgpu::MapMode::Read, |_| {});
            let _ = gpu.device.poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            });
            let mapped = staging_buf.slice(..).get_mapped_range();
            faces[face_idx as usize] = bytemuck::cast_slice(&mapped).to_vec();
            drop(mapped);
            staging_buf.unmap();
        }

        TectonicTerrain { faces, resolution }
    }
}

// ---- Erosion Pipeline ----

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
pub struct ErosionParams {
    pub width: u32,
    pub height: u32,
    pub full_resolution: u32,
    pub row_offset: u32,
    pub erosion_rate: f32,
    pub deposition_rate: f32,
    pub min_slope: f32,
    pub channel_threshold: f32,
    pub ocean_level: f32,
    pub seed: u32,
    pub face: u32,
    pub base_temp_c: f32,
    pub axial_tilt_rad: f32,
    pub moisture: f32,
    pub ocean_fraction: f32,
    pub surface_pressure_bar: f32,
}

#[derive(Copy, Clone, Debug)]
pub struct ErosionClimate {
    pub seed: u32,
    pub base_temp_c: f32,
    pub axial_tilt_rad: f32,
    pub moisture: f32,
    pub ocean_fraction: f32,
    pub surface_pressure_bar: f32,
}

impl Default for ErosionClimate {
    fn default() -> Self {
        Self {
            seed: 42,
            base_temp_c: 15.0,
            axial_tilt_rad: 23.5_f32.to_radians(),
            moisture: 1.0,
            ocean_fraction: 0.7,
            surface_pressure_bar: 1.0,
        }
    }
}

#[derive(Copy, Clone, Debug, PartialEq, Eq)]
struct ErosionTile {
    row_offset: u32,
    interior_rows: u32,
}

struct ErosionTileBuffers {
    tile: ErosionTile,
    height_a: wgpu::Buffer,
    height_b: wgpu::Buffer,
    water_a: wgpu::Buffer,
    water_b: wgpu::Buffer,
    routing: wgpu::Buffer,
    params: wgpu::Buffer,
}

#[derive(Debug, thiserror::Error)]
pub enum ErosionError {
    #[error(
        "erosion at {resolution}px requires a storage binding larger than the device limit of {max_binding_bytes} bytes"
    )]
    InsufficientStorageBinding {
        resolution: u32,
        max_binding_bytes: u64,
    },
    #[error("erosion readback cancelled")]
    ReadbackCancelled,
    #[error("erosion readback failed: {0}")]
    ReadbackFailed(String),
    #[error("erosion memory estimate overflowed")]
    MemoryEstimateOverflow,
}

fn erosion_tiles(
    resolution: u32,
    max_binding_bytes: u64,
) -> Result<Vec<ErosionTile>, ErosionError> {
    let row_bytes = u64::from(resolution)
        // Routing stores an inverse slope sum and local runoff per pixel.
        .checked_mul(std::mem::size_of::<[f32; 2]>() as u64)
        .ok_or(ErosionError::MemoryEstimateOverflow)?;
    let rows_with_halo = max_binding_bytes / row_bytes;
    let max_interior_rows =
        rows_with_halo
            .checked_sub(2)
            .ok_or(ErosionError::InsufficientStorageBinding {
                resolution,
                max_binding_bytes,
            })? as u32;
    if max_interior_rows == 0 {
        return Err(ErosionError::InsufficientStorageBinding {
            resolution,
            max_binding_bytes,
        });
    }

    let tile_count = resolution.div_ceil(max_interior_rows);
    let rows_per_tile = resolution.div_ceil(tile_count);
    Ok((0..resolution)
        .step_by(rows_per_tile as usize)
        .map(|row_offset| ErosionTile {
            row_offset,
            interior_rows: (resolution - row_offset).min(rows_per_tile),
        })
        .collect())
}

fn erosion_wait_error(error: crate::gpu::GpuWaitError) -> ErosionError {
    match error {
        crate::gpu::GpuWaitError::Cancelled => ErosionError::ReadbackCancelled,
        crate::gpu::GpuWaitError::Disconnected => {
            ErosionError::ReadbackFailed("callback disconnected".into())
        }
        crate::gpu::GpuWaitError::Poll(error) => ErosionError::ReadbackFailed(error),
    }
}

/// Submits one erosion batch, waits for the queue to drain (keeping each
/// submission short), and returns a fresh encoder for the next batch.
async fn submit_erosion_batch(
    gpu: &GpuContext,
    encoder: wgpu::CommandEncoder,
    cancel: &std::sync::atomic::AtomicBool,
) -> Result<wgpu::CommandEncoder, ErosionError> {
    crate::gpu::submit_and_wait(gpu, encoder, Some(cancel))
        .await
        .map_err(erosion_wait_error)?;
    Ok(gpu
        .device
        .create_command_encoder(&wgpu::CommandEncoderDescriptor {
            label: Some("erosion batch"),
        }))
}

#[derive(Clone)]
pub struct ErosionPipeline {
    prepare_pipeline: wgpu::ComputePipeline,
    flow_pipeline: wgpu::ComputePipeline,
    erode_pipeline: wgpu::ComputePipeline,
    bind_group_layout: wgpu::BindGroupLayout,
}

impl ErosionPipeline {
    pub fn aggregate_tiled_bytes(
        resolution: u32,
        limits: &wgpu::Limits,
    ) -> Result<u64, ErosionError> {
        let max_binding_bytes =
            u64::from(limits.max_storage_buffer_binding_size).min(limits.max_buffer_size);
        let tiles = erosion_tiles(resolution, max_binding_bytes)?;
        let rows_with_halos = tiles.iter().try_fold(0_u64, |total, tile| {
            total
                .checked_add(u64::from(tile.interior_rows) + 2)
                .ok_or(ErosionError::MemoryEstimateOverflow)
        })?;
        u64::from(resolution)
            .checked_mul(rows_with_halos)
            .and_then(|values| values.checked_mul(std::mem::size_of::<f32>() as u64))
            // Four scalar storage fields, vec2 routing, and scalar staging.
            .and_then(|tile_bytes| tile_bytes.checked_mul(7))
            .ok_or(ErosionError::MemoryEstimateOverflow)
    }

    pub fn new(gpu: &GpuContext) -> Self {
        let shader_source = format!(
            "{}\n{}\n{}\n{}",
            include_str!("shaders/noise.wgsl"),
            include_str!("shaders/climate.wgsl"),
            include_str!("shaders/cube_sphere.wgsl"),
            include_str!("shaders/erosion.wgsl"),
        );

        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("erosion shader"),
                source: wgpu::ShaderSource::Wgsl(shader_source.into()),
            });

        let bind_group_layout =
            gpu.device
                .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                    label: Some("erosion bgl"),
                    entries: &[
                        // binding 0: input height (read-only)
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
                        // binding 1: output height (read-write)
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
                        // binding 3: water_in (read-only)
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
                        // binding 4: water_out (read-write)
                        wgpu::BindGroupLayoutEntry {
                            binding: 4,
                            visibility: wgpu::ShaderStages::COMPUTE,
                            ty: wgpu::BindingType::Buffer {
                                ty: wgpu::BufferBindingType::Storage { read_only: false },
                                has_dynamic_offset: false,
                                min_binding_size: None,
                            },
                            count: None,
                        },
                        create_storage_entry(5, false),
                    ],
                });

        let pipeline_layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("erosion pipeline layout"),
                bind_group_layouts: &[&bind_group_layout],
                push_constant_ranges: &[],
            });

        let prepare_pipeline =
            gpu.device
                .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                    label: Some("erosion runoff and routing"),
                    layout: Some(&pipeline_layout),
                    module: &shader,
                    entry_point: Some("prepare_flow"),
                    compilation_options: Default::default(),
                    cache: None,
                });

        let flow_pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("flow accumulation pipeline"),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some("accumulate_flow"),
                compilation_options: Default::default(),
                cache: None,
            });

        let erode_pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("erosion pipeline"),
                layout: Some(&pipeline_layout),
                module: &shader,
                entry_point: Some("erode"),
                compilation_options: Default::default(),
                cache: None,
            });

        Self {
            prepare_pipeline,
            flow_pipeline,
            erode_pipeline,
            bind_group_layout,
        }
    }

    /// Run climate-weighted drainage, stream incision, and coastal smoothing.
    pub fn erode(
        &self,
        gpu: &GpuContext,
        terrain: &mut TectonicTerrain,
        iterations: u32,
        ocean_level: f32,
        climate: ErosionClimate,
    ) -> Result<(), ErosionError> {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        self.erode_with_cancel(gpu, terrain, iterations, ocean_level, climate, &cancel)
    }

    pub fn erode_with_cancel(
        &self,
        gpu: &GpuContext,
        terrain: &mut TectonicTerrain,
        iterations: u32,
        ocean_level: f32,
        climate: ErosionClimate,
        cancel: &std::sync::atomic::AtomicBool,
    ) -> Result<(), ErosionError> {
        self.erode_batched(gpu, terrain, iterations, ocean_level, climate, cancel, 32)
    }

    /// [`Self::erode`] for callers that cannot block on the GPU (the browser).
    pub async fn erode_async(
        &self,
        gpu: &GpuContext,
        terrain: &mut TectonicTerrain,
        iterations: u32,
        ocean_level: f32,
        climate: ErosionClimate,
    ) -> Result<(), ErosionError> {
        let cancel = std::sync::atomic::AtomicBool::new(false);
        self.erode_batched_async(gpu, terrain, iterations, ocean_level, climate, &cancel, 32)
            .await
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "terrain passes take the GPU context, grid layout and generation inputs explicitly"
    )]
    fn erode_batched(
        &self,
        gpu: &GpuContext,
        terrain: &mut TectonicTerrain,
        iterations: u32,
        ocean_level: f32,
        climate: ErosionClimate,
        cancel: &std::sync::atomic::AtomicBool,
        flow_batch_size: u32,
    ) -> Result<(), ErosionError> {
        #[cfg(not(target_arch = "wasm32"))]
        {
            pollster::block_on(self.erode_batched_async(
                gpu,
                terrain,
                iterations,
                ocean_level,
                climate,
                cancel,
                flow_batch_size,
            ))
        }
        #[cfg(target_arch = "wasm32")]
        {
            let _ = (
                gpu,
                terrain,
                iterations,
                ocean_level,
                climate,
                cancel,
                flow_batch_size,
            );
            Err(ErosionError::ReadbackFailed(
                "the browser cannot block on erosion readback; use erode_async".into(),
            ))
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "terrain passes take the GPU context, grid layout and generation inputs explicitly"
    )]
    async fn erode_batched_async(
        &self,
        gpu: &GpuContext,
        terrain: &mut TectonicTerrain,
        iterations: u32,
        ocean_level: f32,
        climate: ErosionClimate,
        cancel: &std::sync::atomic::AtomicBool,
        flow_batch_size: u32,
    ) -> Result<(), ErosionError> {
        if iterations == 0 || climate.ocean_fraction <= 0.0 {
            return Ok(());
        }

        let res = terrain.resolution;
        let limits = gpu.device.limits();
        let tiles = erosion_tiles(
            res,
            u64::from(limits.max_storage_buffer_binding_size).min(limits.max_buffer_size),
        )?;
        // Resolution-adaptive: longer propagation for higher resolution
        let flow_sub_iterations = if climate.moisture <= 0.0 {
            0
        } else {
            (res / 8).max(16)
        };

        for (face_idx, face_heights) in terrain.faces.iter_mut().enumerate() {
            if cancel.load(std::sync::atomic::Ordering::Relaxed) {
                return Err(ErosionError::ReadbackCancelled);
            }
            let tile_buffers: Vec<_> = tiles
                .iter()
                .copied()
                .map(|tile| {
                    let height = (0..tile.interior_rows + 2)
                        .flat_map(|local_y| {
                            let global_y =
                                (tile.row_offset + local_y).saturating_sub(1).min(res - 1);
                            let start = (global_y * res) as usize;
                            face_heights[start..start + res as usize].iter().copied()
                        })
                        .collect::<Vec<_>>();
                    let tile_pixels = u64::from(res) * u64::from(tile.interior_rows + 2);
                    let usage = wgpu::BufferUsages::STORAGE
                        | wgpu::BufferUsages::COPY_SRC
                        | wgpu::BufferUsages::COPY_DST;
                    let params = ErosionParams {
                        width: res,
                        height: tile.interior_rows + 2,
                        full_resolution: res,
                        row_offset: tile.row_offset,
                        erosion_rate: 0.05,
                        deposition_rate: 0.05,
                        min_slope: 0.001,
                        channel_threshold: 8.0,
                        ocean_level,
                        seed: climate.seed,
                        face: face_idx as u32,
                        base_temp_c: climate.base_temp_c,
                        axial_tilt_rad: climate.axial_tilt_rad,
                        moisture: climate.moisture,
                        ocean_fraction: climate.ocean_fraction,
                        surface_pressure_bar: climate.surface_pressure_bar,
                    };
                    ErosionTileBuffers {
                        tile,
                        height_a: gpu.device.create_buffer_init(
                            &wgpu::util::BufferInitDescriptor {
                                label: Some("erosion height A"),
                                contents: bytemuck::cast_slice(&height),
                                usage,
                            },
                        ),
                        height_b: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("erosion height B"),
                            size: tile_pixels * std::mem::size_of::<f32>() as u64,
                            usage,
                            mapped_at_creation: false,
                        }),
                        water_a: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("erosion water A"),
                            size: tile_pixels * std::mem::size_of::<f32>() as u64,
                            usage,
                            mapped_at_creation: false,
                        }),
                        water_b: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("erosion water B"),
                            size: tile_pixels * std::mem::size_of::<f32>() as u64,
                            usage,
                            mapped_at_creation: false,
                        }),
                        routing: gpu.device.create_buffer(&wgpu::BufferDescriptor {
                            label: Some("erosion routing and runoff"),
                            size: tile_pixels * std::mem::size_of::<[f32; 2]>() as u64,
                            usage,
                            mapped_at_creation: false,
                        }),
                        params: gpu
                            .device
                            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                                label: Some("erosion params"),
                                contents: bytemuck::bytes_of(&params),
                                usage: wgpu::BufferUsages::UNIFORM,
                            }),
                    }
                })
                .collect();

            let bind_group = |label,
                              tile: &ErosionTileBuffers,
                              input_height: &wgpu::Buffer,
                              output_height: &wgpu::Buffer,
                              water_in: &wgpu::Buffer,
                              water_out: &wgpu::Buffer| {
                gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some(label),
                    layout: &self.bind_group_layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: input_height.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: output_height.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: tile.params.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: water_in.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: water_out.as_entire_binding(),
                        },
                        wgpu::BindGroupEntry {
                            binding: 5,
                            resource: tile.routing.as_entire_binding(),
                        },
                    ],
                })
            };
            let mut encoder = gpu
                .device
                .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                    label: Some("erosion encoder"),
                });
            // Only height/water parity changes; reuse descriptors across all passes.
            let bind_groups: Vec<_> = tile_buffers
                .iter()
                .map(|tile| {
                    [
                        bind_group(
                            "erosion AA",
                            tile,
                            &tile.height_a,
                            &tile.height_b,
                            &tile.water_a,
                            &tile.water_b,
                        ),
                        bind_group(
                            "erosion AB",
                            tile,
                            &tile.height_a,
                            &tile.height_b,
                            &tile.water_b,
                            &tile.water_a,
                        ),
                        bind_group(
                            "erosion BA",
                            tile,
                            &tile.height_b,
                            &tile.height_a,
                            &tile.water_a,
                            &tile.water_b,
                        ),
                        bind_group(
                            "erosion BB",
                            tile,
                            &tile.height_b,
                            &tile.height_a,
                            &tile.water_b,
                            &tile.water_a,
                        ),
                    ]
                })
                .collect();

            macro_rules! synchronize_halos {
                ($field:ident, $components:expr) => {
                    let row_bytes =
                        u64::from(res) * std::mem::size_of::<f32>() as u64 * $components;
                    for pair in tile_buffers.windows(2) {
                        let upper = &pair[0];
                        let lower = &pair[1];
                        encoder.copy_buffer_to_buffer(
                            &upper.$field,
                            u64::from(upper.tile.interior_rows) * row_bytes,
                            &lower.$field,
                            0,
                            row_bytes,
                        );
                        encoder.copy_buffer_to_buffer(
                            &lower.$field,
                            row_bytes,
                            &upper.$field,
                            u64::from(upper.tile.interior_rows + 1) * row_bytes,
                            row_bytes,
                        );
                    }
                };
            }

            for iter in 0..iterations {
                if iter.is_multiple_of(2) {
                    synchronize_halos!(height_a, 1);
                } else {
                    synchronize_halos!(height_b, 1);
                }
                // Height is fixed during accumulation: cache its downhill weights
                // and rainfall once, and restart runoff from the local source.
                for (tile, groups) in tile_buffers.iter().zip(&bind_groups) {
                    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("prepare flow"),
                        timestamp_writes: None,
                    });
                    pass.set_pipeline(&self.prepare_pipeline);
                    pass.set_bind_group(0, &groups[((iter % 2) * 2 + 1) as usize], &[]);
                    pass.dispatch_workgroups(
                        res.div_ceil(16),
                        (tile.tile.interior_rows + 2).div_ceil(16),
                        1,
                    );
                }
                synchronize_halos!(routing, 2);
                // Phase 1: Flow accumulation with the current height and water buffers.
                for sub in 0..flow_sub_iterations {
                    if sub.is_multiple_of(2) {
                        synchronize_halos!(water_a, 1);
                    } else {
                        synchronize_halos!(water_b, 1);
                    }
                    for (tile, groups) in tile_buffers.iter().zip(&bind_groups) {
                        let flow_bg = &groups[((iter % 2) * 2 + sub % 2) as usize];
                        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                            label: Some("flow pass"),
                            timestamp_writes: None,
                        });
                        pass.set_pipeline(&self.flow_pipeline);
                        pass.set_bind_group(0, flow_bg, &[]);
                        pass.dispatch_workgroups(
                            res.div_ceil(16),
                            (tile.tile.interior_rows + 2).div_ceil(16),
                            1,
                        );
                    }
                    if (sub + 1).is_multiple_of(flow_batch_size) {
                        encoder = submit_erosion_batch(gpu, encoder, cancel).await?;
                    }
                }

                // Phase 2: Erosion — reads final water, writes new height
                for (tile, groups) in tile_buffers.iter().zip(&bind_groups) {
                    let erode_bg = &groups[((iter % 2) * 2 + flow_sub_iterations % 2) as usize];
                    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                        label: Some("erode pass"),
                        timestamp_writes: None,
                    });
                    pass.set_pipeline(&self.erode_pipeline);
                    pass.set_bind_group(0, erode_bg, &[]);
                    pass.dispatch_workgroups(
                        res.div_ceil(16),
                        (tile.tile.interior_rows + 2).div_ceil(16),
                        1,
                    );
                }
                encoder = submit_erosion_batch(gpu, encoder, cancel).await?;
            }

            let staging: Vec<_> = tile_buffers
                .iter()
                .map(|tile| {
                    let size = u64::from(res)
                        * u64::from(tile.tile.interior_rows + 2)
                        * std::mem::size_of::<f32>() as u64;
                    let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                        label: Some("erosion staging"),
                        size,
                        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                        mapped_at_creation: false,
                    });
                    let result = if iterations.is_multiple_of(2) {
                        &tile.height_a
                    } else {
                        &tile.height_b
                    };
                    encoder.copy_buffer_to_buffer(result, 0, &staging, 0, size);
                    staging
                })
                .collect();
            gpu.queue.submit(Some(encoder.finish()));

            // Request every tile's mapping before waiting on any of them.
            let mappings: Vec<_> = staging
                .iter()
                .map(|buffer| {
                    let (sender, receiver) = futures_channel::oneshot::channel();
                    buffer
                        .slice(..)
                        .map_async(wgpu::MapMode::Read, move |result| {
                            let _ = sender.send(result.map_err(|error| error.to_string()));
                        });
                    receiver
                })
                .collect();
            for receiver in mappings {
                crate::gpu::wait_for_callback(gpu, receiver, Some(cancel))
                    .await
                    .map_err(erosion_wait_error)?
                    .map_err(ErosionError::ReadbackFailed)?;
            }

            let mut face = vec![0.0; (res * res) as usize];
            for (tile, staging) in tile_buffers.iter().zip(&staging) {
                let mapped = staging.slice(..).get_mapped_range();
                let values: &[f32] = bytemuck::cast_slice(&mapped);
                for row in 0..tile.tile.interior_rows as usize {
                    let source = (row + 1) * res as usize;
                    let destination = (tile.tile.row_offset as usize + row) * res as usize;
                    face[destination..destination + res as usize]
                        .copy_from_slice(&values[source..source + res as usize]);
                }
                drop(mapped);
                staging.unmap();
            }
            // Face-local drainage has no neighboring-face water state. Fade its
            // height delta to zero with zero edge derivative so it cannot bake
            // a discontinuity into the shared edge or the 8K meso reconstruction.
            let edge_width = iterations.saturating_add(2).min(res / 8).max(2) as f32;
            for y in 0..res {
                for x in 0..res {
                    let distance = x.min(res - 1 - x).min(y.min(res - 1 - y)) as f32;
                    let t = (distance / edge_width).clamp(0.0, 1.0);
                    let weight = t * t * (3.0 - 2.0 * t);
                    let index = (y * res + x) as usize;
                    let original = face_heights[index];
                    face[index] = original + (face[index] - original) * weight;
                }
            }
            *face_heights = face;
        }
        Ok(())
    }
}

// ============ Wind Field Pipeline ============
// Analytical circulation and pressure from terrain + continentality.
// 4-mode compute shader: init_cont → smooth_cont → pressure → wind.

#[repr(C)]
#[derive(Copy, Clone, Pod, Zeroable)]
pub struct WindFieldParams {
    pub face: u32,
    pub resolution: u32,
    pub mode: u32,
    pub seed: u32,
    pub ocean_level: f32,
    pub axial_tilt_rad: f32,
    pub season: f32,
    pub smooth_weight: f32,
    pub rotation_rate: f32, // relative to Earth (1.0 = 24h)
    pub base_temp_c: f32,   // planet mean temperature °C
    pub atm_pressure: f32,  // atmospheric pressure in bar (1.0 = Earth)
    /// FE-084: wind speed multiplier; scales mesoscale steering above ws=1.
    pub wind_scale: f32,
}

pub struct WindField {
    pub wind: Vec<f32>, // 3 * 6 * res² floats (3D tangent vectors, all faces packed)
    pub continentality: [Vec<f32>; 6], // per-face continentality [0,1]
    pub pressure: [Vec<f32>; 6], // per-face pressure (hPa deviation)
    pub resolution: u32,
}

#[derive(Clone)]
pub struct WindFieldPipeline {
    pipeline: wgpu::ComputePipeline,
    bind_group_layout: wgpu::BindGroupLayout,
}

pub struct DynamicsTextures {
    _wind_continentality: wgpu::Texture,
    _pressure: wgpu::Texture,
    wind_continentality_storage: wgpu::TextureView,
    pressure_storage: wgpu::TextureView,
    pub wind_continentality: wgpu::TextureView,
    pub pressure: wgpu::TextureView,
    pub resolution: u32,
    nearly_all_ocean: std::cell::Cell<bool>,
}

impl DynamicsTextures {
    pub(crate) fn is_nearly_all_ocean(&self) -> bool {
        self.nearly_all_ocean.get()
    }
}

fn terrain_is_nearly_all_ocean(terrain: &TectonicTerrain, ocean_level: f32) -> bool {
    terrain
        .faces
        .iter()
        .flatten()
        .all(|height| *height <= ocean_level)
}

impl WindFieldPipeline {
    pub fn new(gpu: &GpuContext) -> Result<Self, String> {
        let features = gpu.rgba16float_features;
        let required = wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING;
        if !features.allowed_usages.contains(required)
            || !features
                .flags
                .contains(wgpu::TextureFormatFeatureFlags::FILTERABLE)
        {
            return Err(format!(
                "GPU adapter '{}' does not support filterable Rgba16Float storage cubemaps",
                gpu.adapter_name()
            ));
        }
        let src = format!(
            "{}\n{}\n{}\n{}",
            include_str!("shaders/cube_sphere.wgsl"),
            include_str!("shaders/noise.wgsl"),
            include_str!("shaders/climate.wgsl"),
            include_str!("shaders/wind_field.wgsl"),
        );
        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("wind field shader"),
                source: wgpu::ShaderSource::Wgsl(src.into()),
            });

        let bgl = gpu
            .device
            .create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("wind field bgl"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Uniform,
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: true },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 2,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::Buffer {
                            ty: wgpu::BufferBindingType::Storage { read_only: false },
                            has_dynamic_offset: false,
                            min_binding_size: None,
                        },
                        count: None,
                    },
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
                    wgpu::BindGroupLayoutEntry {
                        binding: 4,
                        visibility: wgpu::ShaderStages::COMPUTE,
                        ty: wgpu::BindingType::StorageTexture {
                            access: wgpu::StorageTextureAccess::WriteOnly,
                            format: wgpu::TextureFormat::Rgba16Float,
                            view_dimension: wgpu::TextureViewDimension::D2Array,
                        },
                        count: None,
                    },
                ],
            });
        let layout = gpu
            .device
            .create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("wind field layout"),
                bind_group_layouts: &[&bgl],
                push_constant_ranges: &[],
            });
        let pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("wind field pipeline"),
                layout: Some(&layout),
                module: &shader,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });
        Ok(Self {
            pipeline,
            bind_group_layout: bgl,
        })
    }

    pub fn create_textures(
        &self,
        gpu: &GpuContext,
        resolution: u32,
        terrain: &TectonicTerrain,
        ocean_level: f32,
    ) -> DynamicsTextures {
        let textures = self.create_empty_textures(gpu, resolution);
        textures
            .nearly_all_ocean
            .set(terrain_is_nearly_all_ocean(terrain, ocean_level));
        textures
    }

    fn create_empty_textures(&self, gpu: &GpuContext, resolution: u32) -> DynamicsTextures {
        let create = |label| {
            gpu.device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d {
                    width: resolution,
                    height: resolution,
                    depth_or_array_layers: 6,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rgba16Float,
                usage: wgpu::TextureUsages::STORAGE_BINDING
                    | wgpu::TextureUsages::TEXTURE_BINDING
                    | wgpu::TextureUsages::COPY_SRC
                    | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let wind = create("wind and continentality cubemap");
        let pressure = create("pressure cubemap");
        let storage = |texture: &wgpu::Texture| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::D2Array),
                ..Default::default()
            })
        };
        let cube = |texture: &wgpu::Texture| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(wgpu::TextureViewDimension::Cube),
                ..Default::default()
            })
        };
        DynamicsTextures {
            wind_continentality_storage: storage(&wind),
            pressure_storage: storage(&pressure),
            wind_continentality: cube(&wind),
            pressure: cube(&pressure),
            _wind_continentality: wind,
            _pressure: pressure,
            resolution,
            nearly_all_ocean: std::cell::Cell::new(false),
        }
    }

    // ponytail: narrow diagnostics path used by sweep validation and weather tests only
    pub fn create_test_textures(
        &self,
        gpu: &GpuContext,
        resolution: u32,
        field: impl Fn([f32; 3]) -> ([f32; 4], f32),
    ) -> DynamicsTextures {
        let textures = self.create_empty_textures(gpu, resolution);
        let mut nearly_all_ocean = true;
        for face in 0..6 {
            let mut wind = Vec::with_capacity((resolution * resolution * 4) as usize);
            let mut pressure = Vec::with_capacity((resolution * resolution * 4) as usize);
            for y in 0..resolution {
                for x in 0..resolution {
                    let pos = crate::cube_sphere::cube_to_sphere(
                        face,
                        x as f32 / (resolution - 1) as f32,
                        y as f32 / (resolution - 1) as f32,
                    );
                    let (wind_value, pressure_value) = field(pos);
                    nearly_all_ocean &= wind_value[3] <= 0.01;
                    wind.extend(wind_value.map(|value| half::f16::from_f32(value).to_bits()));
                    pressure.extend(
                        [pressure_value, 0.0, 0.0, 0.0]
                            .map(|value| half::f16::from_f32(value).to_bits()),
                    );
                }
            }
            for (texture, data) in [
                (&textures._wind_continentality, &wind),
                (&textures._pressure, &pressure),
            ] {
                gpu.queue.write_texture(
                    wgpu::TexelCopyTextureInfo {
                        texture,
                        mip_level: 0,
                        origin: wgpu::Origin3d {
                            x: 0,
                            y: 0,
                            z: face,
                        },
                        aspect: wgpu::TextureAspect::All,
                    },
                    bytemuck::cast_slice(data),
                    wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(resolution * 8),
                        rows_per_image: Some(resolution),
                    },
                    wgpu::Extent3d {
                        width: resolution,
                        height: resolution,
                        depth_or_array_layers: 1,
                    },
                );
            }
        }
        textures.nearly_all_ocean.set(nearly_all_ocean);
        textures
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "terrain passes take the GPU context, grid layout and generation inputs explicitly"
    )]
    fn dispatch_mode(
        &self,
        gpu: &GpuContext,
        mode: u32,
        face: u32,
        resolution: u32,
        seed: u32,
        ocean_level: f32,
        axial_tilt_rad: f32,
        season: f32,
        smooth_weight: f32,
        earth_relative_rotation_rate: f32,
        base_temp_c: f32,
        atm_pressure: f32,
        wind_scale: f32,
        src_buf: &wgpu::Buffer,
        dst_buf: &wgpu::Buffer,
        height_buf: &wgpu::Buffer,
        output_view: &wgpu::TextureView,
    ) {
        let p = WindFieldParams {
            face,
            resolution,
            mode,
            seed,
            ocean_level,
            axial_tilt_rad,
            season,
            smooth_weight,
            rotation_rate: earth_relative_rotation_rate,
            base_temp_c,
            atm_pressure,
            wind_scale,
        };
        let p_buf = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("wind p"),
                contents: bytemuck::bytes_of(&p),
                usage: wgpu::BufferUsages::UNIFORM,
            });
        let bg = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &self.bind_group_layout,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: p_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: src_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 2,
                    resource: dst_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: height_buf.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 4,
                    resource: wgpu::BindingResource::TextureView(output_view),
                },
            ],
        });
        let wg = resolution.div_ceil(16);
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = enc.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &bg, &[]);
            pass.dispatch_workgroups(wg, wg, 1);
        }
        gpu.queue.submit(std::iter::once(enc.finish()));
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "terrain passes take the GPU context, grid layout and generation inputs explicitly"
    )]
    pub fn generate(
        &self,
        gpu: &GpuContext,
        terrain: &TectonicTerrain,
        resolution: u32,
        seed: u32,
        ocean_level: f32,
        axial_tilt_rad: f32,
        season: f32,
        earth_relative_rotation_rate: f32,
        base_temp_c: f32,
        atm_pressure: f32,
        wind_scale: f32,
    ) -> WindField {
        let ppf = (resolution * resolution) as usize;
        let total_1c = 6 * ppf; // 1-component buffer (continentality, pressure)
        let total_3c = 3 * total_1c; // 3-component buffer (wind vectors)
        let textures = self.create_textures(gpu, resolution, terrain, ocean_level);

        // Pack all 6 faces of height into one buffer
        let mut all_height = vec![0.0f32; total_1c];
        for (i, face) in terrain.faces.iter().enumerate() {
            // Resample terrain to wind field resolution if needed
            let src_res = (face.len() as f32).sqrt() as usize;
            for y in 0..resolution as usize {
                for x in 0..resolution as usize {
                    let sx = x * src_res / resolution as usize;
                    let sy = y * src_res / resolution as usize;
                    all_height[i * ppf + y * resolution as usize + x] = face[sy * src_res + sx];
                }
            }
        }
        let height_buf = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("wind height"),
                contents: bytemuck::cast_slice(&all_height),
                usage: wgpu::BufferUsages::STORAGE,
            });

        let buf_a = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wind A"),
            size: (total_1c * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let buf_b = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wind B"),
            size: (total_1c * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Wind output needs 3× space (3D vectors)
        let wind_buf = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wind out"),
            size: (total_3c * 4) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });

        // === Phase 1: Continentality ===
        // Mode 0: Init (ocean=0, land=1) → buf_a
        for face in 0..6u32 {
            self.dispatch_mode(
                gpu,
                0,
                face,
                resolution,
                seed,
                ocean_level,
                axial_tilt_rad,
                season,
                0.0,
                earth_relative_rotation_rate,
                base_temp_c,
                atm_pressure,
                wind_scale,
                &buf_b,
                &buf_a,
                &height_buf,
                &textures.wind_continentality_storage,
            );
        }

        // Mode 1: Smooth (80 iterations at weight 0.22, ping-pong buf_a ↔ buf_b)
        // Wider diffusion (was 40 @ 0.15) prevents hard cloud edges at coastlines.
        // Effective gradient width ≈ sqrt(80 * 0.22 * 2) ≈ 6 texels → ~1.4° on 384px cubemap.
        let mut src_is_a = true;
        for _ in 0..80 {
            for face in 0..6u32 {
                let (s, d) = if src_is_a {
                    (&buf_a, &buf_b)
                } else {
                    (&buf_b, &buf_a)
                };
                self.dispatch_mode(
                    gpu,
                    1,
                    face,
                    resolution,
                    seed,
                    ocean_level,
                    axial_tilt_rad,
                    season,
                    0.22,
                    earth_relative_rotation_rate,
                    base_temp_c,
                    atm_pressure,
                    wind_scale,
                    s,
                    d,
                    &height_buf,
                    &textures.wind_continentality_storage,
                );
            }
            src_is_a = !src_is_a;
        }

        // Read back continentality
        let cont_result = if src_is_a { &buf_a } else { &buf_b };
        let cont_data = self.readback_1c(gpu, cont_result, total_1c);

        // === Phase 2: Pressure ===
        // Continentality is in cont_result, pressure goes to the other buffer
        let pressure_dst = if src_is_a { &buf_b } else { &buf_a };
        for face in 0..6u32 {
            self.dispatch_mode(
                gpu,
                2,
                face,
                resolution,
                seed,
                ocean_level,
                axial_tilt_rad,
                season,
                0.0,
                earth_relative_rotation_rate,
                base_temp_c,
                atm_pressure,
                wind_scale,
                cont_result,
                pressure_dst,
                &height_buf,
                &textures.pressure_storage,
            );
        }

        // Read back pressure
        let pressure_data = self.readback_1c(gpu, pressure_dst, total_1c);

        // === Phase 3: Direct analytical wind (reads continentality for monsoon effects) ===
        for face in 0..6u32 {
            self.dispatch_mode(
                gpu,
                3,
                face,
                resolution,
                seed,
                ocean_level,
                axial_tilt_rad,
                season,
                0.0,
                earth_relative_rotation_rate,
                base_temp_c,
                atm_pressure,
                wind_scale,
                cont_result,
                &wind_buf,
                &height_buf,
                &textures.wind_continentality_storage,
            );
        }

        // Read back wind (3-component)
        let wind_data = self.readback_3c(gpu, &wind_buf, total_3c);

        // Split into per-face arrays
        let mut cont_faces: [Vec<f32>; 6] = Default::default();
        let mut press_faces: [Vec<f32>; 6] = Default::default();
        for i in 0..6 {
            cont_faces[i] = cont_data[i * ppf..(i + 1) * ppf].to_vec();
            press_faces[i] = pressure_data[i * ppf..(i + 1) * ppf].to_vec();
        }

        WindField {
            wind: wind_data,
            continentality: cont_faces,
            pressure: press_faces,
            resolution,
        }
    }

    #[expect(
        clippy::too_many_arguments,
        reason = "terrain passes take the GPU context, grid layout and generation inputs explicitly"
    )]
    /// Returns the wind as three floats per texel, for those who read it back.
    pub fn generate_gpu(
        &self,
        gpu: &GpuContext,
        terrain: &TectonicTerrain,
        textures: &DynamicsTextures,
        seed: u32,
        ocean_level: f32,
        axial_tilt_rad: f32,
        season: f32,
        earth_relative_rotation_rate: f32,
        base_temp_c: f32,
        atm_pressure: f32,
        wind_scale: f32,
    ) -> wgpu::Buffer {
        textures
            .nearly_all_ocean
            .set(terrain_is_nearly_all_ocean(terrain, ocean_level));
        let resolution = textures.resolution;
        let ppf = (resolution * resolution) as usize;
        let total = 6 * ppf;
        let mut all_height = vec![0.0f32; total];
        for (face_index, face) in terrain.faces.iter().enumerate() {
            let source_resolution = (face.len() as f32).sqrt() as usize;
            for y in 0..resolution as usize {
                for x in 0..resolution as usize {
                    let source_x = x * source_resolution / resolution as usize;
                    let source_y = y * source_resolution / resolution as usize;
                    all_height[face_index * ppf + y * resolution as usize + x] =
                        face[source_y * source_resolution + source_x];
                }
            }
        }
        let height = gpu
            .device
            .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                label: Some("wind height"),
                contents: bytemuck::cast_slice(&all_height),
                usage: wgpu::BufferUsages::STORAGE,
            });
        let buffer = |label| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: (total * std::mem::size_of::<f32>()) as u64,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        };
        let a = buffer("wind A");
        let b = buffer("wind B");
        let wind = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wind output"),
            size: (total * 3 * std::mem::size_of::<f32>()) as u64,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });

        for face in 0..6 {
            self.dispatch_mode(
                gpu,
                0,
                face,
                resolution,
                seed,
                ocean_level,
                axial_tilt_rad,
                season,
                0.0,
                earth_relative_rotation_rate,
                base_temp_c,
                atm_pressure,
                wind_scale,
                &b,
                &a,
                &height,
                &textures.wind_continentality_storage,
            );
        }
        let mut source_is_a = true;
        for _ in 0..80 {
            for face in 0..6 {
                let (source, destination) = if source_is_a { (&a, &b) } else { (&b, &a) };
                self.dispatch_mode(
                    gpu,
                    1,
                    face,
                    resolution,
                    seed,
                    ocean_level,
                    axial_tilt_rad,
                    season,
                    0.22,
                    earth_relative_rotation_rate,
                    base_temp_c,
                    atm_pressure,
                    wind_scale,
                    source,
                    destination,
                    &height,
                    &textures.wind_continentality_storage,
                );
            }
            source_is_a = !source_is_a;
        }
        let continentality = if source_is_a { &a } else { &b };
        let pressure = if source_is_a { &b } else { &a };
        for face in 0..6 {
            self.dispatch_mode(
                gpu,
                2,
                face,
                resolution,
                seed,
                ocean_level,
                axial_tilt_rad,
                season,
                0.0,
                earth_relative_rotation_rate,
                base_temp_c,
                atm_pressure,
                wind_scale,
                continentality,
                pressure,
                &height,
                &textures.pressure_storage,
            );
            self.dispatch_mode(
                gpu,
                3,
                face,
                resolution,
                seed,
                ocean_level,
                axial_tilt_rad,
                season,
                0.0,
                earth_relative_rotation_rate,
                base_temp_c,
                atm_pressure,
                wind_scale,
                continentality,
                &wind,
                &height,
                &textures.wind_continentality_storage,
            );
        }
        wind
    }

    /// Winds that carry rain over the untouched relief, at both solstices. They
    /// follow the planet alone, not the settings of its clouds, so that moving
    /// a cloud slider leaves the rivers where they are.
    pub async fn prevailing_winds(
        &self,
        gpu: &GpuContext,
        relief: &TectonicTerrain,
        sea_level: f32,
        rivers: &Rivers,
    ) -> Result<Winds, String> {
        let resolution = Winds::RESOLUTION;
        let textures = self.create_textures(gpu, resolution, relief, sea_level);
        let staged = [0.0, 1.0].map(|season| {
            let wind = self.generate_gpu(
                gpu,
                relief,
                &textures,
                rivers.seed,
                sea_level,
                rivers.axial_tilt_rad,
                season,
                rivers.rotation_rate,
                rivers.base_temp_c,
                rivers.surface_pressure_bar,
                1.0,
            );
            let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("prevailing wind staging"),
                size: wind.size(),
                usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            });
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            encoder.copy_buffer_to_buffer(&wind, 0, &staging, 0, wind.size());
            gpu.queue.submit(std::iter::once(encoder.finish()));
            staging
        });
        drop(textures);
        let mut seasons = [Vec::new(), Vec::new()];
        for (season, staging) in seasons.iter_mut().zip(staged) {
            crate::gpu::map_read(gpu, staging.slice(..), None)
                .await
                .map_err(|error| format!("prevailing winds: {error}"))?;
            let mapped = staging.slice(..).get_mapped_range();
            *season = bytemuck::cast_slice(&mapped).to_vec();
        }
        Ok(Winds {
            resolution,
            seasons,
        })
    }

    fn readback_1c(&self, gpu: &GpuContext, buf: &wgpu::Buffer, total: usize) -> Vec<f32> {
        let size = (total * 4) as u64;
        let staging = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("wind staging"),
            size,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let mut enc = gpu.device.create_command_encoder(&Default::default());
        enc.copy_buffer_to_buffer(buf, 0, &staging, 0, size);
        gpu.queue.submit(std::iter::once(enc.finish()));

        let slice = staging.slice(..);
        let (tx, rx) = std::sync::mpsc::channel();
        slice.map_async(wgpu::MapMode::Read, move |r| {
            let _ = tx.send(r);
        });
        let _ = gpu.device.poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: None,
        });
        rx.recv()
            .expect("readback callback ran")
            .expect("map wind readback buffer");

        let data = slice.get_mapped_range();
        bytemuck::cast_slice::<u8, f32>(&data).to_vec()
    }

    fn readback_3c(&self, gpu: &GpuContext, buf: &wgpu::Buffer, total: usize) -> Vec<f32> {
        self.readback_1c(gpu, buf, total) // same logic, different size
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::gpu::GpuContext;
    use crate::plates::{PlateGenParams, generate_plates};

    fn flat_terrain(resolution: u32) -> TectonicTerrain {
        TectonicTerrain {
            faces: std::array::from_fn(|face| {
                vec![if face % 2 == 0 { 0.2 } else { -0.2 }; (resolution * resolution) as usize]
            }),
            resolution,
        }
    }

    fn sloped_terrain(resolution: u32) -> TectonicTerrain {
        TectonicTerrain {
            faces: std::array::from_fn(|_| {
                (0..resolution * resolution)
                    .map(|index| (index / resolution + index % resolution) as f32 * 0.02)
                    .collect()
            }),
            resolution,
        }
    }

    #[test]
    fn prevailing_winds_blow_from_the_east_in_the_tropics_and_turn_with_the_seasons_gpu() {
        let gpu = GpuContext::new().unwrap();
        let resolution = 129;
        let relief = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![-0.5; resolution * resolution]),
            resolution: resolution as u32,
        };
        let earth = Rivers {
            strength: 1.0,
            glaciers: 0.0,
            seed: 42,
            base_temp_c: 15.0,
            axial_tilt_rad: 0.41,
            ocean_fraction: 0.7,
            surface_pressure_bar: 1.0,
            rotation_rate: 1.0,
        };
        let pipeline = WindFieldPipeline::new(&gpu).unwrap();
        let winds = pollster::block_on(pipeline.prevailing_winds(&gpu, &relief, 0.0, &earth));
        let winds = winds.expect("winds");
        let size = winds.resolution as usize;
        let axis = [0.0, earth.axial_tilt_rad.cos(), earth.axial_tilt_rad.sin()];
        for season in &winds.seasons {
            assert_eq!(season.len(), 6 * size * size);
            let (mut eastward, mut count) = (0.0, 0);
            for (index, wind) in season.iter().enumerate() {
                let place = |index: usize| index as f32 / (size - 1) as f32;
                let (u, v) = (place(index % size), place(index / size % size));
                let at = crate::cube_sphere::cube_to_sphere((index / (size * size)) as u32, u, v);
                let dot = |a: [f32; 3], b: [f32; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
                assert!(dot(*wind, at).abs() < 0.01 && dot(*wind, *wind) < 1.01);
                if dot(axis, at).abs() < 0.1 {
                    let east = [
                        axis[1] * at[2] - axis[2] * at[1],
                        axis[2] * at[0],
                        -axis[1] * at[0],
                    ];
                    eastward += dot(*wind, east);
                    count += 1;
                }
            }
            assert!(eastward / (count as f32) < -0.3, "trade winds blow west");
        }
        assert_ne!(winds.seasons[0], winds.seasons[1]);
    }

    #[test]
    fn erosion_tiles_keep_halo_bindings_within_device_limit() {
        let limit = 134_217_728;
        let tiles = erosion_tiles(8192, limit).expect("128 MiB should support tiled 8K erosion");
        assert!(tiles.len() > 1);
        assert_eq!(tiles.first().unwrap().row_offset, 0);
        assert_eq!(
            tiles.iter().map(|tile| tile.interior_rows).sum::<u32>(),
            8192
        );
        assert!(
            tiles.iter().all(|tile| {
                u64::from(8192_u32) * u64::from(tile.interior_rows + 2) * 8 <= limit
            })
        );

        let limits = wgpu::Limits {
            max_storage_buffer_binding_size: limit as u32,
            max_buffer_size: limit,
            ..Default::default()
        };
        let expected = tiles
            .iter()
            .map(|tile| u64::from(8192_u32) * u64::from(tile.interior_rows + 2) * 4 * 7)
            .sum::<u64>();
        assert_eq!(
            ErosionPipeline::aggregate_tiled_bytes(8192, &limits).unwrap(),
            expected
        );
    }

    #[test]
    fn erosion_tiles_return_a_structured_error_when_one_row_cannot_fit() {
        assert!(matches!(
            erosion_tiles(8192, 8192 * 4),
            Err(ErosionError::InsufficientStorageBinding { .. })
        ));
    }

    #[test]
    fn erosion_readback_observes_cancellation() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let pipeline = ErosionPipeline::new(&gpu);
        let mut terrain = sloped_terrain(16);
        let cancel = std::sync::atomic::AtomicBool::new(true);
        assert!(matches!(
            pipeline.erode_with_cancel(
                &gpu,
                &mut terrain,
                1,
                -1.0,
                ErosionClimate::default(),
                &cancel
            ),
            Err(ErosionError::ReadbackCancelled)
        ));
    }

    #[test]
    fn erosion_ping_pong_uses_latest_iteration() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let pipeline = ErosionPipeline::new(&gpu);
        let mut once = sloped_terrain(16);
        let mut twice = sloped_terrain(16);

        pipeline
            .erode(&gpu, &mut once, 1, 0.0, ErosionClimate::default())
            .unwrap();
        pipeline
            .erode(&gpu, &mut twice, 2, 0.0, ErosionClimate::default())
            .unwrap();

        assert_ne!(once.faces, twice.faces);
        assert!(
            twice
                .faces
                .iter()
                .flatten()
                .zip(sloped_terrain(16).faces.iter().flatten())
                .any(|(eroded, original)| eroded != original)
        );
    }

    #[test]
    fn erosion_batch_boundaries_preserve_height_and_water_parity() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let pipeline = ErosionPipeline::new(&gpu);
        let cancel = std::sync::atomic::AtomicBool::new(false);
        // 136px gives 17 flow passes, exercising odd water parity as well.
        for iterations in [2, 3] {
            let mut reference = sloped_terrain(136);
            let mut batched = reference.clone();
            pipeline
                .erode_batched(
                    &gpu,
                    &mut reference,
                    iterations,
                    -1.0,
                    ErosionClimate::default(),
                    &cancel,
                    u32::MAX,
                )
                .unwrap();
            pipeline
                .erode_batched(
                    &gpu,
                    &mut batched,
                    iterations,
                    -1.0,
                    ErosionClimate::default(),
                    &cancel,
                    3,
                )
                .unwrap();
            assert_eq!(reference.faces, batched.faces);
            assert!(
                batched
                    .faces
                    .iter()
                    .flatten()
                    .all(|height| height.is_finite())
            );
        }
    }

    #[test]
    fn zero_erosion_iterations_preserve_terrain() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let pipeline = ErosionPipeline::new(&gpu);
        let mut terrain = sloped_terrain(16);
        let original = sloped_terrain(16);

        pipeline
            .erode(&gpu, &mut terrain, 0, -1.0, ErosionClimate::default())
            .unwrap();

        assert_eq!(terrain.faces, original.faces);
    }

    fn read_texture(gpu: &GpuContext, texture: &wgpu::Texture, resolution: u32) -> Vec<f32> {
        let unpadded_bytes_per_row = resolution * 8;
        let bytes_per_row = unpadded_bytes_per_row.div_ceil(256) * 256;
        let buffer = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("dynamics test readback"),
            size: (bytes_per_row * resolution * 6) as u64,
            usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            mapped_at_creation: false,
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        encoder.copy_texture_to_buffer(
            texture.as_image_copy(),
            wgpu::TexelCopyBufferInfo {
                buffer: &buffer,
                layout: wgpu::TexelCopyBufferLayout {
                    offset: 0,
                    bytes_per_row: Some(bytes_per_row),
                    rows_per_image: Some(resolution),
                },
            },
            wgpu::Extent3d {
                width: resolution,
                height: resolution,
                depth_or_array_layers: 6,
            },
        );
        gpu.queue.submit(Some(encoder.finish()));
        buffer.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        gpu.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .unwrap();
        let mapped = buffer.slice(..).get_mapped_range();
        let mut values = Vec::with_capacity((resolution * resolution * 6 * 4) as usize);
        for row in mapped.chunks_exact(bytes_per_row as usize) {
            values.extend(
                row[..unpadded_bytes_per_row as usize]
                    .chunks_exact(2)
                    .map(|bytes| {
                        half::f16::from_bits(u16::from_le_bytes([bytes[0], bytes[1]])).to_f32()
                    }),
            );
        }
        values
    }

    #[test]
    fn test_gpu_dynamics_are_packed_deterministic_and_finite() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let pipeline = WindFieldPipeline::new(&gpu).expect("Rgba16Float dynamics unsupported");
        let terrain = flat_terrain(16);
        let generate = |textures: &DynamicsTextures| {
            pipeline.generate_gpu(
                &gpu, &terrain, textures, 42, 0.0, 0.4, 0.5, 1.0, 15.0, 1.0, 1.0,
            );
        };
        let first = pipeline.create_textures(&gpu, 16, &terrain, 0.0);
        let second = pipeline.create_textures(&gpu, 16, &terrain, 0.0);
        generate(&first);
        generate(&second);

        let first_wind = read_texture(&gpu, &first._wind_continentality, 16);
        let second_wind = read_texture(&gpu, &second._wind_continentality, 16);
        let pressure = read_texture(&gpu, &first._pressure, 16);
        assert_eq!(first_wind, second_wind);
        assert!(first_wind.iter().all(|value| value.is_finite()));
        assert!(pressure.iter().all(|value| value.is_finite()));
        assert!(
            first_wind
                .chunks_exact(4)
                .all(|pixel| (0.0..=1.0).contains(&pixel[3]))
        );
        assert!(
            pressure
                .chunks_exact(4)
                .all(|pixel| (900.0..1100.0).contains(&pixel[0]))
        );
    }

    #[test]
    fn test_season_transition_is_continuous_around_equinox() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let pipeline = WindFieldPipeline::new(&gpu).expect("Rgba16Float dynamics unsupported");
        let terrain = flat_terrain(8);
        let fields: Vec<_> = [0.49, 0.50, 0.51]
            .into_iter()
            .map(|season| {
                pipeline.generate(&gpu, &terrain, 8, 42, 0.0, 0.4, season, 1.0, 15.0, 1.0, 1.0)
            })
            .collect();
        let mean_delta = |a: &WindField, b: &WindField| {
            a.pressure
                .iter()
                .flatten()
                .zip(b.pressure.iter().flatten())
                .map(|(a, b)| (a - b).abs())
                .sum::<f32>()
                / (6 * 8 * 8) as f32
        };
        assert!(mean_delta(&fields[0], &fields[1]) < 2.0);
        assert!(mean_delta(&fields[1], &fields[2]) < 2.0);
    }

    #[test]
    fn heavy_air_slows_the_wind_and_breaks_it_into_narrower_belts() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let pipeline = WindFieldPipeline::new(&gpu).expect("Rgba16Float dynamics unsupported");
        let resolution = 48;
        let terrain = flat_terrain(resolution);
        // Mean speed, and the eastward wind averaged over 5-degree belts of a
        // planet without tilt or land.
        let circulation = |rotation: f32, pressure_bar: f32| {
            let field = pipeline.generate(
                &gpu,
                &terrain,
                resolution,
                42,
                1.0,
                0.0,
                0.5,
                rotation,
                15.0,
                pressure_bar,
                1.0,
            );
            let mut speed = 0.0;
            let mut belts = vec![(0.0_f32, 0_u32); 36];
            for (texel, wind) in field.wind.chunks_exact(3).enumerate() {
                let face = texel as u32 / (resolution * resolution);
                let within = texel as u32 % (resolution * resolution);
                let last = (resolution - 1) as f32;
                let pos = crate::cube_sphere::cube_to_sphere(
                    face,
                    (within % resolution) as f32 / last,
                    (within / resolution) as f32 / last,
                );
                speed += wind.iter().map(|v| v * v).sum::<f32>().sqrt();
                let zonal = pos[0].hypot(pos[2]).max(1.0e-4);
                let belt = ((pos[1].asin().to_degrees() + 90.0) / 5.0).min(35.0) as usize;
                belts[belt].0 += (wind[0] * pos[2] - wind[2] * pos[0]) / zonal;
                belts[belt].1 += 1;
            }
            let belts: Vec<f32> = belts
                .iter()
                .map(|(sum, count)| sum / (*count).max(1) as f32)
                .collect();
            let reversals = belts.windows(2).filter(|w| w[0] * w[1] < 0.0).count();
            // Belts around the equator that blow westward: the trades.
            let trades = belts[18..].iter().take_while(|&&wind| wind < 0.0).count()
                + belts[..18]
                    .iter()
                    .rev()
                    .take_while(|&&wind| wind < 0.0)
                    .count();
            (speed / (field.wind.len() / 3) as f32, reversals, trades)
        };
        let (thin, earth, heavy) = (
            circulation(1.0, 0.25),
            circulation(1.0, 1.0),
            circulation(1.0, 10.0),
        );
        assert!(
            thin.0 > earth.0 && earth.0 > 1.2 * heavy.0,
            "speeds {thin:?} {earth:?} {heavy:?}"
        );
        assert!(
            thin.2 > earth.2 && earth.2 > heavy.2,
            "trades {thin:?} {earth:?} {heavy:?}"
        );
        assert!(
            heavy.1 > earth.1,
            "wind reversals pole to pole {earth:?} {heavy:?}"
        );
        // Venus turns too slowly for its weight to break the cells.
        let (slow, venus) = (circulation(0.004, 1.0), circulation(0.004, 92.0));
        assert_eq!(slow.1, venus.1, "{slow:?} {venus:?}");
        assert_eq!(slow.2, venus.2, "{slow:?} {venus:?}");
    }

    /// Mean sea-level pressure in 5-degree belts of latitude, from the south to
    /// the north pole.
    fn pressure_belts(
        gpu: &GpuContext,
        ocean_level: f32,
        season: f32,
        rotation: f32,
        pressure_bar: f32,
    ) -> Vec<f32> {
        let pipeline = WindFieldPipeline::new(gpu).expect("Rgba16Float dynamics unsupported");
        let resolution = 48;
        let tilt = 23.4_f32.to_radians();
        let field = pipeline.generate(
            gpu,
            &flat_terrain(resolution),
            resolution,
            42,
            ocean_level,
            tilt,
            season,
            rotation,
            15.0,
            pressure_bar,
            1.0,
        );
        let mut belts = vec![(0.0_f32, 0_u32); 36];
        for (face, heights) in field.pressure.iter().enumerate() {
            for (texel, pressure) in heights.iter().enumerate() {
                let last = (resolution - 1) as f32;
                let pos = crate::cube_sphere::cube_to_sphere(
                    face as u32,
                    (texel as u32 % resolution) as f32 / last,
                    (texel as u32 / resolution) as f32 / last,
                );
                let latitude = (pos[1] * tilt.cos() + pos[2] * tilt.sin())
                    .clamp(-1.0, 1.0)
                    .asin()
                    .to_degrees();
                let belt = &mut belts[((latitude + 90.0) / 5.0).min(35.0) as usize];
                belt.0 += pressure;
                belt.1 += 1;
            }
        }
        belts
            .iter()
            .map(|(sum, count)| sum / (*count).max(1) as f32)
            .collect()
    }

    #[test]
    fn pressure_gpu_balances_the_wind_belts_and_the_seasons_of_the_land() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let range = |belts: &[f32]| {
            let low = belts.iter().copied().fold(f32::INFINITY, f32::min);
            let high = belts.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            high - low
        };
        let earth = pressure_belts(&gpu, 1.0, 0.5, 1.0, 1.0);
        // Lows at the equator and near 60 degrees, highs near 30 and at the poles.
        for side in [
            earth[18..].to_vec(),
            earth[..18].iter().rev().copied().collect(),
        ] {
            let (equator, subtropics, subpolar, pole) =
                (side[0], side[4..8].to_vec(), side[9..14].to_vec(), side[17]);
            let high = subtropics.iter().copied().fold(f32::NEG_INFINITY, f32::max);
            let low = subpolar.iter().copied().fold(f32::INFINITY, f32::min);
            assert!(high > equator + 2.0, "{earth:?}");
            assert!(high > low + 8.0 && pole > low + 8.0, "{earth:?}");
        }
        assert!((8.0..25.0).contains(&range(&earth)), "{earth:?}");

        // Continents: lows in summer, highs in winter.
        let sea = pressure_belts(&gpu, 1.0, 1.0, 1.0, 1.0);
        let land = pressure_belts(&gpu, -1.0, 1.0, 1.0, 1.0);
        for belt in 27..30 {
            assert!(land[belt] < sea[belt] - 4.0, "{land:?} {sea:?}");
            assert!(land[35 - belt] > sea[35 - belt] + 4.0, "{land:?} {sea:?}");
        }

        // Without spin nothing holds a belt of pressure in place.
        let venus = pressure_belts(&gpu, 1.0, 0.5, 0.004, 92.0);
        assert!(range(&venus) < 4.0, "{venus:?}");
        let fast = pressure_belts(&gpu, 1.0, 0.5, 4.0, 1.0);
        assert!(range(&fast) < 50.0, "{fast:?}");
    }

    #[test]
    fn test_tectonic_terrain_generates() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let pipeline = TerrainComputePipeline::new(&gpu);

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

        let terrain = pipeline.generate(
            &gpu, &plates, 64, 42, 1.0, 1.2, 8, 0.5, 2.0, 1.0, 0.10, 1.0, 1.0, 9.81, 0.85, 0.2, 1.0,
        );

        assert_eq!(terrain.faces.len(), 6);
        for (i, face) in terrain.faces.iter().enumerate() {
            assert_eq!(face.len(), 64 * 64, "face {i} wrong size");
            assert!(face.iter().all(|v| !v.is_nan()), "face {i} has NaN");
        }
    }

    #[test]
    fn test_tectonic_terrain_has_height_variation() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let pipeline = TerrainComputePipeline::new(&gpu);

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

        let terrain = pipeline.generate(
            &gpu, &plates, 64, 42, 1.0, 1.2, 8, 0.5, 2.0, 1.0, 0.10, 1.0, 1.0, 9.81, 0.85, 0.2, 1.0,
        );

        let all_heights: Vec<f32> = terrain
            .faces
            .iter()
            .flat_map(|f| f.iter().copied())
            .collect();
        let min_h = all_heights.iter().cloned().fold(f32::INFINITY, f32::min);
        let max_h = all_heights
            .iter()
            .cloned()
            .fold(f32::NEG_INFINITY, f32::max);

        // Continuous model should produce a meaningful height range
        assert!(
            max_h - min_h > 0.3,
            "Height range should be > 0.3, got {:.3} (min={:.3}, max={:.3})",
            max_h - min_h,
            min_h,
            max_h
        );
    }

    #[test]
    fn test_tectonic_terrain_has_mountains() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let pipeline = TerrainComputePipeline::new(&gpu);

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

        let terrain = pipeline.generate(
            &gpu, &plates, 64, 42, 1.0, 1.2, 8, 0.5, 2.0, 1.0, 0.10, 1.0, 1.0, 9.81, 0.85, 0.2, 1.0,
        );

        let all_heights: Vec<f32> = terrain
            .faces
            .iter()
            .flat_map(|f| f.iter().copied())
            .collect();
        let max_height = all_heights
            .iter()
            .cloned()
            .fold(f32::NEG_INFINITY, f32::max);

        // Should have elevated peaks from convergent boundary mountains
        assert!(
            max_height > 0.2,
            "Should have peaks > 0.2, max is {}",
            max_height
        );
    }

    #[test]
    fn plate_settings_shape_the_ground_only_on_gpu_terrain_with_plates() {
        // In height units of 5 km, so 5 cm. Some GPUs (RTX 4090) round the last
        // digit differently when a setting that has no effect changes.
        const ROUNDING: f32 = 1.0e-5;
        let gpu = GpuContext::new().expect("GPU init failed");
        let pipeline = TerrainComputePipeline::new(&gpu);
        let ground = |file: &crate::planet_file::PlanetFile| {
            let derived = crate::scene::derived(file);
            let plates = generate_plates(&crate::scene::plate_params(file, &derived));
            let terrain = crate::scene::terrain_params(file, &derived);
            pipeline
                .generate_params(&gpu, &plates, 32, &terrain)
                .faces
                .concat()
        };
        for (preset, shapes) in [("EARTH", true), ("MARS", false), ("EARLY MARS", false)] {
            let file = crate::presets::preset_file(preset);
            let controls = crate::scene::plate_controls(&crate::scene::derived(&file), 0.0);
            assert_eq!((controls.plates, controls.relief), (shapes, shapes));
            let before = ground(&file);
            let mut changes = vec![file; 7];
            changes[0].num_continents = 10;
            changes[1].continental_scale = 3.0;
            changes[2].continent_size_variety = 1.0;
            changes[3].warp_strength = 2.0;
            changes[4].mountain_scale = 2.5;
            changes[5].detail_scale = 2.5;
            changes[6].age_override = Some(0.9);
            for (index, changed) in changes.iter().enumerate() {
                let largest = ground(changed)
                    .iter()
                    .zip(&before)
                    .map(|(after, before)| (after - before).abs())
                    .fold(0.0, f32::max);
                assert_eq!(
                    largest > ROUNDING,
                    shapes,
                    "{preset}, change {index}: heights move by up to {largest}"
                );
            }
        }
    }

    #[test]
    fn stagnant_lid_terrain_records_impacts_tiles_match_and_earth_is_unchanged() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let pipeline = TerrainComputePipeline::new(&gpu);
        let setup = |name: &str| {
            let file = crate::presets::preset_file(name);
            let derived = crate::scene::derived(&file);
            let plates = generate_plates(&crate::scene::plate_params(&file, &derived));
            (crate::scene::terrain_params(&file, &derived), plates)
        };

        // Earth's derived rocky terms are all zero: plate terrain only.
        let (earth, plates) = setup("EARTH");
        let with_rocky = pipeline.generate_params(&gpu, &plates, 48, &earth);
        let plain = pipeline.generate_params(
            &gpu,
            &plates,
            48,
            &TerrainGenerationParams {
                gullies: 0.0,
                rocky: RockyTerrainParams::default(),
                ..earth
            },
        );
        assert_eq!(
            bytemuck::cast_slice::<f32, u8>(&with_rocky.faces.concat()),
            bytemuck::cast_slice::<f32, u8>(&plain.faces.concat()),
        );

        let (moon, plates) = setup("MOON");
        assert_eq!(moon.rocky.stagnant_lid, 1.0);
        let resolution = 64;
        let whole = pipeline.generate_params(&gpu, &plates, resolution, &moon);
        let heights: Vec<f32> = whole.faces.concat();
        assert!(heights.iter().all(|h| h.is_finite()));
        let (low, high) = heights
            .iter()
            .fold((f32::MAX, f32::MIN), |(a, b), h| (a.min(*h), b.max(*h)));
        // Basins several km deep below rims a few km high (units are 5 km).
        assert!(low < -0.8 && high > 0.4, "relief {low}..{high}");

        let buffer = pipeline.create_plates_buffer(&gpu, &plates);
        let half = resolution / 2;
        let count = crate::tectonic_history::plate_count(&plates) as u32;
        let cancel = std::sync::atomic::AtomicBool::new(false);
        for face in [0, 2, 5] {
            for (ox, oy) in [(0, 0), (half, 0), (0, half), (half, half)] {
                let tile = pollster::block_on(pipeline.dispatch_tile(
                    &gpu,
                    &buffer,
                    &TerrainGenParams::for_tile(&moon, face, half, count, ox, oy, resolution),
                    &cancel,
                ))
                .unwrap();
                for y in 0..half {
                    for x in 0..half {
                        let expected =
                            whole.faces[face as usize][((oy + y) * resolution + ox + x) as usize];
                        assert_eq!(tile[(y * half + x) as usize], expected);
                    }
                }
            }
        }
    }

    #[test]
    fn plate_history_keeps_zero_time_identical_and_reshapes_old_planets() {
        let gpu = GpuContext::new().expect("GPU init failed");
        let pipeline = TerrainComputePipeline::new(&gpu);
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
        let generate = |records: &[PlateGpu]| {
            pipeline
                .generate(
                    &gpu, records, 64, 42, 1.0, 1.2, 8, 0.5, 2.0, 1.0, 0.10, 1.0, 1.0, 9.81, 0.85,
                    0.2, 1.0,
                )
                .faces
                .concat()
        };
        let land = |heights: &[f32]| {
            heights.iter().filter(|h| **h > 0.0).count() as f32 / heights.len() as f32
        };
        let present = generate(&plates);
        let zero = generate(&crate::tectonic_history::plate_records(&plates, 42, 0.0));
        assert_eq!(
            bytemuck::cast_slice::<f32, u8>(&present),
            bytemuck::cast_slice::<f32, u8>(&zero),
            "0 Myr must not change the terrain"
        );

        let old = generate(&crate::tectonic_history::plate_records(&plates, 42, 1500.0));
        assert!(old.iter().all(|h| h.is_finite()));
        let changed = present
            .iter()
            .zip(&old)
            .filter(|(a, b)| (*a - *b).abs() > 1e-3)
            .count();
        assert!(
            changed > present.len() / 4,
            "1500 Myr should move the continents: {changed}/{} texels changed",
            present.len()
        );
        assert!(
            (land(&old) - land(&present)).abs() < 0.15,
            "land fraction {:.3} -> {:.3}",
            land(&present),
            land(&old)
        );
    }

    #[test]
    fn terrain_profiles_have_continuous_contours_and_preserve_underlying_relief() {
        let gpu = GpuContext::new().unwrap();
        // Also compile the alternate JFA path with the shared profiles.
        let _multi_pass = MultiPassTerrainPipeline::new(&gpu);
        let source = format!(
            "{}\n{}",
            include_str!("shaders/terrain_profiles.wgsl"),
            r#"
@group(0) @binding(0) var<storage, read_write> result: array<vec4<f32>>;
@compute @workgroup_size(64)
fn main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (id.x >= 257u) { return; }
    let x = f32(id.x) / 128.0 - 1.0;
    let distance = f32(id.x) / 128.0;
    result[id.x] = vec4<f32>(continental_elevation(x),
        hotspot_elevation(-0.5, distance, 1.0, 0.4),
        hotspot_elevation(0.2, distance, 1.0, 0.4),
        hotspot_elevation(-0.49, distance, 1.0, 0.4));
}"#
        );
        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("terrain profile continuity oracle"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
        let pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("terrain profile oracle"),
                layout: None,
                module: &shader,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });
        let bytes = 257 * 16;
        let output = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain profile output"),
            size: bytes,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let readback = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("terrain profile readback"),
            size: bytes,
            usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: output.as_entire_binding(),
            }],
        });
        let mut encoder = gpu.device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&pipeline);
            pass.set_bind_group(0, &bind, &[]);
            pass.dispatch_workgroups(5, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&output, 0, &readback, 0, bytes);
        gpu.queue.submit(Some(encoder.finish()));
        readback.slice(..).map_async(wgpu::MapMode::Read, |_| {});
        gpu.device
            .poll(wgpu::PollType::Wait {
                submission_index: None,
                timeout: None,
            })
            .unwrap();
        let mapped = readback.slice(..).get_mapped_range();
        let values: &[[f32; 4]] = bytemuck::cast_slice(&mapped);
        for (i, v) in values.iter().enumerate() {
            assert!(v.iter().all(|x| x.is_finite()));
            assert!(
                (v[0] + values[256 - i][0]).abs() < 1e-5,
                "odd continental curve"
            );
            assert!((v[3] - v[1] - 0.01).abs() < 1e-6, "retain seabed detail");
            assert!(
                (v[2] - v[1] - 0.7).abs() < 1e-6,
                "same uplift on land and sea"
            );
            if i >= 128 {
                assert_eq!(v[1], -0.5, "no uplift outside footprint");
            }
            if i > 0 {
                let slope = (v[0] - values[i - 1][0]) * 128.0;
                assert!(
                    (0.0..3.0).contains(&slope),
                    "bounded monotone slope: {slope}"
                );
            }
        }
        assert_eq!(values[128][0], 0.0);
        assert!((values[256][0] - 1.0).abs() < 1e-6);
        assert!((values[0][1] + 0.1).abs() < 1e-6, "peak is relative uplift");
        assert!(
            (values[127][1] - values[128][1]).abs() < 0.0001,
            "no cliff at hotspot perimeter"
        );
        for source in [
            include_str!("shaders/plates.wgsl"),
            include_str!("shaders/terrain_from_plates.wgsl"),
        ] {
            assert!(source.contains("continental_elevation(continental_raw)"));
            assert!(source.contains("height = hotspot_elevation("));
            assert!(!source.contains("height = max(height, volcano_h)"));
        }
    }

    #[test]
    fn wind_steering_preserves_weak_eddies_and_thermal_trough_meanders() {
        let gpu = GpuContext::new().unwrap();
        let source = format!(
            "{}\n{}\n{}\n{}\n{}",
            include_str!("shaders/cube_sphere.wgsl"),
            include_str!("shaders/noise.wgsl"),
            include_str!("shaders/climate.wgsl"),
            include_str!("shaders/wind_field.wgsl"),
            r#"
@compute @workgroup_size(64)
fn circulation_oracle(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    let angle = f32(i) * 6.2831853 / 64.0;
    let pos = vec3<f32>(cos(angle), 0.0, sin(angle));
    dst[i * 4u] = thermal_trough_latitude(pos, 0.0);
    dst[i * 4u + 1u] = thermal_trough_latitude(pos, 1.0);
    let strength = f32(i) / 63.0;
    dst[i * 4u + 2u] = length(bounded_stream_steering(vec3<f32>(strength * 0.001, 0.0, 0.0)));
    dst[i * 4u + 3u] = length(bounded_stream_steering(vec3<f32>(strength * 100.0, 0.0, 0.0)));
}"#
        );
        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("circulation oracle"),
                source: wgpu::ShaderSource::Wgsl(source.into()),
            });
        let pipeline = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: None,
                layout: None,
                module: &shader,
                entry_point: Some("circulation_oracle"),
                compilation_options: Default::default(),
                cache: None,
            });
        let output = gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: None,
            size: 1024,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
            mapped_at_creation: false,
        });
        let wind = WindFieldPipeline::new(&gpu).unwrap();
        let mut equinox = Vec::new();
        for season in [0.5, 1.0, 0.0] {
            let params = WindFieldParams {
                seed: 1042,
                axial_tilt_rad: 23.4_f32.to_radians(),
                season,
                atm_pressure: 1.0,
                ..WindFieldParams::zeroed()
            };
            let uniform = gpu
                .device
                .create_buffer_init(&wgpu::util::BufferInitDescriptor {
                    label: None,
                    contents: bytemuck::bytes_of(&params),
                    usage: wgpu::BufferUsages::UNIFORM,
                });
            let bind = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: uniform.as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 2,
                        resource: output.as_entire_binding(),
                    },
                ],
            });
            let mut encoder = gpu.device.create_command_encoder(&Default::default());
            {
                let mut pass = encoder.begin_compute_pass(&Default::default());
                pass.set_pipeline(&pipeline);
                pass.set_bind_group(0, &bind, &[]);
                pass.dispatch_workgroups(1, 1, 1);
            }
            gpu.queue.submit(Some(encoder.finish()));
            let values = wind.readback_1c(&gpu, &output, 256);
            assert!(values.iter().all(|v| v.is_finite()));
            let rows: Vec<_> = values.chunks_exact(4).collect();
            assert_eq!(rows[0][2], 0.0);
            assert_eq!(rows[0][3], 0.0);
            assert!(
                rows[63][2] < 0.00034,
                "weak eddy must not become unit strength"
            );
            assert!(rows[63][3] < 1.0 && rows[63][3] > 0.99);
            assert!(
                rows.windows(2)
                    .all(|p| p[1][2] > p[0][2] && p[1][3] > p[0][3])
            );
            if season == 0.5 {
                equinox = rows.iter().map(|r| r[0]).collect();
                let lo = equinox.iter().copied().fold(f32::INFINITY, f32::min);
                let hi = equinox.iter().copied().fold(f32::NEG_INFINITY, f32::max);
                assert!(hi - lo > 1.0, "trough must vary with longitude");
                assert!(rows.iter().all(|r| (r[0] - r[1]).abs() < 1e-5));
            } else {
                let sign = if season == 1.0 { 1.0 } else { -1.0 };
                for (i, row) in rows.iter().enumerate() {
                    assert!((row[0] - equinox[i] - sign * 5.0).abs() < 1e-4);
                    assert!((row[1] - row[0] - sign * 15.0).abs() < 1e-4);
                }
            }
        }
    }

    #[test]
    fn generated_wind_is_deterministic_tangent_and_continuous_at_cube_edges() {
        let gpu = GpuContext::new().unwrap();
        let pipeline = WindFieldPipeline::new(&gpu).unwrap();
        let res = 16;
        let terrain = TectonicTerrain {
            faces: std::array::from_fn(|_| vec![-0.2; (res * res) as usize]),
            resolution: res,
        };
        let generate = |seed| {
            pipeline.generate(
                &gpu,
                &terrain,
                res,
                seed,
                0.0,
                23.4_f32.to_radians(),
                0.5,
                1.0,
                15.0,
                1.0,
                1.0,
            )
        };
        let field = generate(1042);
        assert_eq!(field.wind, generate(1042).wind);
        assert_ne!(field.wind, generate(1137).wind);
        let mut seams = std::collections::HashMap::new();
        let mut seam_pairs = 0;
        for face in 0..6 {
            for y in 0..res {
                for x in 0..res {
                    let pos = crate::cube_sphere::cube_to_sphere(
                        face,
                        x as f32 / (res - 1) as f32,
                        y as f32 / (res - 1) as f32,
                    );
                    let index = ((face * res * res + y * res + x) * 3) as usize;
                    let v: [f32; 3] = field.wind[index..index + 3].try_into().unwrap();
                    assert!(v.iter().all(|c| c.is_finite()));
                    let radial: f32 = v.iter().zip(pos).map(|(a, b)| a * b).sum();
                    assert!(radial.abs() < 1e-5, "non-tangent wind: {radial}");
                    assert!(
                        v.iter().map(|c| c * c).sum::<f32>() < 4.0,
                        "unbounded speed"
                    );
                    if x == 0 || y == 0 || x == res - 1 || y == res - 1 {
                        let key = pos.map(|c| (c * 100000.0).round() as i32);
                        if let Some(previous) = seams.insert(key, v) {
                            seam_pairs += 1;
                            // Tolerance must sit above cross-backend f32 noise: shared-edge
                            // points derive their direction through different per-face
                            // projection branches, and driver-dependent rounding leaves a
                            // small position difference that the highest-frequency wind
                            // terms (~x24 snoise) amplify to ~1e-5 (worst measured 1.2e-5 on
                            // macOS GL). A real seam (discontinuous face mapping) is O(0.01)+,
                            // so 1e-4 still catches it with two orders of magnitude to spare.
                            assert!(
                                previous.iter().zip(v).all(|(a, b)| (a - b).abs() < 1e-4),
                                "wind seam at {pos:?}: {previous:?} vs {v:?}"
                            );
                        }
                    }
                }
            }
        }
        assert!(seam_pairs > 100);
    }

    #[test]
    fn realism_rotation_units_and_area_weighting() {
        for (hours, ratio) in [(12.0, 2.0), (24.0, 1.0), (48.0, 0.5)] {
            assert!(
                (earth_relative_rotation_rate(std::f32::consts::TAU / (hours * 3600.0)) - ratio)
                    .abs()
                    < 1e-6
            );
        }
        let mut terrain = TectonicTerrain {
            resolution: 3,
            faces: std::array::from_fn(|_| vec![1.0; 9]),
        };
        assert_eq!(terrain.solid_angle_ocean_coverage(0.0), 0.0);
        assert_eq!(terrain.solid_angle_ocean_coverage(2.0), 1.0);
        for face in &mut terrain.faces {
            face[4] = -1.0;
        }
        assert!(
            terrain.solid_angle_ocean_coverage(0.0) > 1.0 / 9.0,
            "face centers cover more solid angle than corners"
        );
    }

    #[test]
    fn realism_active_tectonics_respects_motion_width_and_zero_activity() {
        let gpu = GpuContext::new().unwrap();
        let compute = TerrainComputePipeline::new(&gpu);
        let plates = generate_plates(&PlateGenParams {
            seed: 42,
            mass_earth: 1.0,
            ocean_fraction: 0.6,
            tectonics_factor: 0.85,
            continental_scale: 1.0,
            num_plates_override: 0,
            num_continents: 4,
            continent_size_variety: 0.35,
        });
        let mut stopped = plates.clone();
        for plate in &mut stopped {
            plate.velocity = [0.0; 3];
        }
        let generate = |plates: &[PlateGpu], width, activity| {
            compute.generate(
                &gpu, plates, 32, 42, 1.2, 1.5, 6, 0.6, 2.1, 1.0, width, 1.0, 1.0, 9.81, activity,
                0.2, 1.0,
            )
        };
        let active = generate(&plates, 0.1, 0.85);
        assert_eq!(active.faces, generate(&plates, 0.1, 0.85).faces);
        assert_ne!(active.faces, generate(&stopped, 0.1, 0.85).faces);
        assert_ne!(active.faces, generate(&plates, 0.25, 0.85).faces);
        assert_eq!(
            generate(&plates, 0.1, 0.0).faces,
            generate(&stopped, 0.25, 0.0).faces
        );
        assert!(active.faces.iter().flatten().all(|v| v.is_finite()));
    }
}
