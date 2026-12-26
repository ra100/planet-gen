//! Sharp terrain where the camera looks. The height cubemap covers the whole
//! planet at one resolution; zoomed in, this cache adds tiles as fine as the
//! screen's pixels, only for the part in view. They come from the same terrain
//! shader, plus the valleys and erosion that shaped the coarse planet.
//!
//! A level divides each cube face into `tiles` × `tiles` tiles. A tile holds
//! 256 × 256 points and shares its edge points with its neighbours.

use std::collections::{BTreeSet, HashMap};
use std::time::Duration;

use bytemuck::{Pod, Zeroable};
use wgpu::util::DeviceExt;

use crate::camera::Camera;
use crate::gpu::{GpuContext, SubmittedWork};
use crate::plates::PlateGpu;
use crate::preview::PreviewUniforms;
use crate::tectonic_history::plate_count;
use crate::terrain_compute::{
    TectonicTerrain, TerrainComputePipeline, TerrainGenParams, TerrainGenerationParams,
};

/// Points along one side of a tile, and the steps between them.
const TILE_POINTS: u32 = 256;
const TILE_STEPS: u32 = TILE_POINTS - 1;
/// Tiles per face side of the coarsest and the finest level.
const MIN_TILES: u32 = 4;
const MAX_TILES: u32 = 64;
/// Slots of the atlas, which takes 64 MB. `preview_cubemap.wgsl` derives the
/// columns from the texture's width.
const ATLAS_COLUMNS: u32 = 16;
const ATLAS_ROWS: u32 = 32;
const SLOTS: usize = (ATLAS_COLUMNS * ATLAS_ROWS) as usize;
/// Longest batch of tiles that does not disturb a frame, and the most tiles
/// in one. A batch that takes more than twice as long is halved.
const BATCH_TIME: Duration = Duration::from_millis(20);
const MAX_BATCH: usize = 16;
/// Points along each side of the viewport that are looked up to find the
/// tiles in view.
const VIEW_SAMPLES: u32 = 256;

/// Where the camera looks, as the preview shader reads it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct DetailView {
    rotation: [[f32; 4]; 4],
    camera: Camera,
    /// Pixels along one side of the viewport.
    size: u32,
}

impl DetailView {
    pub fn new(uniforms: &PreviewUniforms, size: u32) -> Self {
        Self {
            rotation: uniforms.rotation,
            camera: Camera {
                distance: uniforms.camera_distance,
                zoom: uniforms.zoom,
                pan: [uniforms.pan_x, uniforms.pan_y],
            },
            size,
        }
    }

    /// The level whose points lie no further apart than the pixels in the
    /// middle of the planet, or `None` if the coarse terrain is fine enough.
    fn tiles_per_side(&self, coarse_resolution: u32) -> Option<u32> {
        // The planet's radius in pixels: a face spans two radii at its centre.
        // Near ground is magnified for a camera close to it.
        let points = 0.85 * self.size as f32 * self.camera.zoom / self.nearest_scale();
        if points <= coarse_resolution as f32 {
            return None;
        }
        let mut tiles = MIN_TILES;
        while tiles < MAX_TILES && (tiles * TILE_STEPS) as f32 <= points {
            tiles *= 2;
        }
        (tiles * TILE_STEPS > coarse_resolution).then_some(tiles)
    }

