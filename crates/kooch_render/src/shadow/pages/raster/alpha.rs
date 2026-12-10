//! The page passes' variants for transparent casters (#1224): the same vertex, and fragments that
//! drop what the baked coverage does not reach or add a pane to the glass atlas.

use super::PAGE_FRONT_FACE;

pub(super) const FRAGMENT: &str = include_str!("../../../../shaders/page_depth_alpha.wgsl");

/// The page vertex stage's options: the shader pancakes the sun's depth itself only where the
/// pipeline cannot clamp it (#2135).
pub(super) fn page_options(unclipped: bool) -> wgpu::PipelineCompilationOptions<'static> {
    const CLAMP: &[(&str, f64)] = &[("PAGE_CLAMP_IN_SHADER", 1.0)];
    wgpu::PipelineCompilationOptions {
        constants: if unclipped { &[] } else { CLAMP },
        ..Default::default()
    }
}

/// The depth pipeline's WGSL with the coverage and the transparent fragments: `source` is that
/// pipeline's, and the coverage's bind group sits after its three.
pub(super) fn alpha_module(device: &wgpu::Device, source: &str) -> wgpu::ShaderModule {
    device.create_shader_module(wgpu::ShaderModuleDescriptor {
        label: Some("page_depth_alpha"),
        source: wgpu::ShaderSource::Wgsl(
            format!(
                "{source}\n{}\n{FRAGMENT}",
                crate::shadow::shadow_alpha_shader(3)
            )
            .into(),
        ),
    })
}

pub(super) fn alpha_layout(
    device: &wgpu::Device,
    layouts: [&wgpu::BindGroupLayout; 3],
) -> wgpu::PipelineLayout {
    let alpha = crate::shadow::ShadowAlpha::bind_group_layout(device);
    device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
        label: Some("page_depth_alpha_layout"),
        bind_group_layouts: &[
            Some(layouts[0]),
            Some(layouts[1]),
            Some(layouts[2]),
            Some(&alpha),
        ],
        immediate_size: 0,
    })
}

/// The transparent casters' draw: the masked cuts' depth, or with `glass` the panes' optical depth
/// over it.
pub(super) fn depth_alpha(
    device: &wgpu::Device,
    module: &wgpu::ShaderModule,
    layout: &wgpu::PipelineLayout,
    (clipped, unclipped): (bool, bool),
    glass: bool,
) -> wgpu::RenderPipeline {
    let fragment = match (glass, clipped) {
        (false, false) => "fs_page_alpha",
        (false, true) => "fs_page_alpha_clipped",
        (true, false) => "fs_page_glass",
        (true, true) => "fs_page_glass_clipped",
    };
    device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
        label: Some(if glass {
            "page_glass"
        } else {
            "page_depth_alpha"
        }),
        layout: Some(layout),
        vertex: wgpu::VertexState {
            module,
            entry_point: Some(if clipped {
                "vs_page_clipped"
            } else {
                "vs_page"
            }),
            buffers: &[],
            compilation_options: page_options(unclipped),
        },
        fragment: Some(wgpu::FragmentState {
            module,
            entry_point: Some(fragment),
            targets: if glass {
                &super::glass::GLASS_TARGET
            } else {
                &[]
            },
            compilation_options: Default::default(),
        }),
        primitive: wgpu::PrimitiveState {
            topology: wgpu::PrimitiveTopology::TriangleList,
            front_face: PAGE_FRONT_FACE,
            cull_mode: Some(wgpu::Face::Back),
            unclipped_depth: unclipped,
            ..Default::default()
        },
        depth_stencil: Some(super::glass::depth_state(!glass)),
        multisample: wgpu::MultisampleState::default(),
        multiview_mask: None,
        cache: None,
    })
}
