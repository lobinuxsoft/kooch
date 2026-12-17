//! The infinite ground grid, drawn into the scene rather than over it.

use bytemuck::{Pod, Zeroable};
use glam::{DVec2, Mat4, Vec3};
use kooch_core::gpu::count::CountedRender as _;
use wgpu::util::DeviceExt;

use crate::grid::{GridLevel, STEPS};

/// What the grid shader reads; mirrors `GridUniforms` in `grid.wgsl`. `#[repr(C)]`, each vec3
/// followed by the scalar sharing its slot.
#[repr(C)]
#[derive(Copy, Clone, Debug, Pod, Zeroable)]
struct GridUniforms {
    inverse_view_proj: [[f32; 4]; 4],
    view_proj: [[f32; 4]; 4],
    camera_position: [f32; 3],
    small_step: f32,
    cell_color: [f32; 3],
    steps: f32,
    counting_color: [f32; 3],
    blend: f32,
    axis_x_color: [f32; 3],
    plane_y: f32,
    axis_z_color: [f32; 3],
    fade_distance: f32,
    flags: [f32; 4],
    lattice: [f32; 4],
}

// The whole reason `flags` is a vec4: a uniform's size has to agree
// with the shader's, and WGSL rounds a struct up to 16.
const _: () = assert!(size_of::<GridUniforms>() == 240);

/// How a grid should look and where it lives.
#[derive(Debug, Clone, Copy)]
pub struct GridPlane {
    /// Height of the plane, relative to the world origin like everything drawn.
    pub height: f32,
    /// The world origin's x and z in metres: the lattice and the axes are absolute, and drawn from
    /// a camera the origin follows they would otherwise move with it (#1992).
    pub origin: DVec2,
    /// The value the handles snap to — the finest cell it may draw.
    pub step: f32,
    pub cell: Vec3,
    pub counting: Vec3,
    /// Whether the world axes cross it.
    pub axes: bool,
    /// Whether the cell size follows the camera. Off for a guide, whose
    /// whole job is to show the scale a drag moves in.
    pub scales: bool,
    /// Where the fade is measured from. `None` follows the camera, which is what an endless ground
    /// wants.
    ///
    /// 🔴 A guide gives the point it belongs to. Measured from the camera, a guide fades out at
    /// `step * 100` from the EYE — so pulling back far enough left it short of the pivot it was
    /// drawn for, and it read as the grid sliding away from the thing it was measuring.
    pub centre: Option<Vec3>,
}

/// Draws one horizontal plane of grid, per pixel.
pub struct GridPass {
    pipeline: wgpu::RenderPipeline,
    buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
}

impl GridPass {
    pub fn new(
        device: &wgpu::Device,
        format: wgpu::TextureFormat,
        depth_format: wgpu::TextureFormat,
        cache: Option<&wgpu::PipelineCache>,
    ) -> Self {
        let shader = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("grid_shader"),
            source: wgpu::ShaderSource::Wgsl(crate::GRID_SHADER.into()),
        });

        let buffer = device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
            label: Some("grid_uniforms"),
            contents: bytemuck::bytes_of(&GridUniforms::zeroed()),
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
        });

        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("grid_bgl"),
            entries: &[wgpu::BindGroupLayoutEntry {
                binding: 0,
                // Both stages: the vertex half unprojects the corners,
                // the fragment half needs every colour and step.
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Buffer {
                    ty: wgpu::BufferBindingType::Uniform,
                    has_dynamic_offset: false,
                    // Declared so a layout that drifts from the shader's
                    // fails once, at startup, instead of every draw.
                    min_binding_size: wgpu::BufferSize::new(size_of::<GridUniforms>() as u64),
                },
                count: None,
            }],
        });

        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("grid_bg"),
            layout: &layout,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: buffer.as_entire_binding(),
            }],
        });

        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("grid_pipeline_layout"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });

        let pipeline = device.create_render_pipeline(&wgpu::RenderPipelineDescriptor {
            label: Some("grid_pipeline"),
            layout: Some(&pipeline_layout),
            vertex: wgpu::VertexState {
                module: &shader,
                entry_point: Some("vs_main"),
                buffers: &[],
                compilation_options: Default::default(),
            },
            fragment: Some(wgpu::FragmentState {
                module: &shader,
                entry_point: Some("fs_main"),
                targets: &[Some(wgpu::ColorTargetState {
                    format,
                    blend: Some(wgpu::BlendState::ALPHA_BLENDING),
                    write_mask: wgpu::ColorWrites::ALL,
                })],
                compilation_options: Default::default(),
            }),
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: Some(wgpu::DepthStencilState {
                format: depth_format,
                // 🔴 Depth-tested, unlike the handles: a handle must be grabbable behind a wall, a
                // grid drawn that way is painted on the camera.
                // `Greater` because this engine is reversed-Z.
                depth_write_enabled: Some(false),
                depth_compare: Some(wgpu::CompareFunction::Greater),
                stencil: wgpu::StencilState::default(),
                bias: wgpu::DepthBiasState::default(),
            }),
            multisample: wgpu::MultisampleState::default(),
            multiview_mask: None,
            cache,
        });

        Self {
            pipeline,
            buffer,
            bind_group,
        }
    }

    /// Draws one plane. Call once per grid, into an open pass. `view_proj` is relative to `camera`,
    /// its translation taken out.
    pub fn draw(
        &self,
        queue: &wgpu::Queue,
        pass: &mut wgpu::RenderPass<'_>,
        view_proj: Mat4,
        camera: Vec3,
        plane: GridPlane,
    ) {
        // A scaling grid keeps its cells about one size on screen at
        // every zoom; a fixed one keeps them the size of the step, and
        // fades over a hundred of those rather than a horizon.
        // A guide measures from where it belongs; the ground follows the eye.
        let centre = plane.centre.unwrap_or(camera);
        let (level, fade_distance) = match plane.scales {
            true => {
                let level = GridLevel::at(camera.y - plane.height, plane.step);
                (level, level.large_step() * 100.0)
            }
            false => (GridLevel::fixed(plane.step), plane.step * 100.0),
        };
        queue.write_buffer(
            &self.buffer,
            0,
            bytemuck::bytes_of(&GridUniforms {
                inverse_view_proj: view_proj.inverse().to_cols_array_2d(),
                view_proj: view_proj.to_cols_array_2d(),
                camera_position: camera.to_array(),
                small_step: level.small_step,
                cell_color: plane.cell.to_array(),
                steps: STEPS,
                counting_color: plane.counting.to_array(),
                blend: level.blend,
                axis_x_color: [0.78, 0.24, 0.28],
                plane_y: plane.height,
                axis_z_color: [0.24, 0.42, 0.80],
                fade_distance,
                flags: [
                    match plane.axes {
                        true => 1.0,
                        false => 0.0,
                    },
                    centre.x,
                    centre.z,
                    0.0,
                ],
                lattice: lattice(plane.origin, level.large_step()),
            }),
        );

        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &self.bind_group, &[]);
        pass.draw_counted(0..3, 0..1);
    }
}

/// xy: the origin within one coarse cell, which is all the pattern needs and keeps it in f32 range.
/// zw: where the world axes cross the plane, from the origin.
fn lattice(origin: DVec2, coarse: f32) -> [f32; 4] {
    let within = origin.rem_euclid(DVec2::splat(f64::from(coarse.max(f32::EPSILON))));
    let axes = -origin;
    [
        within.x as f32,
        within.y as f32,
        axes.x as f32,
        axes.y as f32,
    ]
}