    /// Points of the ground across the viewport, as `Camera::ground_at` gives them.
    fn ground(&self) -> impl Iterator<Item = ([f32; 3], f32)> + '_ {
        let place = |sample: u32| sample as f32 / (VIEW_SAMPLES - 1) as f32;
        (0..VIEW_SAMPLES).flat_map(move |row| {
            (0..VIEW_SAMPLES)
                .filter_map(move |column| self.camera.ground_at([place(column), place(row)]))
        })
    }

    /// Size of the picture's unit on the nearest ground in view, in planet
    /// radii; 1 for a far camera.
    fn nearest_scale(&self) -> f32 {
        if self.camera.distance <= 0.0 {
            return 1.0;
        }
        self.ground()
            .map(|(_, scale)| scale)
            .reduce(f32::min)
            .unwrap_or(1.0)
    }

    /// Tiles of a level that the viewport shows.
    fn visible_tiles(&self, tiles: u32) -> BTreeSet<Tile> {
        let mut visible = BTreeSet::new();
        for ([x, y, z], _) in self.ground() {
            let [right, up, toward, _] = &self.rotation;
            let direction = [0, 1, 2].map(|axis| right[axis] * x + up[axis] * y + toward[axis] * z);
            visible.insert(Tile::containing(direction, tiles));
        }
        visible
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
struct Tile {
    /// Tiles per face side of its level.
    tiles: u32,
    face: u32,
    x: u32,
    y: u32,
}

impl Tile {
    /// The tile of a level below `direction`, in the cubemap convention of
    /// `cube_sphere.wgsl`.
    fn containing([x, y, z]: [f32; 3], tiles: u32) -> Self {
        let (ax, ay, az) = (x.abs(), y.abs(), z.abs());
        let (face, s, t) = if ax >= ay && ax >= az {
            if x >= 0.0 {
                (0, -z / ax, -y / ax)
            } else {
                (1, z / ax, -y / ax)
            }
        } else if ay >= az {
            if y >= 0.0 {
                (2, x / ay, z / ay)
            } else {
                (3, x / ay, -z / ay)
            }
        } else if z >= 0.0 {
            (4, x / az, -y / az)
        } else {
            (5, -x / az, -y / az)
        };
        let index = |along: f32| (((along + 1.0) * 0.5 * tiles as f32) as u32).min(tiles - 1);
        Self {
            tiles,
            face,
            x: index(s),
            y: index(t),
        }
    }

    /// Place in the shader's page table, after the level itself.
    fn page(self) -> usize {
        ((self.face * self.tiles + self.y) * self.tiles + self.x) as usize
    }
}

/// `TileParams` in `terrain_detail.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, Pod, Zeroable)]
struct TileParams {
    face: u32,
    offset_x: u32,
    offset_y: u32,
    last_point: u32,
    seed: u32,
    gullies: f32,
    sea_level: f32,
    _pad: u32,
}

/// Which tile each atlas slot holds.
#[derive(Default)]
struct Slots {
    slot_of: HashMap<Tile, usize>,
    /// Tile and time of last use, by slot.
    used: Vec<(Tile, u64)>,
    clock: u64,
}

impl Slots {
    /// Marks `wanted` as in use and returns those without a slot.
    fn missing(&mut self, wanted: &BTreeSet<Tile>) -> Vec<Tile> {
        self.clock += 1;
        let mut missing = Vec::new();
        for tile in wanted {
            match self.slot_of.get(tile) {
                Some(&slot) => self.used[slot].1 = self.clock,
                None => missing.push(*tile),
            }
        }
        missing
    }

    /// Gives `tile` a slot, taking the longest unused one when all are full.
    fn insert(&mut self, tile: Tile) -> usize {
        let entry = (tile, self.clock);
        let slot = if self.used.len() < SLOTS {
            self.used.push(entry);
            self.used.len() - 1
        } else {
            let oldest = (0..SLOTS)
                .min_by_key(|&slot| self.used[slot].1)
                .expect("the atlas has slots");
            self.slot_of.remove(&self.used[oldest].0);
            self.used[oldest] = entry;
            oldest
        };
        self.slot_of.insert(tile, slot);
        slot
    }

    /// The shader's page table for a level (0 = none): the level, then per
    /// tile its slot plus one, or 0.
    fn pages(&self, tiles: u32) -> Vec<u32> {
        let mut pages = vec![0; 1 + (6 * tiles * tiles) as usize];
        pages[0] = tiles;
        for (tile, &slot) in &self.slot_of {
            if tile.tiles == tiles {
                pages[1 + tile.page()] = slot as u32 + 1;
            }
        }
        pages
    }
}

/// The terrain that tiles refine.
struct Source {
    params: TerrainGenerationParams,
    plates: wgpu::Buffer,
    num_plates: u32,
    coarse_resolution: u32,
    sea_level: f32,
    /// What rivers and erosion changed, once they are done.
    carving: Option<wgpu::TextureView>,
}

struct Atlas {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    pages: wgpu::Buffer,
    /// Heights of the tile being made, before and after finishing.
    heights: wgpu::Buffer,
    packed: wgpu::Buffer,
}

impl Atlas {
    fn new(gpu: &GpuContext) -> Self {
        let texture = gpu.device.create_texture(&wgpu::TextureDescriptor {
            label: Some("terrain detail atlas"),
            size: wgpu::Extent3d {
                width: ATLAS_COLUMNS * TILE_POINTS,
                height: ATLAS_ROWS * TILE_POINTS,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::R16Float,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let buffer = |label, words: u32, usage| {
            gpu.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: u64::from(words) * 4,
                usage: usage | wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            })
        };
        let tile_points = TILE_POINTS * TILE_POINTS;
        Self {
            view: texture.create_view(&Default::default()),
            texture,
            // Zeroed: no level is shown yet.
            pages: buffer(
                "terrain detail pages",
                1 + 6 * MAX_TILES * MAX_TILES,
                wgpu::BufferUsages::COPY_DST,
            ),
            heights: buffer(
                "terrain detail heights",
                tile_points,
                wgpu::BufferUsages::empty(),
            ),
            packed: buffer(
                "terrain detail packed heights",
                tile_points / 2,
                wgpu::BufferUsages::COPY_SRC,
            ),
        }
    }
}

/// The tile cache of the preview.
pub struct TerrainDetail {
    terrain: TerrainComputePipeline,
    finish: wgpu::ComputePipeline,
    source: Option<Source>,
    /// Allocated when the user first zooms in.
    atlas: Option<Atlas>,
    slots: Slots,
    view: Option<DetailView>,
    /// Tiles the current view needs; empty when the coarse terrain suffices.
    wanted: BTreeSet<Tile>,
    /// Level in the shader's page table, 0 for none.
    shown: u32,
    in_flight: Option<SubmittedWork>,
    batch: usize,
    busy: bool,
}

impl TerrainDetail {
    pub fn new(gpu: &GpuContext, terrain: TerrainComputePipeline) -> Self {
        let shader = gpu
            .device
            .create_shader_module(wgpu::ShaderModuleDescriptor {
                label: Some("terrain detail shader"),
                source: wgpu::ShaderSource::Wgsl(
                    concat!(
                        include_str!("shaders/cube_sphere.wgsl"),
                        include_str!("shaders/noise.wgsl"),
                        include_str!("shaders/gullies.wgsl"),
                        include_str!("shaders/terrain_detail.wgsl"),
                    )
                    .into(),
                ),
            });
        let finish = gpu
            .device
            .create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: Some("terrain detail pipeline"),
                layout: None,
                module: &shader,
                entry_point: Some("main"),
                compilation_options: Default::default(),
                cache: None,
            });
        Self {
            terrain,
            finish,
            source: None,
            atlas: None,
            slots: Slots::default(),
            view: None,
            wanted: BTreeSet::new(),
            shown: 0,
            in_flight: None,
            batch: 1,
            busy: false,
        }
    }

    /// Forgets the tiles of the last planet. New ones follow once
    /// [`Self::set_carving`] says that the terrain has its final shape.
    pub fn set_terrain(
        &mut self,
        gpu: &GpuContext,
        plates: &[PlateGpu],
        params: TerrainGenerationParams,
        coarse_resolution: u32,
        sea_level: f32,
    ) {
        self.forget_tiles(gpu);
        self.source = Some(Source {
            params,
            plates: self.terrain.create_plates_buffer(gpu, plates),
            num_plates: plate_count(plates) as u32,
            coarse_resolution,
            sea_level,
            carving: None,
        });
    }

    /// Takes over what rivers and erosion did to the coarse terrain: `raw` is
    /// the terrain before them, `None` when nothing shaped it.
    pub fn set_carving(
        &mut self,
        gpu: &GpuContext,
        raw: Option<&TectonicTerrain>,
        shaped: &TectonicTerrain,
    ) {
        let Some(source) = &mut self.source else {
            return;
        };
        source.carving = Some(match raw {
            Some(raw) => carving_texture(gpu, raw, shaped, source.sea_level),
            None => carving_texture(gpu, shaped, shaped, source.sea_level),
        });
    }

    /// Frees the atlas; the next [`Self::update`] fills a new one.
    pub fn release(&mut self, gpu: &GpuContext) {
        self.forget_tiles(gpu);
        self.atlas = None;
    }

    fn forget_tiles(&mut self, gpu: &GpuContext) {
        self.slots = Slots::default();
        self.view = None;
        self.wanted.clear();
        self.busy = false;
        self.show(gpu, 0);
    }

    /// The atlas and page table for the preview shader.
    pub fn bindings(&self) -> Option<(&wgpu::TextureView, &wgpu::Buffer)> {
        self.atlas.as_ref().map(|atlas| (&atlas.view, &atlas.pages))
    }

    /// True while tiles are on their way.
    pub fn is_busy(&self) -> bool {
        self.busy || self.in_flight.is_some()
    }

    /// Notices a finished batch and adapts the size of the next one.
    pub fn poll(&mut self) {
        let Some(elapsed) = self.in_flight.as_ref().and_then(SubmittedWork::elapsed) else {
            return;
        };
        self.in_flight = None;
        if elapsed <= BATCH_TIME {
            self.batch = (self.batch * 2).min(MAX_BATCH);
        } else if elapsed > 2 * BATCH_TIME {
            self.batch = (self.batch / 2).max(1);
        }
    }

    /// Submits the next batch of tiles for `view`. True when the preview has
    /// something new to show.
    ///
    /// That is once all its tiles are there, so that the view sharpens as a
    /// whole instead of in squares, and a slow GPU draws it only once. Until
    /// then the last level stays.
    pub fn update(&mut self, gpu: &GpuContext, view: DetailView) -> bool {
        self.poll();
        let Some(source) = &self.source else {
            return false;
        };
        if source.carving.is_none() || self.in_flight.is_some() {
            return false;
        }
        if self.view != Some(view) {
            self.view = Some(view);
            self.wanted = wanted_tiles(&view, source.coarse_resolution);
        } else if !self.busy {
            return false;
        }

        let Some(level) = self.wanted.first().map(|tile| tile.tiles) else {
            self.busy = false;
            let was_shown = self.shown != 0;
            self.show(gpu, 0);
            return was_shown;
        };
        self.atlas.get_or_insert_with(|| Atlas::new(gpu));
        let mut missing = self.slots.missing(&self.wanted);
        let rest = missing.split_off(missing.len().min(self.batch));
        self.busy = !rest.is_empty();
        let added = !missing.is_empty();
        let slots: Vec<usize> = missing
            .iter()
            .map(|&tile| self.slots.insert(tile))
            .collect();
        let ready = !self.busy && self.shown != level;
        if ready {
            self.show(gpu, level);
        } else if added {
            // Also drops tiles whose slots were taken.
            self.show(gpu, self.shown);
        }
        if added {
            self.submit(gpu, &missing, &slots);
        }
        !self.busy && (ready || added)
    }

    /// Writes the page table of `level`, ahead of the work submitted next.
    fn show(&mut self, gpu: &GpuContext, level: u32) {
        self.shown = level;
        if let Some(atlas) = &self.atlas {
            let pages = self.slots.pages(level);
            gpu.queue
                .write_buffer(&atlas.pages, 0, bytemuck::cast_slice(&pages));
        }
    }

    fn submit(&mut self, gpu: &GpuContext, tiles: &[Tile], slots: &[usize]) {
        let (Some(source), Some(atlas)) = (&self.source, &self.atlas) else {
            return;
        };
        let Some(carving) = &source.carving else {
            return;
        };
        let mut encoder = gpu
            .device
            .create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("terrain detail encoder"),
            });
        for (tile, &slot) in tiles.iter().zip(slots) {
            let last_point = tile.tiles * TILE_STEPS;
            let params = TileParams {
                face: tile.face,
                offset_x: tile.x * TILE_STEPS,
                offset_y: tile.y * TILE_STEPS,
                last_point,
                seed: source.params.seed,
                gullies: source.params.gullies,
                sea_level: source.sea_level,
                _pad: 0,
            };
            self.terrain.encode_tile(
                gpu,
                &mut encoder,
                &source.plates,
                &TerrainGenParams::for_tile(
                    &source.params,
                    tile.face,
                    TILE_POINTS,
                    source.num_plates,
                    params.offset_x,
                    params.offset_y,
                    last_point + 1,
                ),
                &atlas.heights,
            );
            encode_finish(gpu, &mut encoder, &self.finish, atlas, carving, &params);
            let slot = slot as u32;
            encoder.copy_buffer_to_texture(
                wgpu::TexelCopyBufferInfo {
                    buffer: &atlas.packed,
                    layout: wgpu::TexelCopyBufferLayout {
                        offset: 0,
                        bytes_per_row: Some(TILE_POINTS * 2),
                        rows_per_image: Some(TILE_POINTS),
                    },
                },
                wgpu::TexelCopyTextureInfo {
                    texture: &atlas.texture,
                    mip_level: 0,
                    origin: wgpu::Origin3d {
                        x: slot % ATLAS_COLUMNS * TILE_POINTS,
                        y: slot / ATLAS_COLUMNS * TILE_POINTS,
                        z: 0,
                    },
                    aspect: wgpu::TextureAspect::All,
                },
                wgpu::Extent3d {
                    width: TILE_POINTS,
                    height: TILE_POINTS,
                    depth_or_array_layers: 1,
                },
            );
        }
        gpu.queue.submit(Some(encoder.finish()));
        self.in_flight = Some(SubmittedWork::new(&gpu.queue));
    }
}

