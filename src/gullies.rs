//! Ridges and gullies finer than the preview's terrain, for exports. The
//! preview adds the same ones to its fine tiles, see `gullies.wgsl`.

use std::sync::atomic::{AtomicBool, Ordering};

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::cube_sphere::cube_to_sphere;
use crate::gpu::{GpuContext, map_read};
use crate::rivers::RiverNetwork;
use crate::terrain_compute::{TectonicTerrain, TerrainGenerationParams};
use crate::terrain_detail::carving_texture;

/// Points along a side of the squares that the GPU works through.
const TILE_POINTS: u32 = 512;

/// `GullyParams` in `gully_tile.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct GullyParams {
    face: u32,
    offset_x: u32,
    offset_y: u32,
    last_point: u32,
    seed: u32,
    gullies: f32,
    sea_level: f32,
    _pad: u32,
}

/// Adds gullies to the finished terrain of an export. Terrain no finer than
/// the preview's stays as it is.
pub async fn add_gullies(
    gpu: &GpuContext,
    terrain: &mut TectonicTerrain,
    params: &TerrainGenerationParams,
    sea_level: f32,
    cancel: &AtomicBool,
) -> Result<(), String> {
    if params.gullies <= 0.0 || terrain.resolution <= RiverNetwork::RELIEF_RESOLUTION {
        return Ok(());
    }
    // Gullies follow the slopes that the preview's terrain can show.
    let coarse = resampled(terrain, RiverNetwork::RELIEF_RESOLUTION);
    let coarse = carving_texture(gpu, &coarse, &coarse, sea_level);
    let pipeline = pipeline(gpu);
    let bytes = u64::from(TILE_POINTS * TILE_POINTS) * 4;
    let buffer = |label, usage| {
        gpu.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(label),
            size: bytes,
            usage,
            mapped_at_creation: false,
        })
    };
    let heights = buffer(
        "gully heights",
        wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC | wgpu::BufferUsages::COPY_DST,
    );
    let staging = buffer(
        "gully staging",
        wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
    );
    let resolution = terrain.resolution;
    let mut square = vec![0.0_f32; (TILE_POINTS * TILE_POINTS) as usize];
    for (face, points) in terrain.faces.iter_mut().enumerate() {
        for offset_y in (0..resolution).step_by(TILE_POINTS as usize) {
            for offset_x in (0..resolution).step_by(TILE_POINTS as usize) {
                if cancel.load(Ordering::Relaxed) {
                    return Err("Cancelled".into());
                }
                let tile = GullyParams {
                    face: face as u32,
                    offset_x,
                    offset_y,
                    last_point: resolution - 1,
                    seed: params.seed,
                    gullies: params.gullies,
                    sea_level,
                    _pad: 0,
                };
                let columns = TILE_POINTS.min(resolution - offset_x) as usize;
                let rows = TILE_POINTS.min(resolution - offset_y);
                let row_of = |row: u32| {
                    let start = ((offset_y + row) * resolution + offset_x) as usize;
                    start..start + columns
                };
                for (row, part) in (0..rows).zip(square.chunks_mut(TILE_POINTS as usize)) {
                    part[..columns].copy_from_slice(&points[row_of(row)]);
                }
                gpu.queue
                    .write_buffer(&heights, 0, bytemuck::cast_slice(&square));
                let mut encoder = gpu.device.create_command_encoder(&Default::default());
                encode(gpu, &mut encoder, &pipeline, &coarse, &heights, &tile);
                encoder.copy_buffer_to_buffer(&heights, 0, &staging, 0, bytes);
                gpu.queue.submit(Some(encoder.finish()));
                map_read(gpu, staging.slice(..), Some(cancel))
                    .await
                    .map_err(|error| format!("gully readback: {error}"))?;
                {
                    let mapped = staging.slice(..).get_mapped_range();
                    let finished: &[f32] = bytemuck::cast_slice(&mapped);
                    for (row, part) in (0..rows).zip(finished.chunks(TILE_POINTS as usize)) {
                        points[row_of(row)].copy_from_slice(&part[..columns]);
                    }
                }
                staging.unmap();
            }
        }
    }
    Ok(())
}

