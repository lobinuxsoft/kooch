//! The terrain in the hardware rays (#2155). Its meshes live only on the GPU, so a compute pass
//! copies the drawn terrain rows' triangles into one world-space BLAS every few frames; their count
//! comes back through a ring of staging buffers a few frames late and sizes the next build.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use crate::meshlet::TerrainPayload;

const SHADER: &str = include_str!("../../../shaders/gi_terrain_blas.wgsl");
/// Frames between rebuilds: the terrain's LOD moves slowly next to the GI's own convergence.
const REBUILD_FRAMES: u32 = 8;
/// Meshlets one terrain mesh may hold. Mirrors `MAX_MPM` in kooch_terrain.
const MESHLETS_MESH: u32 = 312;
/// Triangles the first build holds, before a count has come back.
const MIN_CAPACITY: u32 = 1 << 16;

const FREE: u8 = 0;
const COPIED: u8 = 1;
const MAPPING: u8 = 2;
const MAPPED: u8 = 3;

struct Slot {
    staging: wgpu::Buffer,
    state: Arc<AtomicU8>,
    /// The engine frame that copied into it: mapped only on a later one, after its submit.
    frame: u32,
}

/// What the expansion reads: the instance rows, the pool's descriptors and the terrain's payload.
pub struct TerrainSource<'a> {
    pub instances: &'a wgpu::Buffer,
    pub descriptors: &'a wgpu::Buffer,
    pub payload: &'a TerrainPayload,
    /// Terrain rows at the head of the instance buffer.
    pub rows: u32,
}

pub(super) struct TerrainBlas {
    pipeline: wgpu::ComputePipeline,
    layout: wgpu::BindGroupLayout,
    params: wgpu::Buffer,
    count: wgpu::Buffer,
    ring: [Slot; 3],
    /// Triangles the buffers and the BLAS hold.
    capacity: u32,
    /// The newest count read back.
    wanted: u32,
    positions: wgpu::Buffer,
    /// The row each triangle came from, for its material.
    rows: wgpu::Buffer,
    blas: Option<wgpu::Blas>,
    size: wgpu::BlasTriangleGeometrySizeDescriptor,
    built: Option<u32>,
}

fn storage(read_only: bool) -> wgpu::BindingType {
    wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Storage { read_only },
        has_dynamic_offset: false,
        min_binding_size: None,
    }
}

fn layout(device: &wgpu::Device) -> wgpu::BindGroupLayout {
    let entry = |binding, ty| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty,
        count: None,
    };
    let uniform = wgpu::BindingType::Buffer {
        ty: wgpu::BufferBindingType::Uniform,
        has_dynamic_offset: false,
        min_binding_size: None,
    };
    device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some("gi_terrain_blas"),
        entries: &[
            entry(0, uniform),
            entry(1, storage(true)),
            entry(2, storage(true)),
            entry(3, storage(true)),
            entry(4, storage(true)),
            entry(5, storage(true)),
            entry(6, storage(true)),
            entry(7, storage(false)),
            entry(8, storage(false)),
            entry(9, storage(false)),
        ],
    })
}

fn buffer(
    device: &wgpu::Device,
    label: &str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(16),
        usage,
        mapped_at_creation: false,
    })
}

fn outputs(device: &wgpu::Device, capacity: u32) -> (wgpu::Buffer, wgpu::Buffer) {
    let copy = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
    (
        buffer(
            device,
            "gi_terrain_positions",
            u64::from(capacity) * 36,
            copy | wgpu::BufferUsages::BLAS_INPUT,
        ),
        buffer(device, "gi_terrain_rows", u64::from(capacity) * 4, copy),
    )
}

fn size_of(capacity: u32) -> wgpu::BlasTriangleGeometrySizeDescriptor {
    wgpu::BlasTriangleGeometrySizeDescriptor {
        vertex_format: wgpu::VertexFormat::Float32x3,
        vertex_count: capacity.saturating_mul(3),
        index_format: None,
        index_count: None,
        flags: wgpu::AccelerationStructureGeometryFlags::OPAQUE,
    }
}

