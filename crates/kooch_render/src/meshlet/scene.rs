//! Scene-wide GPU-driven meshlet pipeline state.

use bytemuck::{Pod, Zeroable};
use glam::Mat4;

/// Sentinel value for [`MeshInstance::lod_force_level`] meaning "no force — let the normal LOD
/// selector decide". Stored as `i32::MIN` so any sensible level (positive small int) cannot collide
/// with it.
pub const LOD_FORCE_NONE: i32 = i32::MIN;
/// This instance samples shadow maps.
pub const INSTANCE_RECEIVES_SHADOWS: u32 = 1u32 << 0;
/// Drawn by the forward pass, blended and sorted, and by no cull (#452). Such instances sit after
/// every opaque one; see `InstanceSlots::opaque`.
pub const INSTANCE_TRANSPARENT: u32 = 1u32 << 1;

/// Left out of every shadow view: its renderer's `cast_shadows` is off.
pub const INSTANCE_CASTS_NO_SHADOW: u32 = 1u32 << 2;
/// Rasterised by its material's masked bin, so the opaque draw leaves it out (#452). Set per frame
/// by `MaskedRaster::assign`, only once the bin exists.
pub const INSTANCE_MASKED: u32 = 1u32 << 3;
/// A slot no mesh holds (#2014): no layer and a mesh with no meshlets, so nothing draws it.
pub const INSTANCE_EMPTY: u32 = 1u32 << 4;
/// A terrain row: its linear part is its planet's turn, its translation follows whichever block it
/// holds, and the high half of its tint names the planet. A surfel anchors in planet space.
pub const INSTANCE_PLANET: u32 = 1u32 << 5;
/// Its glow is a light of its own (#2208), so a GI ray that hits it must not add it again.
pub const INSTANCE_EMITS_LIGHT: u32 = 1u32 << 6;

/// Per-instance scene record consumed by `cs_cull_scene`.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
pub struct MeshInstance {
    pub transform: [[f32; 4]; 4],
    pub mesh_id: u32,
    pub material_id: u32,
    pub lod_bias: f32,
    pub lod_force_level: i32,
    pub group_base: u32,
    /// Per-instance bits the shading path reads. See `INSTANCE_RECEIVES_SHADOWS`.
    pub flags: u32,
    /// Which layers this instance is in (#1218), from its renderer. A view keeps what its own mask
    /// meets; everything reads it off the instance buffer rather than asking the ECS again.
    pub layers: u32,
    /// What the Instance IDs view colours by: a hash of the instance's [`super::DrawKey`], so a mesh
    /// keeps its colour while the list around it reorders (#2001).
    pub tint: u32,
}

impl MeshInstance {
    pub fn new(transform: Mat4, mesh_id: u32, material_id: u32) -> Self {
        Self {
            transform: transform.to_cols_array_2d(),
            mesh_id,
            material_id,
            lod_bias: 0.0,
            lod_force_level: LOD_FORCE_NONE,
            group_base: 0,
            // Receiving shadows is the default, so a mesh nobody
            // thought about looks the way it always has.
            flags: INSTANCE_RECEIVES_SHADOWS,
            layers: kooch_core::layers::DEFAULT_LAYER,
            tint: 0,
        }
    }

    #[cfg(test)]
    pub fn transform_mat4(&self) -> Mat4 {
        Mat4::from_cols_array_2d(&self.transform)
    }
}

impl Default for MeshInstance {
    fn default() -> Self {
        Self::new(Mat4::IDENTITY, 0, 0)
    }
}

/// Per-frame scene parameters consumed by `cs_cull_scene` — the per-meshlet `CullParams` already
/// carries the camera state; this adds the instance-count + per-mesh meshlet-count needed for the
/// 1D thread → (instance, meshlet) decoding.
#[repr(C)]
#[derive(Copy, Clone, Debug, Default, Pod, Zeroable)]
pub struct SceneCullParams {
    pub instance_count: u32,
    pub meshlets_per_mesh: u32,
    /// LOD groups the scene's rows span, holes included (#2014), not
    /// `instance_count * meshlets_per_mesh`.
    pub group_capacity: u32,
    /// Chunk slots the two-level cull's list holds (#1002).
    pub chunk_capacity: u32,
}

