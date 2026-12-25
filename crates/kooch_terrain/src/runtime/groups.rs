//! Bind groups (#2076), made again only when a buffer they bind was replaced: the runtime's own on
//! growth, the payload's when it grows, the region's when the renderer moves them, the atlas when
//! it grows.

use kooch_render::meshlet::{GpuRegion, TerrainPayload};

use super::buffers::Buffers;
use super::layout::{SLICE_COUNT, SLICE_GEN, SLICE_PAINT, SLICE_STRIDE, SLICE_TILE, SLICE_WRITE};
use super::passes::{Pass, group};
use super::run::Source;
use crate::{BlockAtlas, StampBuffer};

/// What a frame binds, borrowed.
pub(crate) struct Bound<'a> {
    pub buffers: &'a Buffers,
    pub region: &'a GpuRegion,
    pub payload: &'a TerrainPayload,
    /// The free page and slot stacks, sized with the payload.
    pub free: &'a [wgpu::Buffer; 2],
    pub templates: &'a wgpu::Buffer,
    pub atlas: &'a BlockAtlas,
    pub stamps: &'a StampBuffer,
    pub table: &'a wgpu::Buffer,
}

impl Bound<'_> {
    /// The handles a bind group can hold; any change makes them all again.
    fn key(&self) -> Vec<wgpu::Buffer> {
        vec![
            self.region.instances.clone(),
            self.region.previous.clone(),
            self.region.descriptors.clone(),
            self.region.bounds.clone(),
            self.payload.vertices.clone(),
            self.payload.indices.clone(),
            self.payload.triangles.clone(),
            self.payload.meshlets.clone(),
            self.payload.tiles.clone(),
            self.free[0].clone(),
            self.free[1].clone(),
            self.templates.clone(),
            self.stamps.buffer().clone(),
            self.stamps.fields().clone(),
        ]
    }

    fn runtime(&self, binding: u32) -> Option<wgpu::BindingResource<'_>> {
        let b = self.buffers;
        let buffer = match binding {
            0 => &b.frame,
            1 => &b.control,
            2 => &b.args,
            3 => &b.nodes,
            4 => &b.draws,
            5 => &b.lists,
            6 => &b.stacks,
            7 => &b.planets,
            8 => &b.levels,
            9 => &b.views,
            10 => &b.eyes,
            11 => &b.boxes,
            12 => &b.count_jobs,
            13 => &b.counts,
            14 => &b.job_meta,
            15 => &b.write_jobs,
            16 => &b.gen_jobs,
            17 => &b.meshes,
            18 => &self.region.descriptors,
            19 => &self.region.bounds,
            20 => &self.region.instances,
            21 => &self.region.previous,
            22 => self.templates,
            23 => &b.moved,
            24 => &b.heap,
            25 => &self.payload.vertices,
            26 => &self.payload.indices,
            27 => &self.payload.triangles,
            28 => &self.payload.meshlets,
            29 => &b.held,
            30 => &b.stats,
            31 => &b.slices,
            32 => &b.census,
            33 => &b.free_ids,
            34 => &self.free[0],
            35 => &self.free[1],
            36 => &b.paint_jobs,
            37 => &b.units,
            _ => return None,
        };
        Some(buffer.as_entire_binding())
    }

    fn slice(&self, at: u64) -> wgpu::BindingResource<'_> {
        wgpu::BindingResource::Buffer(wgpu::BufferBinding {
            buffer: &self.buffers.slices,
            offset: at * SLICE_STRIDE,
            size: wgpu::BufferSize::new(16),
        })
    }

    fn count(&self, binding: u32) -> Option<wgpu::BindingResource<'_>> {
        Some(match binding {
            0 => wgpu::BindingResource::TextureView(self.atlas.view()),
            1 => self.buffers.count_jobs.as_entire_binding(),
            2 => self.buffers.counts.as_entire_binding(),
            crate::dmc::BINDING => self.table.as_entire_binding(),
            10 => self.slice(SLICE_COUNT),
            _ => return None,
        })
    }

    fn write(&self, binding: u32) -> Option<wgpu::BindingResource<'_>> {
        Some(match binding {
            0 => wgpu::BindingResource::TextureView(self.atlas.view()),
            1 => self.buffers.write_jobs.as_entire_binding(),
            2 => self.payload.vertices.as_entire_binding(),
            3 => self.payload.indices.as_entire_binding(),
            4 => self.payload.triangles.as_entire_binding(),
            5 => self.payload.meshlets.as_entire_binding(),
            6 => self.payload.tiles.as_entire_binding(),
            7 => self.buffers.scratch.as_entire_binding(),
            crate::dmc::BINDING => self.table.as_entire_binding(),
            10 => self.slice(SLICE_WRITE),
            11 => self.buffers.job_meta.as_entire_binding(),
            _ => return None,
        })
    }

    /// What the paint passes bind, over the chunk slice `at` names.
    fn paint(&self, binding: u32, at: u64) -> Option<wgpu::BindingResource<'_>> {
        let b = self.buffers;
        let buffer = match binding {
            0 => &b.paint_jobs,
            4 => self.stamps.buffer(),
            5 => self.stamps.fields(),
            6 => return Some(self.slice(at)),
            7 => &b.write_jobs,
            8 => &b.job_meta,
            9 => &self.payload.vertices,
            10 => &self.payload.tiles,
            11 => &b.units,
            _ => return None,
        };
        Some(buffer.as_entire_binding())
    }
}

/// The bind groups of every pass, in the order of the passes.
#[derive(Default)]
pub(crate) struct Groups {
    key: Vec<wgpu::Buffer>,
    version: u64,
    atlas: u32,
    passes: usize,
    pub runtime: Vec<wgpu::BindGroup>,
    pub count: Option<wgpu::BindGroup>,
    pub write: Option<wgpu::BindGroup>,
    /// Per source, as its passes.
    pub generate: Vec<wgpu::BindGroup>,
    pub paint: Vec<[wgpu::BindGroup; 2]>,
}

impl Groups {
    /// Makes them again if anything they bind changed.
    pub fn refresh(
        &mut self,
        device: &wgpu::Device,
        bound: &Bound,
        runtime: &[Pass],
        [count, write]: [&Pass; 2],
        sources: &[Source],
    ) -> Result<(), String> {
        let key = bound.key();
        let same = self.key == key
            && self.version == bound.buffers.version
            && self.atlas == bound.atlas.capacity()
            && self.passes == sources.len()
            && !self.runtime.is_empty();
        if same {
            return Ok(());
        }
        self.runtime = runtime
            .iter()
            .map(|pass| group(device, pass, |b| bound.runtime(b)))
            .collect::<Result<_, _>>()?;
        self.count = Some(group(device, count, |b| bound.count(b))?);
        self.write = Some(group(device, write, |b| bound.write(b))?);
        self.generate.clear();
        self.paint.clear();
        for (source, k) in sources.iter().zip(0u64..) {
            self.generate.push(source.generate.group(
                device,
                bound.buffers.gen_jobs.as_entire_binding(),
                bound.slice(SLICE_GEN + k),
                bound.atlas,
                bound.stamps,
            ));
            let [vertices, tiles] = &source.paint;
            self.paint.push([
                group(device, vertices, |b| bound.paint(b, SLICE_PAINT + k))?,
                group(device, tiles, |b| bound.paint(b, SLICE_TILE + k))?,
            ]);
        }
        self.key = key;
        self.version = bound.buffers.version;
        self.atlas = bound.atlas.capacity();
        self.passes = sources.len();
        Ok(())
    }
}