impl TerrainBlas {
    pub fn new(device: &wgpu::Device) -> Self {
        let layout = layout(device);
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: Some("gi_terrain_blas"),
            source: wgpu::ShaderSource::Wgsl(SHADER.into()),
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("gi_terrain_blas"),
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: Some("gi_terrain_blas"),
            layout: Some(&pipeline_layout),
            module: &module,
            entry_point: Some("gi_terrain_blas"),
            compilation_options: Default::default(),
            cache: None,
        });
        let slot = || Slot {
            staging: buffer(
                device,
                "gi_terrain_count_read",
                4,
                wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
            ),
            state: Arc::new(AtomicU8::new(FREE)),
            frame: 0,
        };
        let (positions, rows) = outputs(device, 0);
        Self {
            pipeline,
            layout,
            params: buffer(
                device,
                "gi_terrain_params",
                16,
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            ),
            count: buffer(
                device,
                "gi_terrain_count",
                4,
                wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
            ),
            ring: [slot(), slot(), slot()],
            capacity: 0,
            wanted: 0,
            positions,
            rows,
            blas: None,
            size: size_of(0),
            built: None,
        }
    }

    pub fn blas(&self) -> Option<&wgpu::Blas> {
        self.blas.as_ref()
    }

    /// The row each BLAS triangle came from; a 16-byte zero before the first build.
    pub fn rows(&self) -> &wgpu::Buffer {
        &self.rows
    }

    /// Maps what earlier frames copied and keeps the newest count.
    fn collect(&mut self, frame: u32) {
        for slot in &mut self.ring {
            match slot.state.load(Ordering::Acquire) {
                COPIED if slot.frame != frame => {
                    slot.state.store(MAPPING, Ordering::Release);
                    let state = Arc::clone(&slot.state);
                    slot.staging
                        .slice(..)
                        .map_async(wgpu::MapMode::Read, move |result| {
                            let next = if result.is_ok() { MAPPED } else { FREE };
                            state.store(next, Ordering::Release);
                        });
                }
                MAPPED => {
                    if let Ok(view) = slot.staging.slice(..).get_mapped_range() {
                        self.wanted = bytemuck::pod_read_unaligned(&view[..4]);
                    }
                    slot.staging.unmap();
                    slot.state.store(FREE, Ordering::Release);
                }
                _ => {}
            }
        }
    }

    /// Every [`REBUILD_FRAMES`], copies the terrain's triangles out; true when the BLAS is to be
    /// built from them this frame. Once per engine frame, however many cameras record.
    pub fn record(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        source: &TerrainSource<'_>,
        frame: u32,
    ) -> bool {
        self.collect(frame);
        if self.built == Some(frame) || frame % REBUILD_FRAMES != 0 || source.rows == 0 {
            return false;
        }
        self.built = Some(frame);
        if self.wanted > self.capacity || self.capacity == 0 {
            // A quarter over, so a terrain still growing does not rebuild the buffers each time.
            let want = self
                .wanted
                .saturating_add(self.wanted / 4)
                .max(MIN_CAPACITY);
            self.capacity = want.checked_next_power_of_two().unwrap_or(want);
            tracing::info!(
                triangles = self.wanted,
                capacity = self.capacity,
                bytes = u64::from(self.capacity) * 40,
                "gi: terrain blas sized"
            );
            (self.positions, self.rows) = outputs(device, self.capacity);
            self.size = size_of(self.capacity);
            self.blas = Some(device.create_blas(
                &wgpu::CreateBlasDescriptor {
                    label: Some("gi_terrain_blas"),
                    flags: super::FLAGS,
                    update_mode: wgpu::AccelerationStructureUpdateMode::Build,
                },
                wgpu::BlasGeometrySizeDescriptors::Triangles {
                    descriptors: vec![self.size.clone()],
                },
            ));
        }
        queue.write_buffer(
            &self.params,
            0,
            bytemuck::cast_slice(&[source.rows, self.capacity, 0, 0]),
        );
        // Zero triangles past the count are degenerate, which a trace never hits.
        encoder.clear_buffer(&self.positions, 0, None);
        encoder.clear_buffer(&self.count, 0, None);
        let payload = source.payload;
        let bound = [
            self.params.as_entire_binding(),
            source.instances.as_entire_binding(),
            source.descriptors.as_entire_binding(),
            payload.vertices.as_entire_binding(),
            payload.indices.as_entire_binding(),
            payload.triangles.as_entire_binding(),
            payload.meshlets.as_entire_binding(),
            self.positions.as_entire_binding(),
            self.rows.as_entire_binding(),
            self.count.as_entire_binding(),
        ];
        let entries: Vec<wgpu::BindGroupEntry<'_>> = bound
            .into_iter()
            .enumerate()
            .map(|(binding, resource)| wgpu::BindGroupEntry {
                binding: binding as u32,
                resource,
            })
            .collect();
        let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gi_terrain_blas"),
            layout: &self.layout,
            entries: &entries,
        });
        {
            let mut pass = encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: Some("gi: terrain blas"),
                timestamp_writes: None,
            });
            pass.set_pipeline(&self.pipeline);
            pass.set_bind_group(0, &group, &[]);
            pass.dispatch_workgroups(source.rows.min(65535), MESHLETS_MESH, 1);
        }
        if let Some(slot) = self
            .ring
            .iter_mut()
            .find(|s| s.state.load(Ordering::Acquire) == FREE)
        {
            encoder.copy_buffer_to_buffer(&self.count, 0, &slot.staging, 0, 4);
            slot.frame = frame;
            slot.state.store(COPIED, Ordering::Release);
        }
        self.blas.is_some()
    }

    /// The BLAS build of the triangles [`Self::record`] just copied.
    pub fn entry(&self) -> Option<wgpu::BlasBuildEntry<'_>> {
        let blas = self.blas.as_ref()?;
        Some(wgpu::BlasBuildEntry {
            blas,
            geometry: wgpu::BlasGeometries::TriangleGeometries(vec![wgpu::BlasTriangleGeometry {
                size: &self.size,
                vertex_buffer: &self.positions,
                first_vertex: 0,
                vertex_stride: 12,
                index_buffer: None,
                first_index: None,
                transform_buffer: None,
                transform_buffer_offset: None,
            }]),
        })
    }
}
