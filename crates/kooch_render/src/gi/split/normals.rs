//! The vertex normal of every pixel, read back out of the visibility buffer: what the probes' tiles
//! and the light every pixel gathers lean on.

use kooch_core::gpu::count::CountedCompute as _;

use super::SplitPool;
use super::pass::SplitView;
use crate::gi::scene::buffer;
use crate::meshlet::SURFACE_RECONSTRUCT_SHADER;

const BODY: &str = concat!(
    include_str!("../../../shaders/octahedral.wgsl"),
    include_str!("../../../shaders/gi_split_normals.wgsl"),
);
/// Octahedral, 16 bits an axis.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Uint;

/// Where the pixel comes from: the frame's visibility buffer and what its ids point at.
pub struct SplitGeometry<'a> {
    pub vbuf: &'a wgpu::TextureView,
    pub visible: &'a wgpu::Buffer,
    /// The meshlet pool's group, of `meshlet_bind_group_layout`.
    pub pool: &'a wgpu::BindGroup,
}

/// Mirrors `NormalFrame` in `gi_split_normals.wgsl`.
#[repr(C)]
#[derive(Clone, Copy, bytemuck::Pod, bytemuck::Zeroable)]
pub(super) struct NormalFrame {
    view_proj: [[f32; 4]; 4],
    eye: [f32; 4],
    size: [u32; 2],
    pad: [u32; 2],
}

pub(super) fn target(device: &wgpu::Device, size: (u32, u32)) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("gi_split_normals"),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

pub(super) struct Normals {
    frame: wgpu::BindGroupLayout,
    scene: wgpu::BindGroupLayout,
    pipeline: wgpu::ComputePipeline,
}

impl Normals {
    pub(super) fn new(device: &wgpu::Device) -> Self {
        let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::COMPUTE,
            ty,
            count: None,
        };
        let bytes = |ty| wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: None,
        };
        let image = |access, format| wgpu::BindingType::StorageTexture {
            access,
            format,
            view_dimension: wgpu::TextureViewDimension::D2,
        };
        let group = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(label),
                entries,
            })
        };
        let uniform = bytes(wgpu::BufferBindingType::Uniform);
        let words = bytes(wgpu::BufferBindingType::Storage { read_only: true });
        let vbuf = wgpu::TextureFormat::R64Uint;
        let frame = group(
            "gi_split_normals_frame",
            &[
                entry(0, image(wgpu::StorageTextureAccess::ReadOnly, vbuf)),
                entry(1, uniform),
                entry(2, uniform),
                entry(3, image(wgpu::StorageTextureAccess::WriteOnly, FORMAT)),
            ],
        );
        let scene = group(
            "gi_split_normals_scene",
            &[entry(0, words), entry(1, words)],
        );
        let pool = crate::meshlet::meshlet_bind_group_layout(device);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gi_split_normals"),
            bind_group_layouts: &[Some(&frame), Some(&pool), None, Some(&scene)],
            immediate_size: 0,
        });
        let source = [SURFACE_RECONSTRUCT_SHADER, BODY].join("\n");
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gi_split_normals"),
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("split_normals"),
            layout: Some(&layout),
            module: &module,
            entry_point: Some("split_normals"),
            compilation_options: Default::default(),
            cache: None,
        });
        Self {
            frame,
            scene,
            pipeline,
        }
    }

    /// Writes the pool's normals, after the raster and before anything that asks for one.
    pub(super) fn record(
        &self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        pool: &SplitPool,
        view: &SplitView<'_>,
    ) {
        let (width, height) = pool.screen.size;
        let frame = NormalFrame {
            view_proj: view.clip_from_world.to_cols_array_2d(),
            eye: view.eye.extend(0.0).to_array(),
            size: [width, height],
            pad: [0; 2],
        };
        queue.write_buffer(&pool.normal_frame, 0, bytemuck::bytes_of(&frame));
        let texture = |binding, view| wgpu::BindGroupEntry {
            binding,
            resource: wgpu::BindingResource::TextureView(view),
        };
        let geometry = &view.geometry;
        // Every frame, as the probes' own group: the views and buffers are replaced as they grow.
        let framed = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gi_split_normals_frame"),
            layout: &self.frame,
            entries: &[
                texture(0, geometry.vbuf),
                buffer(1, &pool.normal_frame),
                buffer(2, &pool.normal_frame),
                texture(3, &pool.normals),
            ],
        });
        let scene = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gi_split_normals_scene"),
            layout: &self.scene,
            entries: &[buffer(0, geometry.visible), buffer(1, view.scene.instances)],
        });
        let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: Some("gi: probe normals"),
            timestamp_writes: None,
        });
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, &framed, &[]);
        pass.set_bind_group(1, geometry.pool, &[]);
        pass.set_bind_group(3, &scene, &[]);
        pass.dispatch_counted(width.div_ceil(8), height.div_ceil(8), 1);
    }
}
