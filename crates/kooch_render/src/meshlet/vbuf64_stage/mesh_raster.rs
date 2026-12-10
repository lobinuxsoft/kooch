//! The R64 visibility raster as a mesh shader (#2134), beside the instanced draw it replaces when
//! `mesh_shaders` is on.

use crate::meshlet::dispatcher::MeshletCull;

const MESH: &str = include_str!("../../../shaders/meshlet_vbuf64_mesh.wgsl");

pub(super) struct Vbuf64Mesh {
    pipeline: wgpu::RenderPipeline,
    /// `visible_meshlets` and the cull's grid, at group 2.
    visible_bgl: wgpu::BindGroupLayout,
}

/// `layouts`: the instanced pipeline's camera, meshlet, instances, target and density layouts, in
/// group order with group 2 left out. `None` without mesh shaders.
pub(super) fn vbuf64_mesh(
    device: &wgpu::Device,
    source: &str,
    layouts: [&wgpu::BindGroupLayout; 5],
    depth_format: wgpu::TextureFormat,
    cache: Option<&wgpu::PipelineCache>,
) -> Option<Vbuf64Mesh> {
    if !crate::meshlet::mesh_ready(device) {
        return None;
    }
    let module = crate::meshlet::mesh_module(device, "meshlet_vbuf64_mesh", source, MESH);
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
    let visible_bgl = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("meshlet_vbuf64_mesh_visible_bgl"),
        entries: &[storage(0), storage(1)],
    });
    let [camera, meshlets, instances, target, density] = layouts;
    let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("meshlet_vbuf64_mesh_layout"),
        bind_group_layouts: &[
            Some(camera),
            Some(meshlets),
            Some(&visible_bgl),
            Some(instances),
            Some(target),
            Some(density),
        ],
        immediate_size: 0,
    });
    let pipeline = device.create_mesh_pipeline(&wgpu::MeshPipelineDescriptor {
        label: Some("meshlet_vbuf64_mesh"),
        layout: Some(&layout),
        task: None,
        mesh: wgpu::MeshState {
            module: &module,
            entry_point: Some("ms_vbuf64_scene"),
            compilation_options: crate::meshlet::mesh_options(&[]),
        },
        fragment: Some(wgpu::FragmentState {
            module: &module,
            entry_point: Some("fs_vbuf64_mesh"),
            // The instanced pipeline's dummy target: see `Vbuf64Rasterizer::new`.
            targets: &[Some(wgpu::ColorTargetState {
                format: super::DUMMY_COLOR_FORMAT,
                blend: None,
                write_mask: wgpu::ColorWrites::empty(),
            })],
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            cull_mode: Some(wgpu::Face::Back),
            ..Default::default()
        },
        depth_stencil: Some(wgpu::DepthStencilState {
            format: depth_format,
            depth_write_enabled: Some(true),
            depth_compare: Some(wgpu::CompareFunction::Greater),
            stencil: wgpu::StencilState::default(),
            bias: wgpu::DepthBiasState::default(),
        }),
        multisample: wgpu::MultisampleState::default(),
        multiview: None,
        cache,
    });
    Some(Vbuf64Mesh {
        pipeline,
        visible_bgl,
    })
}

impl Vbuf64Mesh {
    /// Binds the mesh pipeline and its group 2, and draws the cull's grid. `false`, drawing
    /// nothing, when this cull has no grid.
    pub(super) fn draw(
        &self,
        device: &wgpu::Device,
        kept: &kooch_core::gpu::KeptGroups,
        pass: &mut wgpu::RenderPass<'_>,
        cull: &MeshletCull,
    ) -> bool {
        let Some(grid) = cull.mesh_args() else {
            return false;
        };
        let visible = kept.get(
            device,
            &wgpu::BindGroupDescriptor {
                label: Some("meshlet_vbuf64_mesh_visible_bg"),
                layout: &self.visible_bgl,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 0,
                        resource: cull.visible_meshlets_buffer().as_entire_binding(),
                    },
                    wgpu::BindGroupEntry {
                        binding: 1,
                        resource: grid.as_entire_binding(),
                    },
                ],
            },
        );
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(2, &visible, &[]);
        pass.draw_mesh_tasks_indirect(grid, 0);
        true
    }
}