/// Tiles for `view`, from a coarser level if the atlas cannot hold them.
fn wanted_tiles(view: &DetailView, coarse_resolution: u32) -> BTreeSet<Tile> {
    let Some(mut tiles) = view.tiles_per_side(coarse_resolution) else {
        return BTreeSet::new();
    };
    loop {
        let visible = view.visible_tiles(tiles);
        if visible.len() <= SLOTS {
            return visible;
        }
        tiles /= 2;
        if tiles * TILE_STEPS <= coarse_resolution {
            return BTreeSet::new();
        }
    }
}

fn encode_finish(
    gpu: &GpuContext,
    encoder: &mut wgpu::CommandEncoder,
    pipeline: &wgpu::ComputePipeline,
    atlas: &Atlas,
    carving: &wgpu::TextureView,
    params: &TileParams,
) {
    let params = gpu
        .device
        .create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("terrain detail params"),
            contents: bytemuck::bytes_of(params),
            usage: wgpu::BufferUsages::UNIFORM,
        });
    let bind_group = gpu.device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("terrain detail bind group"),
        layout: &pipeline.get_bind_group_layout(0),
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: atlas.heights.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: wgpu::BindingResource::TextureView(carving),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: params.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: atlas.packed.as_entire_binding(),
            },
        ],
    });
    let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
        label: Some("terrain detail pass"),
        timestamp_writes: None,
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, &bind_group, &[]);
    pass.dispatch_workgroups(TILE_POINTS / 2 / 8, TILE_POINTS / 16, 1);
}

