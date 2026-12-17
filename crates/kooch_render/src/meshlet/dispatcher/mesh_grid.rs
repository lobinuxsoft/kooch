//! The cull's survivors as a mesh-shader grid (#2134). A copy cannot divide, so one lane does.
use kooch_core::gpu::count::CountedCompute as _;

/// What a mesh shader includes to walk a cull's list: [`MESH_ROW`] rows and a lane per vertex.
pub const MESH_WALK: &str = include_str!("../../../shaders/mesh_walk.wgsl");

/// Mirrors `MESH_ROW` in `mesh_walk.wgsl`.
pub const MESH_ROW: u32 = 65535;

/// Mirrors `MESH_LANES` in `mesh_walk.wgsl`.
pub const MESH_LANES: u32 = 128;

pub(in crate::meshlet) struct MeshGrid {
    /// `x, y, z` for `draw_mesh_tasks_indirect`, then the count.
    pub(super) args: wgpu::Buffer,
    pipeline: wgpu::ComputePipeline,
    bind: wgpu::BindGroup,
}

/// Whether `device` can run the meshlet mesh shaders at all: the feature, and limits that fit one
/// meshlet per workgroup and a full row of them.
pub fn mesh_ready(device: &wgpu::Device) -> bool {
    let limits = device.limits();
    device
        .features()
        .contains(wgpu::Features::EXPERIMENTAL_MESH_SHADER)
        && limits.max_mesh_output_vertices >= MESH_LANES
        && limits.max_mesh_output_primitives >= MESH_LANES
        && limits.max_mesh_invocations_per_workgroup >= MESH_LANES
        && limits.max_mesh_workgroups_per_dimension >= MESH_ROW
}

/// A meshlet mesh shader's module: the extension, the caller's `head` (which may open with its own
/// `enable`s), [`MESH_WALK`], then the mesh entry in `tail`.
pub fn mesh_module(
    device: &wgpu::Device,
    label: &str,
    head: &str,
    tail: &str,
) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(
            format!("enable wgpu_mesh_shader;\n{head}\n{MESH_WALK}\n{tail}").into(),
        ),
    })
}

/// Every output slot is written before the rasteriser reads it, and naga's workgroup zeroing runs
/// on one lane: wgpu's own advice for mesh shaders.
pub fn mesh_options(
    constants: &'static [(&'static str, f64)],
) -> wgpu::PipelineCompilationOptions<'static> {
    wgpu::PipelineCompilationOptions {
        constants,
        zero_initialize_workgroup_memory: false,
    }
}

/// Group layout for a mesh shader's visible list: `visible_meshlets`, then the cull's grid.
pub fn mesh_visible_layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let storage = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::MESH,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only: true },
            has_dynamic_offset: false,
            min_binding_size: None,
        },
        count: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("mesh_visible_bgl"),
        entries: &[storage(0), storage(1)],
    })
}

/// [`mesh_visible_layout`]'s entries over `cull`, or `None` when it has no grid.
pub fn mesh_visible_entries(cull: &super::MeshletCull) -> Option<[wgpu::BindGroupEntry<'_>; 2]> {
    let grid = cull.mesh_args()?;
    Some([
        wgpu::BindGroupEntry {
            binding: 0,
            resource: cull.visible_meshlets_buffer().as_entire_binding(),
        },
        wgpu::BindGroupEntry {
            binding: 1,
            resource: grid.as_entire_binding(),
        },
    ])
}

impl MeshGrid {
    pub(super) fn new(device: &wgpu::Device, count: &wgpu::Buffer) -> Option<Self> {
        if !mesh_ready(device) {
            return None;
        }
        let args = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("meshlet_mesh_grid"),
            size: 16,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::INDIRECT,
            mapped_at_creation: false,
        });
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("mesh_grid"),
            source: wgpu::ShaderSource::Wgsl(
                include_str!("../../../shaders/mesh_grid.wgsl").into(),
            ),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("mesh_grid"),
            layout: None,
            module: &module,
            entry_point: Some("cs_mesh_grid"),
            compilation_options: Default::default(),
            cache: None,
        });
        let bind = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("mesh_grid"),
            layout: &pipeline.get_bind_group_layout(0),
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: count.as_entire_binding(),
                },
                wgpu::BindGroupEntry {
                    binding: 1,
                    resource: args.as_entire_binding(),
                },
            ],
        });
        Some(Self {
            args,
            pipeline,
            bind,
        })
    }

    pub(super) fn record(&self, encoder: &mut wgpu::CommandEncoder) {
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("mesh_grid"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind, &[]);
        pass.dispatch_counted(1, 1, 1);
    }
}