fn resampled(terrain: &TectonicTerrain, resolution: u32) -> TectonicTerrain {
    let place = |index: u32| index as f32 / (resolution - 1) as f32;
    TectonicTerrain {
        faces: std::array::from_fn(|face| {
            (0..resolution * resolution)
                .map(|index| {
                    let (u, v) = (place(index % resolution), place(index / resolution));
                    terrain.height_at(cube_to_sphere(face as u32, u, v))
                })
                .collect()
        }),
        resolution,
    }
}

fn pipeline(gpu: &GpuContext) -> wgpu::ComputePipeline {
    let shader = gpu
        .device
        .create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gully shader"),
            source: wgpu::ShaderSource::Wgsl(
                concat!(
                    include_str!("shaders/cube_sphere.wgsl"),
                    include_str!("shaders/noise.wgsl"),
                    include_str!("shaders/gullies.wgsl"),
                    include_str!("shaders/gully_tile.wgsl"),
                )
                .into(),
            ),
        });
    gpu.device
        .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("gully pipeline"),
            layout: None,
            module: &shader,
            entry_point: Some("main"),
            compilation_options: Default::default(),
            cache: None,
        })
}

fn encode(
    gpu: &GpuContext,
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::ComputePipeline,
    coarse: &wgpu::TextureView,
    heights: &wgpu::Buffer,
    params: &GullyParams,
) {
    let params = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("gully params"),
            contents: bytemuck::bytes_of(params),
            usage: wgpu::BufferUsages::UNIFORM,
        });
    let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("gully bind group"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: heights.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(coarse),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: params.as_entire_binding(),
            },
        ],
    });
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("gully pass"),
        timestamp_writes: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bind_group, &[]);
    pass.dispatch_workgroups(TILE_POINTS / 16, TILE_POINTS / 16, 1);
}

#[cfg(test)]
mod tests {
    use super::*;

    const RESOLUTION: u32 = 1025;

    /// Hills around the middle of the edge between the +X and +Z faces, with
    /// the sea at height 0.
    fn hills() -> TectonicTerrain {
        let place = |index: u32| index as f32 / (RESOLUTION - 1) as f32;
        let faces = std::array::from_fn(|face| {
            (0..RESOLUTION * RESOLUTION)
                .map(|index| {
                    let (u, v) = (place(index % RESOLUTION), place(index / RESOLUTION));
                    let [x, y, z] = cube_to_sphere(face as u32, u, v);
                    0.4 * (x + z) - 0.3 + 0.1 * (20.0 * y).sin()
                })
                .collect()
        });
        TectonicTerrain {
            faces,
            resolution: RESOLUTION,
        }
    }

    fn with_gullies(strength: f32) -> TectonicTerrain {
        let gpu = GpuContext::new().expect("GPU context");
        let file = crate::presets::preset_file("EARTH");
        let params = TerrainGenerationParams {
            gullies: strength,
            ..crate::scene::terrain_params(&file, &crate::scene::derived(&file))
        };
        let mut terrain = hills();
        let cancel = AtomicBool::new(false);
        pollster::block_on(add_gullies(&gpu, &mut terrain, &params, 0.0, &cancel))
            .expect("gullies");
        terrain
    }

    #[test]
    fn gullies_cut_slopes_but_neither_shores_nor_cube_edges() {
        let (before, after) = (hills(), with_gullies(1.0));
        let points = || {
            before
                .faces
                .iter()
                .flatten()
                .zip(after.faces.iter().flatten())
        };
        assert!(points().all(|(old, new)| (*old > 0.0) == (*new > 0.0)));
        assert!(points().all(|(old, new)| *old > 0.0 || old == new));
        let deepest = points().map(|(old, new)| old - new).fold(0.0, f32::max);
        assert!((1.0e-4..0.05).contains(&deepest), "{deepest}");

        // The right edge of +Z is the left edge of +X.
        let last = RESOLUTION as usize - 1;
        for row in 0..=last {
            let start = row * RESOLUTION as usize;
            let (z, x) = (after.faces[4][start + last], after.faces[0][start]);
            assert!((z - x).abs() < 1.0e-5, "row {row}: {z} and {x}");
        }
    }

    #[test]
    fn worlds_without_rivers_get_no_gullies() {
        assert_eq!(with_gullies(0.0).faces, hills().faces);
    }
}