impl SceneCullParams {
    pub fn new(instance_count: u32, meshlets_per_mesh: u32) -> Self {
        Self {
            instance_count,
            meshlets_per_mesh,
            group_capacity: 0,
            chunk_capacity: 0,
        }
    }

    /// The scene's real LOD-group count, for whoever sizes an arena
    /// indexed by group.
    pub fn with_groups(mut self, groups: u32) -> Self {
        self.group_capacity = groups;
        self
    }

    /// The chunk list's capacity, which the two-level cull clamps to.
    pub fn with_chunks(mut self, chunks: u32) -> Self {
        self.chunk_capacity = chunks;
        self
    }
}

/// Owns the scene-wide instance storage buffer + an upload helper.
pub struct MeshletScene {
    instance_buffer: wgpu::Buffer,
    /// Each instance's transform **from the previous frame** (#481), as a flat array the
    /// motion-vector pass indexes with the same `inst_id`.
    previous_transform_buffer: wgpu::Buffer,
    capacity: u32,
    bgl: wgpu::BindGroupLayout,
}

impl MeshletScene {
    /// Allocates an instance buffer sized for `capacity` slots.
    pub fn new(device: &wgpu::Device, capacity: u32) -> Self {
        assert!(capacity > 0, "MeshletScene capacity must be non-zero");
        let instance_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("meshlet_scene_instances"),
            size: capacity as u64 * std::mem::size_of::<MeshInstance>() as u64,
            usage: ROWS_USAGE,
            mapped_at_creation: false,
        });
        let previous_transform_buffer = create_previous_buffer(device, capacity);
        let bgl = Self::bind_group_layout(device);
        Self {
            instance_buffer,
            previous_transform_buffer,
            capacity,
            bgl,
        }
    }

    pub fn capacity(&self) -> u32 {
        self.capacity
    }

    /// Grows the instance buffer to hold at least `required` slots.
    /// Grows the buffers to hold `required` rows; `true` when they were replaced, which leaves
    /// every row to upload again.
    pub fn ensure_capacity(&mut self, device: &wgpu::Device, required: u32) -> bool {
        self.ensure_capacity_keeping(device, None, required)
    }

    /// [`Self::ensure_capacity`], copying the first `keep` rows of both buffers GPU to GPU: a
    /// producer region's rows exist nowhere else (#2076).
    pub fn ensure_capacity_keeping(
        &mut self,
        device: &wgpu::Device,
        keep: Option<(&wgpu::Queue, u32)>,
        required: u32,
    ) -> bool {
        if required <= self.capacity {
            return false;
        }
        let new_capacity = kooch_core::gpu::grown(required, self.capacity);
        let instances = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("meshlet_scene_instances"),
            size: new_capacity as u64 * std::mem::size_of::<MeshInstance>() as u64,
            usage: ROWS_USAGE,
            mapped_at_creation: false,
        });
        let previous = create_previous_buffer(device, new_capacity);
        if let Some((queue, rows)) = keep.filter(|&(_, rows)| rows > 0) {
            let rows = u64::from(rows.min(self.capacity));
            let mut encoder = device.create_command_encoder(&wgpu::CommandEncoderDescriptor {
                label: Some("meshlet_scene_keep"),
            });
            let row = std::mem::size_of::<MeshInstance>() as u64;
            let matrix = std::mem::size_of::<[[f32; 4]; 4]>() as u64;
            encoder.copy_buffer_to_buffer(&self.instance_buffer, 0, &instances, 0, rows * row);
            encoder.copy_buffer_to_buffer(
                &self.previous_transform_buffer,
                0,
                &previous,
                0,
                rows * matrix,
            );
            queue.submit([encoder.finish()]);
        }
        self.instance_buffer = instances;
        self.previous_transform_buffer = previous;
        tracing::debug!(
            target: "kooch_render::meshlet::scene",
            from = self.capacity,
            to = new_capacity,
            required,
            "grew the instance buffer",
        );
        self.capacity = new_capacity;
        true
    }

    /// What the scene's instance mirror holds on the device.
    pub fn device_bytes(&self) -> u64 {
        kooch_core::gpu::buffer_bytes(&[&self.instance_buffer, &self.previous_transform_buffer])
    }

    pub fn previous_transform_buffer(&self) -> &wgpu::Buffer {
        &self.previous_transform_buffer
    }

    pub fn instance_buffer(&self) -> &wgpu::Buffer {
        &self.instance_buffer
    }

    /// Bind group layout for `cs_cull_scene` group(2): instance buffer +
    /// `SceneCullParams` UBO.
    pub fn bind_group_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("meshlet_scene_bgl"),
            entries: &[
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
                wgpu::BindGroupLayoutEntry {
                    binding: 1,
                    visibility: wgpu::ShaderStages::COMPUTE,
                    ty: wgpu::BindingType::Buffer {
                        ty: wgpu::BufferBindingType::Uniform,
                        has_dynamic_offset: false,
                        min_binding_size: std::num::NonZeroU64::new(std::mem::size_of::<
                            SceneCullParams,
                        >()
                            as u64),
                    },
                    count: None,
                },
            ],
        })
    }

    /// Cached layout for the dispatcher's pipeline-layout building.
    pub fn layout(&self) -> &wgpu::BindGroupLayout {
        &self.bgl
    }

    /// Uploads `instances[..]` into the GPU buffer (offset 0). Caller
    /// is responsible for keeping `instances.len() <= capacity`.
    pub fn upload_instances(&self, queue: &wgpu::Queue, instances: &[MeshInstance]) {
        self.upload_instance_data(queue, instances);
    }

    /// Uploads the `runs` of rows that changed, and each one's transform from the previous frame
    /// (#481). The rest already sit on the GPU (#2014).
    pub fn upload_rows(
        &self,
        queue: &wgpu::Queue,
        rows: &[MeshInstance],
        previous: &[[[f32; 4]; 4]],
        runs: &[std::ops::Range<usize>],
    ) {
        debug_assert_eq!(rows.len(), previous.len());
        let row = std::mem::size_of::<MeshInstance>() as u64;
        let matrix = std::mem::size_of::<[[f32; 4]; 4]>() as u64;
        for run in runs {
            let (Some(rows), Some(previous)) = (rows.get(run.clone()), previous.get(run.clone()))
            else {
                continue;
            };
            let at = run.start as u64;
            queue.write_buffer(&self.instance_buffer, at * row, bytemuck::cast_slice(rows));
            queue.write_buffer(
                &self.previous_transform_buffer,
                at * matrix,
                bytemuck::cast_slice(previous),
            );
        }
    }

    fn upload_instance_data(&self, queue: &wgpu::Queue, instances: &[MeshInstance]) {
        assert!(
            instances.len() as u32 <= self.capacity,
            "instance count {} exceeds scene capacity {}",
            instances.len(),
            self.capacity,
        );
        if instances.is_empty() {
            return;
        }
        queue.write_buffer(&self.instance_buffer, 0, bytemuck::cast_slice(instances));
    }
}

#[cfg(test)]
mod tests;

#[cfg(test)]
mod capacity_tests;

/// A producer writes its rows in place and a grown buffer carries them over (#2076).
const ROWS_USAGE: wgpu::BufferUsages = wgpu::BufferUsages::STORAGE
    .union(wgpu::BufferUsages::COPY_DST)
    .union(wgpu::BufferUsages::COPY_SRC);

fn create_previous_buffer(device: &wgpu::Device, capacity: u32) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("meshlet_scene_previous_transforms"),
        size: capacity as u64 * std::mem::size_of::<[[f32; 4]; 4]>() as u64,
        usage: ROWS_USAGE,
        mapped_at_creation: false,
    })
}
