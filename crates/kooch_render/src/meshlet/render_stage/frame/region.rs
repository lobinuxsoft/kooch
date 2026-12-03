//! The producer region (#2076): its rows lead the instance buffer and its meshes the pool, and
//! only the GPU writes them. The stage reserves them, keeps them across a grown buffer, and tells
//! the producer when it has to write them again.

use kooch_core::resource::Resources;

use crate::material::MaterialPipeline;
use crate::meshlet::scene::MeshInstance;
use crate::meshlet::{GpuMeshes, GpuRegion};

use super::super::MeshletRenderStage;

/// What the stage last handed the producer.
#[derive(Default)]
pub(crate) struct RegionMirror {
    generation: u32,
    templates: Vec<MeshInstance>,
    /// Spheres the producer's rows left or took since the casters last read them.
    pub(crate) moved: Vec<[f32; 4]>,
    /// The producer's GPU moved list.
    pub(crate) list: Option<wgpu::Buffer>,
}

impl RegionMirror {
    /// The region took a new size: what the producer wrote in its rows and descriptors is gone.
    pub(crate) fn resized(&mut self) {
        self.generation = self.generation.wrapping_add(1);
    }
}

impl MeshletRenderStage {
    /// Reserves the region's rows, grows the instance buffer around them, and publishes where the
    /// producer writes. After the pool sync, so the buffers are this frame's.
    pub(super) fn publish_region(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        resources: &Resources,
        meshes: &mut GpuMeshes,
    ) {
        self.region.moved.extend(meshes.take_moved());
        self.region.list = meshes.moved_list().cloned();
        if let Some(pool) = &mut self.gpu_pool {
            pool.set_terrain(meshes.payload().cloned());
        }
        let returned = meshes.take_returned();
        let Some(size) = self.pipeline.region() else {
            self.slots.reserve(0, self.pipeline.empty_mesh());
            meshes.publish_region(None);
            return;
        };
        let empty = self.pipeline.empty_mesh();
        // A new producer asking the old size kept the old one's rows: it drew them over its meshes.
        if returned {
            self.slots.reserve(0, empty);
        }
        let held = self.slots.reserved().0.len();
        let restarted = self.slots.reserve(size.rows, empty);
        if restarted {
            // The opaque rows started over: every kept one is placed again this frame.
            self.kept = Default::default();
        }
        let required = size.rows + self.slots.rows().len() as u32;
        if self
            .scene
            .ensure_capacity_keeping(device, Some((queue, size.rows)), required.max(1))
        {
            self.slots.resend();
        }
        if restarted {
            // The buffer still holds the last region's rows or another scene's, which the producer
            // overwrites only for the draws it takes: the rest drew stale meshes for good. A grown
            // region keeps its producer's rows: wiping them blanked the terrain for a frame.
            let grown = held > 0 && held < size.rows as usize;
            let from = if grown { held } else { 0 };
            let (rows, previous) = self.slots.reserved();
            self.scene
                .upload_rows(queue, rows, previous, &[from..size.rows as usize]);
            if !grown {
                self.region.resized();
            }
        }
        self.instance_capacity = self.scene.capacity();
        let materials = resources.get::<MaterialPipeline>();
        let templates: Vec<MeshInstance> = meshes
            .region_ask()
            .map(|ask| {
                ask.renderers
                    .iter()
                    .map(|renderer| self.pipeline.template(renderer, materials))
                    .collect()
            })
            .unwrap_or_default();
        if bytemuck::cast_slice::<_, u8>(&templates)
            != bytemuck::cast_slice::<_, u8>(&self.region.templates)
        {
            self.region.templates = templates;
            self.region.resized();
        }
        let Some(pool) = &self.gpu_pool else {
            meshes.publish_region(None);
            return;
        };
        meshes.publish_region(Some(GpuRegion {
            size,
            generation: self.region.generation,
            templates: self.region.templates.clone(),
            instances: self.scene.instance_buffer().clone(),
            previous: self.scene.previous_transform_buffer().clone(),
            descriptors: pool.mesh_descriptors.clone(),
            bounds: pool.mesh_bounds.clone(),
        }));
    }
}
