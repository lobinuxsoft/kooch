//! The transparent passes' mesh-shader variants (#2134): the same fragments, fed by `ms_forward`.
//! A mesh dispatch has no first instance, so each run's first slot and length go in the immediates.

use kooch_core::gpu::count::CountedRender as _;
use std::ops::Range;

use crate::meshlet::{MESH_ROW, mesh_module, mesh_options, mesh_ready};

const TRANSPARENT_MESH: &str = include_str!("../../../../shaders/transparent_mesh.wgsl");

/// Bytes of immediates: the run's first slot, then its length.
const RUN_BYTES: u32 = 8;

/// Whether the transparent passes can rasterise with mesh shaders on `device`.
pub(super) fn forward_mesh_ready(device: &wgpu::Device) -> bool {
    mesh_ready(device)
        && device.features().contains(wgpu::Features::IMMEDIATES)
        && device.limits().max_immediate_size >= RUN_BYTES
}

/// `groups` with room for the run in the immediates.
pub(super) fn mesh_layout(
    device: &wgpu::Device,
    label: &str,
    groups: &[Option<&wgpu::BindGroupLayout>],
) -> wgpu::PipelineLayout {
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some(label),
        bind_group_layouts: groups,
        immediate_size: RUN_BYTES,
    })
}

/// The fragment body a mesh pipeline wraps. Entry points cannot be called, so each frame splits its
/// fragment into a body that both entries run.
#[derive(Clone, Copy)]
pub(super) enum Fragment {
    Insert,
    Tail,
    Forward,
}

impl Fragment {
    fn entry(self) -> &'static str {
        match self {
            Self::Insert => {
                "@fragment\nfn fs_mesh(@builtin(position) position: vec4<f32>, \
                 @location(0) @interpolate(flat) slot: u32, primitive: ForwardMeshPrimitive) {\n    \
                 insert_body(ForwardOut(position, slot, primitive.triangle));\n}\n"
            }
            Self::Tail => {
                "@fragment\nfn fs_mesh(@builtin(position) position: vec4<f32>, \
                 @location(0) @interpolate(flat) slot: u32, primitive: ForwardMeshPrimitive) \
                 -> TailOut {\n    \
                 return tail_body(ForwardOut(position, slot, primitive.triangle));\n}\n"
            }
            Self::Forward => {
                "@fragment\nfn fs_mesh(@builtin(position) position: vec4<f32>, \
                 @location(0) @interpolate(flat) slot: u32, primitive: ForwardMeshPrimitive) \
                 -> @location(0) vec4<f32> {\n    \
                 return forward_body(ForwardOut(position, slot, primitive.triangle));\n}\n"
            }
        }
    }
}

/// What differs between the transparent mesh pipelines; the rest is the instanced one's.
pub(super) struct MeshPipeline<'a> {
    pub label: &'a str,
    pub source: &'a str,
    pub fragment: Fragment,
    pub targets: &'a [Option<wgpu::ColorTargetState>],
    pub primitive: wgpu::PrimitiveState,
    pub depth_stencil: wgpu::DepthStencilState,
}

pub(super) fn mesh_pipeline(
    device: &wgpu::Device,
    layout: &wgpu::PipelineLayout,
    desc: MeshPipeline<'_>,
) -> wgpu::RenderPipeline {
    let tail = format!("{TRANSPARENT_MESH}\n{}", desc.fragment.entry());
    let module = mesh_module(device, desc.label, desc.source, &tail);
    device.create_mesh_pipeline(&wgpu::MeshPipelineDescriptor {
        label: Some(desc.label),
        layout: Some(layout),
        task: None,
        mesh: wgpu::MeshState {
            module: &module,
            entry_point: Some("ms_forward"),
            compilation_options: mesh_options(&[]),
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_mesh"),
            targets: desc.targets,
            compilation_options: Default::default(),
        }),
        primitive: desc.primitive,
        depth_stencil: Some(desc.depth_stencil),
        multisample: wgpu::MultisampleState::default(),
        multiview: None,
        cache: None,
    })
}

/// The grid for `count` entries, in rows of [`MESH_ROW`]; the shader stops the last row at `count`.
pub(super) fn grid(count: u32) -> [u32; 4] {
    [count.min(MESH_ROW), count.div_ceil(MESH_ROW), 1, 0]
}

/// Hands `range` to the mesh pipeline bound on `pass`.
pub(super) fn set_run(pass: &mut wgpu::RenderPass<'_>, range: &Range<u32>) {
    let run = [range.start, range.end - range.start];
    pass.set_immediates(0, bytemuck::cast_slice(&run));
}

/// Draws `range` of the forward list with the mesh pipeline bound on `pass`.
pub(super) fn draw_run(pass: &mut wgpu::RenderPass<'_>, range: &Range<u32>) {
    if range.is_empty() {
        return;
    }
    set_run(pass, range);
    let [x, y, z, _] = grid(range.end - range.start);
    pass.draw_tasks_counted(x, y, z);
}