/// Least height of land in the carving texture. River valleys end a hair above
/// the sea, which 16-bit floats would round to below it.
const LEAST_LAND: f32 = 0.004;

/// The height of the ground, kept on its side of the shore.
fn land_or_sea(height: f32, sea_level: f32) -> f32 {
    if height > sea_level {
        height.max(sea_level + LEAST_LAND)
    } else {
        height
    }
}

/// `shaped` minus `raw` and `shaped` itself, one layer per face.
pub(crate) fn carving_texture(
    gpu: &GpuContext,
    raw: &TectonicTerrain,
    shaped: &TectonicTerrain,
    sea_level: f32,
) -> wgpu::TextureView {
    let texels: Vec<[u16; 2]> = shaped
        .faces
        .iter()
        .flatten()
        .zip(raw.faces.iter().flatten())
        .map(|(shaped, raw)| {
            let ground = land_or_sea(*shaped, sea_level);
            [shaped - raw, ground].map(|height| half::f16::from_f32(height).to_bits())
        })
        .collect();
    gpu.device
        .create_texture_with_data(
            &gpu.queue,
            &wgpu::TextureDescriptor {
                label: Some("terrain carving"),
                size: wgpu::Extent3d {
                    width: shaped.resolution,
                    height: shaped.resolution,
                    depth_or_array_layers: 6,
                },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Rg16Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            },
            wgpu::util::TextureDataOrder::LayerMajor,
            bytemuck::cast_slice(&texels),
        )
        .create_view(&wgpu::TextureViewDescriptor {
            dimension: Some(wgpu::TextureViewDimension::D2Array),
            ..Default::default()
        })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn low_valleys_stay_above_the_sea_in_16_bits() {
        for step in 0..2000 {
            let sea_level = -1.0 + step as f32 * 0.001;
            let stored = |height: f32| half::f16::from_f32(height).to_f32();
            // Fine relief and gullies may each halve the height of a valley.
            let valley = stored(land_or_sea(sea_level + 1.0e-6, sea_level));
            let lowest = sea_level + 0.25 * (valley - sea_level);
            assert!(stored(lowest) > sea_level, "sea level {sea_level}");
        }
    }

    fn view(zoom: f32, pan: [f32; 2]) -> DetailView {
        DetailView {
            rotation: [
                [1.0, 0.0, 0.0, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [0.0, 0.0, 1.0, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            camera: Camera {
                distance: 0.0,
                zoom,
                pan,
            },
            size: 800,
        }
    }

    #[test]
    fn levels_follow_the_zoom_and_end_at_the_coarse_terrain() {
        assert_eq!(view(1.0, [0.0; 2]).tiles_per_side(768), None);
        assert_eq!(view(1.3, [0.0; 2]).tiles_per_side(768), Some(4));
        assert_eq!(view(8.0, [0.0; 2]).tiles_per_side(768), Some(32));
        assert_eq!(view(20.0, [0.0; 2]).tiles_per_side(768), Some(64));
        assert_eq!(view(1.3, [0.0; 2]).tiles_per_side(2048), None);
    }

    #[test]
    fn a_closeup_needs_few_tiles_around_the_point_it_shows() {
        let tiles = view(8.0, [0.0; 2]).visible_tiles(32);
        assert!(tiles.len() < 60, "{} tiles", tiles.len());
        // The camera looks at +Z, the middle of face 4.
        assert!(tiles.iter().all(|tile| tile.face == 4));
        for (x, y) in [(15, 15), (16, 16)] {
            assert!(tiles.contains(&Tile {
                tiles: 32,
                face: 4,
                x,
                y
            }));
        }
        assert!(view(8.0, [40.0, 0.0]).visible_tiles(32).is_empty());
    }

    #[test]
    fn the_atlas_holds_every_view_it_is_asked_for() {
        for size in [400, 800, 1600, 4096] {
            for zoom in [1.0, 1.4, 2.0, 3.3, 7.0, 20.0] {
                let view = DetailView {
                    size,
                    ..view(zoom, [0.0; 2])
                };
                assert!(wanted_tiles(&view, 768).len() <= SLOTS);
            }
        }
    }

    #[test]
    fn full_slots_go_to_new_tiles_from_the_longest_unused_ones() {
        let tile = |index: u32| Tile {
            tiles: 64,
            face: index / 4096,
            x: index % 64,
            y: index / 64 % 64,
        };
        let mut slots = Slots::default();
        let first: BTreeSet<Tile> = (0..SLOTS as u32).map(tile).collect();
        for tile in slots.missing(&first) {
            slots.insert(tile);
        }
        // All but tile 7 are used again, so its slot is the one to go.
        let kept: BTreeSet<Tile> = first.iter().copied().filter(|t| *t != tile(7)).collect();
        assert!(slots.missing(&kept).is_empty());
        let slot = slots.slot_of[&tile(7)];
        assert_eq!(slots.insert(tile(9000)), slot);
        let pages = slots.pages(64);
        assert_eq!(pages[0], 64);
        assert_eq!(pages[1 + tile(7).page()], 0);
        assert_eq!(pages[1 + tile(9000).page()], slot as u32 + 1);
    }

    /// Heights along the viewport's middle row in the height view.
    fn middle_row(pixels: &[u8], size: usize) -> Vec<f32> {
        let start = size / 2 * size * 4;
        pixels[start..start + size * 4]
            .chunks(4)
            .map(|pixel| f32::from(pixel[0]))
            .collect()
    }

    fn roughness(row: &[f32]) -> f32 {
        row.windows(3)
            .map(|h| (h[0] - 2.0 * h[1] + h[2]).abs())
            .sum()
    }

    #[test]
    fn preview_gpu_tiles_sharpen_a_closeup_across_a_cube_edge_and_keep_its_shape() {
        const SIZE: u32 = 256;
        let gpu = GpuContext::new().expect("GPU context");
        let file = crate::presets::preset_file("MOON");
        let derived = crate::scene::derived(&file);
        let plates = crate::tectonic_history::planet_records(
            &crate::scene::plate_params(&file, &derived),
            file.mantle_flow,
            file.geologic_time_myr,
        );
        let params = crate::scene::terrain_params(&file, &derived);
        let compute = TerrainComputePipeline::new(&gpu);
        let raw = compute.generate_params(&gpu, &plates, 128, &params);
        // Something raised the whole planet: the tiles must rise with it.
        let mut shaped = raw.clone();
        shaped.faces.iter_mut().flatten().for_each(|h| *h += 0.25);

        let mut renderer = crate::preview::PreviewRenderer::new(&gpu);
        let cubemap = renderer.upload_terrain(&gpu, &shaped);
        let half = std::f32::consts::FRAC_1_SQRT_2;
        let uniforms = PreviewUniforms {
            // Looks at the edge between the +X and +Z faces.
            rotation: [
                [half, 0.0, -half, 0.0],
                [0.0, 1.0, 0.0, 0.0],
                [half, 0.0, half, 0.0],
                [0.0, 0.0, 0.0, 1.0],
            ],
            zoom: 8.0,
            pan_x: 0.0,
            pan_y: 0.0,
            view_mode: 1,
            ..crate::scene::preview_uniforms(&file, &derived, None)
        };
        let draw = |renderer: &crate::preview::PreviewRenderer| {
            let pixels = renderer.render(&gpu, &uniforms, &cubemap, None, None, SIZE);
            middle_row(&pixels, SIZE as usize)
        };
        let coarse = draw(&renderer);

        let mut detail = TerrainDetail::new(&gpu, compute);
        detail.set_terrain(&gpu, &plates, params, 128, 0.0);
        let view = DetailView::new(&uniforms, SIZE);
        assert!(!detail.update(&gpu, view), "the terrain is not final yet");
        detail.set_carving(&gpu, Some(&raw), &shaped);
        let mut updated = false;
        loop {
            updated |= detail.update(&gpu, view);
            if !detail.is_busy() {
                break;
            }
            gpu.device
                .poll(wgpu::PollType::Wait {
                    submission_index: None,
                    timeout: None,
                })
                .expect("wait for tiles");
        }
        assert!(updated);
        renderer.set_detail(detail.bindings());
        let fine = draw(&renderer);

        assert!(
            roughness(&fine) > 1.5 * roughness(&coarse),
            "roughness {} -> {}",
            roughness(&coarse),
            roughness(&fine)
        );
        let mean = |row: &[f32]| row.iter().sum::<f32>() / row.len() as f32;
        assert!(
            (mean(&fine) - mean(&coarse)).abs() < 4.0,
            "mean {} -> {}",
            mean(&coarse),
            mean(&fine)
        );
        // No step where the faces meet, in the middle of the row.
        let middle = SIZE as usize / 2;
        let step = (fine[middle] - fine[middle - 1]).abs();
        let largest = fine
            .windows(2)
            .map(|h| (h[1] - h[0]).abs())
            .fold(0.0, f32::max);
        assert!(step <= largest * 0.9 + 1.0, "step {step} of {largest}");

        renderer.set_detail(None);
        assert_eq!(draw(&renderer), coarse);
    }
}
