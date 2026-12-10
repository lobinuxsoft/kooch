//! The depth pass as a mesh shader (#2134), built beside the instanced draw it is measured against.

use super::{PAGE_DEPTH_FORMAT, PAGE_FRONT_FACE};

const MESH: &str = include_str!("../../../../shaders/page_mesh.wgsl");

/// Where `cs_draw_args` writes the mesh grid, after the two draws' arguments.
pub(super) const MESH_ARGS: u64 = 32;

pub(super) struct PageMesh {
    /// What `.rendersettings` asked for this frame.
    pub(super) on: bool,
    pub(super) pipeline: wgpu::RenderPipeline,
    /// The same, dropping what a transparent caster's coverage does not reach (#1224).
    pub(super) alpha: wgpu::RenderPipeline,
    /// `draw_args` at group 4, read for the pair count the grid's last row overshoots.
    pub(super) args: wgpu::BindGroup,
}

/// `None` where the device has no mesh shaders, no clip distances (the mesh path clips in hardware
/// only), or limits below one meshlet per workgroup. The instanced draw then runs alone.
pub(super) fn page_mesh(
    device: &wgpu::Device,
    source: &str,
    layouts: [&wgpu::BindGroupLayout; 3],
    draw_args: &wgpu::Buffer,
    unclipped: bool,
) -> Option<PageMesh> {
    if !crate::meshlet::mesh_ready(device)
        || !device.features().contains(wgpu::Features::CLIP_DISTANCES)
        || device.limits().max_bind_groups < 5
    {
        tracing::info!("shadow pages: no mesh-shader path on this device");
        return None;
    }
    // One module for both pipelines: the opaque one never reaches the coverage's bindings.
    let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("page_mesh"),
        source: wgpu::ShaderSource::Wgsl(
            format!(
                "enable wgpu_mesh_shader;\n{source}\n{}\n{MESH}\n{}\n{}",
                crate::meshlet::MESH_WALK,
                crate::shadow::shadow_alpha_shader(3),
                super::alpha::FRAGMENT
            )
            .into(),
        ),
    });
    let args_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("page_mesh_args_bgl"),
        entries: &[super::buffer_entry(0, true, wgpu::ShaderStages::MESH)],
    });
    let args = device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("page_mesh_args"),
        layout: &args_bgl,
        entries: &[super::entry(0, draw_args)],
    });
    let coverage = crate::shadow::ShadowAlpha::bind_group_layout(device);
    let [frame, meshlets, instances] = layouts.map(Some);
    let layout = |label, alpha| {
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &[frame, meshlets, instances, alpha, Some(&args_bgl)],
            immediate_size: 0,
        })
    };
    let opaque = layout("page_mesh_layout", None);
    let alpha = layout("page_mesh_alpha_layout", Some(&coverage));
    let fragment = wgpu::FragmentState {
        module: &module,
        entry_point: Some("fs_page_alpha_clipped"),
        targets: &[],
        compilation_options: Default::default(),
    };
    Some(PageMesh {
        on: false,
        pipeline: pipeline(device, &module, &opaque, None, unclipped),
        alpha: pipeline(device, &module, &alpha, Some(fragment), unclipped),
        args,
    })
}

fn pipeline(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    fragment: Option<wgpu::FragmentState<'_>>,
    unclipped: bool,
) -> wgpu::RenderPipeline {
    device.create_mesh_pipeline(&wgpu::MeshPipelineDescriptor {
        label: Some("page_mesh"),
        layout: Some(layout),
        task: None,
        mesh: wgpu::MeshState {
            module,
            entry_point: Some("ms_page"),
            // Every output slot is written before the rasteriser reads it, and naga's zeroing runs
            // on one lane: wgpu's own advice for mesh shaders.
            compilation_options: wgpu::PipelineCompilationOptions {
                zero_initialize_workgroup_memory: false,
                ..super::alpha::page_options(unclipped)
            },
        },
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: PAGE_FRONT_FACE,
            cull_mode: Some(wgpu::Face::Back),
            unclipped_depth: unclipped,
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: PAGE_DEPTH_FORMAT,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        fragment,
        multiview: None,
        cache: None,
    })
}

impl super::PageRasterizer {
    /// Switches the depth pass to the mesh shader, where one was built.
    pub fn set_mesh(&mut self, on: bool) {
        if let Some(mesh) = self.mesh.as_mut() {
            mesh.on = on;
        }
    }
}
