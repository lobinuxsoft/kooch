//! The cascade, spot and point rasters as a mesh shader (#2134), beside the instanced draw.

use crate::meshlet::MeshletCull;
use kooch_core::gpu::count::CountedRender as _;

const MESH: &str = include_str!("../../../shaders/shadow_mesh.wgsl");

pub(super) struct ShadowMesh {
    /// What `.rendersettings` asked for this frame.
    pub(super) on: bool,
    pipeline: wgpu::RenderPipeline,
    /// The same, dropping what a transparent caster's coverage does not reach (#1224).
    alpha: wgpu::RenderPipeline,
    visible_bgl: wgpu::BindGroupLayout,
}

/// `source` is the alpha pipeline's WGSL: the coverage is declared, the opaque pipeline just never
/// reaches it. `layouts`: cascade, meshlets, instances, coverage. `None` without mesh shaders.
pub(super) fn shadow_mesh(
    device: &wgpu::Device,
    source: &str,
    layouts: [&wgpu::BindGroupLayout; 4],
    primitive: wgpu::PrimitiveState,
    depth_stencil: wgpu::DepthStencilState,
) -> Option<ShadowMesh> {
    if !crate::meshlet::mesh_ready(device) {
        return None;
    }
    let module = crate::meshlet::mesh_module(device, "shadow_mesh", source, MESH);
    let visible_bgl = crate::meshlet::mesh_visible_layout(device);
    let [cascade, meshlets, instances, coverage] = layouts.map(Some);
    let build = |label, alpha: bool| {
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(label),
            bind_group_layouts: &[
                cascade,
                meshlets,
                Some(&visible_bgl),
                instances,
                alpha.then_some(coverage).flatten(),
            ],
            immediate_size: 0,
        });
        device.create_mesh_pipeline(&wgpu::MeshPipelineDescriptor {
            label: Some(label),
            layout: Some(&layout),
            task: None,
            mesh: wgpu::MeshState {
                module: &module,
                entry_point: Some("ms_shadow"),
                compilation_options: crate::meshlet::mesh_options(&[]),
            },
            fragment: alpha.then(|| wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_shadow_alpha"),
                targets: &[],
                compilation_options: Default::default(),
            }),
            primitive,
            depth_stencil: Some(depth_stencil.clone()),
            multisample: wgpu::MultisampleState::default(),
            multiview: None,
            cache: None,
        })
    };
    Some(ShadowMesh {
        on: false,
        pipeline: build("shadow_mesh", false),
        alpha: build("shadow_mesh_alpha", true),
        visible_bgl,
    })
}

impl super::ShadowRasterizer {
    /// Switches the casters' draw to the mesh shader, where one was built.
    pub fn set_mesh(&mut self, on: bool) {
        if let Some(mesh) = self.mesh.as_mut() {
            mesh.on = on;
        }
    }

    /// The casters of one layer, after [`Self::bind_pipeline`] and groups 0 to 3: the mesh shader
    /// when it is on and the cull has a grid, the instanced draw otherwise.
    pub(super) fn draw_casters(
        &self,
        device: &wgpu::Device,
        pass: &mut wgpu::RenderPass<'_>,
        cull: &MeshletCull,
    ) {
        let mesh = self.mesh.as_ref().filter(|mesh| mesh.on);
        let grid = cull.mesh_args();
        let entries = crate::meshlet::mesh_visible_entries(cull);
        let (Some(mesh), Some(grid), Some(entries)) = (mesh, grid, entries) else {
            pass.draw_indirect_counted(cull.indirect_args_buffer(), 0);
            return;
        };
        let visible = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("shadow_mesh_visible_bg"),
            layout: &mesh.visible_bgl,
            entries: &entries,
        });
        pass.set_pipeline(if self.alpha.is_some() {
            &mesh.alpha
        } else {
            &mesh.pipeline
        });
        pass.set_bind_group(2, &visible, &[]);
        pass.draw_tasks_indirect_counted(grid, 0);
    }
}
