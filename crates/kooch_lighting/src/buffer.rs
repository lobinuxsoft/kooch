//! GPU residency for Inti: the per-frame constants UBO and the light
//! storage buffer, plus the bind group both shading paths bind.

use bytemuck::cast_slice;
use kooch_core::resource::Resources;
use wgpu::util::DeviceExt;

use crate::cluster::{ClusterCamera, ClusterSettings, GpuClusters};
use crate::extract::over_linear_budget;
use crate::frame::{AmbientLight, Exposure, FrameShadows, IntiFrame};
use crate::gpu_light::GpuLight;
use crate::light_frame::LightFrame;

/// Lights a fresh buffer holds before it has to grow. Sixteen covers an
/// authored room; growth is geometric from there.
const INITIAL_CAPACITY: u32 = 16;

/// Owns `inti_pbr.wgsl`'s two bindings, sized to the scene. Shared across views; the per-view
/// `camera_position` is safe only because each view records and submits its own encoder — one
/// encoder for two views needs a dynamic offset.
pub struct GpuLights {
    frame_buffer: wgpu::Buffer,
    light_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    layout: wgpu::BindGroupLayout,
    /// Comparison sampler for the shadow atlas.
    shadow_sampler: wgpu::Sampler,
    /// Plain sampler on the same texture, for the blocker search.
    shadow_point_sampler: wgpu::Sampler,
    /// 1×1 depth bound when there is no atlas — a binding cannot be empty. Cleared to far, so a
    /// failed `shadows_enabled` gate reads lit.
    dummy_shadow: wgpu::TextureView,
    /// The bound atlas, or `None` for the dummy — kept because the bind group rebuilds on
    /// light-buffer growth and would otherwise drop shadows.
    shadow_atlas: Option<wgpu::TextureView>,
    /// 1×1×6 cube array bound when no point light casts, for the same
    /// reason `dummy_shadow` exists: a binding cannot be left empty.
    dummy_cubes: wgpu::TextureView,
    /// The page table and atlas (#866), or dummies — held for the same reason as `shadow_atlas`.
    page_uniform: Option<wgpu::Buffer>,
    /// Where this view's slice of the raster uniform starts and how far
    /// it runs. The buffer holds one slice per camera, so the offset is
    /// part of the binding's identity.
    page_uniform_span: (u64, u64),
    page_slots: Option<wgpu::Buffer>,
    page_work: Option<wgpu::Buffer>,
    page_atlas: Option<wgpu::TextureView>,
    page_glass: Option<wgpu::TextureView>,
    page_lamps: Option<wgpu::Buffer>,
    /// Bound when nothing pages: zeroed, so `sun.w` reads "no paging" rather than looking up an
    /// empty table.
    dummy_page_buffer: wgpu::Buffer,
    dummy_page_atlas: wgpu::TextureView,
    dummy_page_glass: wgpu::TextureView,
    /// The GI irradiance the shading reads (#2150), or a 1×1 zero.
    gi: Option<wgpu::TextureView>,
    dummy_gi: wgpu::TextureView,
    /// The short-range occlusion per render pixel (#2162); a 1×1 zero, "open", while it is off.
    ao: Option<wgpu::TextureView>,
    dummy_ao: wgpu::TextureView,
    /// The cube array currently bound, or `None` while the dummy is.
    shadow_cubes: Option<wgpu::TextureView>,
    /// The froxel grid (#780), owned here: its buffers are bindings in this group and its input is
    /// this light buffer.
    clusters: GpuClusters,
    capacity: u32,
    light_count: u32,
    /// What the last [`Self::update`] uploaded, CPU-side: the page rasteriser culls per lamp from
    /// position and range, in buffer order.
    uploaded: Vec<GpuLight>,
}

impl GpuLights {
    /// Points the shadow bindings at the real maps. Idempotent, since it runs per frame on an atlas
    /// allocated once.
    pub fn bind_shadow_maps(
        &mut self,
        device: &wgpu::Device,
        atlas: &wgpu::TextureView,
        cubes: &wgpu::TextureView,
    ) {
        let unchanged = self.shadow_atlas.as_ref().is_some_and(|v| v == atlas)
            && self.shadow_cubes.as_ref().is_some_and(|v| v == cubes);
        if unchanged {
            return;
        }
        self.shadow_atlas = Some(atlas.clone());
        self.shadow_cubes = Some(cubes.clone());
        self.rebuild_bind_group(device);
    }

    /// Binds the page table and atlas (#866); a no-op while nothing changed, since this runs every
    /// frame.
    pub fn bind_shadow_pages(&mut self, device: &wgpu::Device, pages: PageBinding<'_>) {
        let unchanged = self.page_atlas.as_ref().is_some_and(|v| v == pages.atlas)
            && self.page_glass.as_ref().is_some_and(|v| v == pages.glass)
            && self
                .page_uniform
                .as_ref()
                .is_some_and(|b| b == pages.uniform)
            // 🔴 The offset is identity: two cameras share one buffer and differ only here.
            && self.page_uniform_span == pages.uniform_span
            // 🔴 The table buffer is replaced when lights outgrow the address space; a stale bind
            // group reads freed memory.
            && self.page_slots.as_ref().is_some_and(|b| b == pages.slots)
            && self.page_lamps.as_ref().is_some_and(|b| b == pages.lamps);
        if unchanged {
            return;
        }
        self.page_uniform_span = pages.uniform_span;
        self.page_uniform = Some(pages.uniform.clone());
        self.page_slots = Some(pages.slots.clone());
        self.page_work = Some(pages.work.clone());
        self.page_atlas = Some(pages.atlas.clone());
        self.page_glass = Some(pages.glass.clone());
        self.page_lamps = Some(pages.lamps.clone());
        self.rebuild_bind_group(device);
    }

    /// Unbinds the pages. 🔴 The atlas holds last frame's depths, and sampling it shows a frozen
    /// shadow.
    pub fn unbind_shadow_pages(&mut self, device: &wgpu::Device) {
        if self.page_atlas.is_none() {
            return;
        }
        self.page_uniform = None;
        self.page_uniform_span = (0, 0);
        self.page_slots = None;
        self.page_work = None;
        self.page_atlas = None;
        self.page_glass = None;
        self.page_lamps = None;
        self.rebuild_bind_group(device);
    }

    /// Points the ambient at the GI surfels' irradiance (#2150), or back at the sky with `None`. A
    /// no-op while nothing changed, since every camera calls it every frame.
    pub fn bind_gi(&mut self, device: &wgpu::Device, gi: Option<&wgpu::TextureView>) {
        if self.gi.as_ref() == gi {
            return;
        }
        self.gi = gi.cloned();
        self.rebuild_bind_group(device);
    }

    pub fn bind_ao(&mut self, device: &wgpu::Device, ao: Option<&wgpu::TextureView>) {
        if self.ao.as_ref() == ao {
            return;
        }
        self.ao = ao.cloned();
        self.rebuild_bind_group(device);
    }

    /// Rebuilds the bind group in one place, so growth and atlas binding agree on what is bound.
    fn rebuild_bind_group(&mut self, device: &wgpu::Device) {
        self.bind_group = create_bind_group(
            device,
            &self.layout,
            &self.frame_buffer,
            &self.light_buffer,
            self.shadow_atlas.as_ref().unwrap_or(&self.dummy_shadow),
            &self.shadow_sampler,
            &self.shadow_point_sampler,
            self.shadow_cubes.as_ref().unwrap_or(&self.dummy_cubes),
            &self.clusters,
            PageBinding {
                uniform: self
                    .page_uniform
                    .as_ref()
                    .unwrap_or(&self.dummy_page_buffer),
                uniform_span: if self.page_uniform.is_some() {
                    self.page_uniform_span
                } else {
                    (0, 0)
                },
                slots: self.page_slots.as_ref().unwrap_or(&self.dummy_page_buffer),
                work: self.page_work.as_ref().unwrap_or(&self.dummy_page_buffer),
                atlas: self.page_atlas.as_ref().unwrap_or(&self.dummy_page_atlas),
                glass: self.page_glass.as_ref().unwrap_or(&self.dummy_page_glass),
                lamps: self.page_lamps.as_ref().unwrap_or(&self.light_buffer),
            },
            self.gi.as_ref().unwrap_or(&self.dummy_gi),
            self.ao.as_ref().unwrap_or(&self.dummy_ao),
        );
    }

    /// Records the four grid passes (#780) before the shading pass that reads them; nothing when
    /// [`Self::update`] had no camera matrices.
    pub fn record_clusters(&mut self, encoder: &mut wgpu::CommandEncoder) {
        self.clusters.record(encoder);
    }

    /// The uploaded lights, for a pass that walks them itself rather
    /// than through Inti's bind group.
    pub fn light_buffer(&self) -> &wgpu::Buffer {
        &self.light_buffer
    }

    /// The grid, for the editor's stats overlay.
    pub fn clusters(&self) -> &GpuClusters {
        &self.clusters
    }

    pub fn bind_group(&self) -> &wgpu::BindGroup {
        &self.bind_group
    }

    /// Lights uploaded by the last [`Self::update`]. Reported by the
    /// editor stats overlay so "I placed a light and nothing changed"
    /// has an answer that is not a guess.
    pub fn light_count(&self) -> u32 {
        self.light_count
    }

    /// The lights as uploaded, CPU-side and in buffer order — what a
    /// per-lamp cull reads. See the `uploaded` field.
    pub fn uploaded(&self) -> &[GpuLight] {
        &self.uploaded
    }

    /// Walks the world, uploads lights and writes per-frame constants — before the encoder exists,
    /// since growth replaces the buffer. `shadows` is `None` when nothing casts.
    pub fn update(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        resources: &Resources,
        camera: ClusterCamera,
        shadows: Option<FrameShadows>,
        light_frame: &mut LightFrame,
    ) {
        // Cube slots assigned here from `shadows`' ranking, not re-sorted; see
        // `assign_point_slots`.
        if let Some(shadows) = shadows.as_ref() {
            crate::extract::assign_point_slots(
                light_frame.lights_mut(),
                &shadows.point_entities[..shadows.point_shadow_count as usize],
            );
        }
        let lights = &light_frame.lights().lights;
        let count = lights.len() as u32;
        // Logged on change only: separates "nothing happened" from "never reached the GPU" at no
        // steady cost.
        if count != self.light_count {
            tracing::debug!(
                target: "kooch_lighting::buffer",
                from = self.light_count,
                to = count,
                "light count changed",
            );
            // On the transition only. The advice is worth one line when
            // a scene crosses the threshold and worth nothing at sixty
            // lines a second afterwards.
            if let Some(budget) = over_linear_budget(lights.len())
                && over_linear_budget(self.light_count as usize).is_none()
            {
                tracing::warn!(
                    target: "kooch_lighting::buffer",
                    lights = lights.len(),
                    budget,
                    "past this count the light loop is the frame if the froxel grid is not \
                     building — check `ClusterSettings::enabled` and KOOCH_CLUSTERING.",
                );
            }
        }
        self.light_count = count;
        self.uploaded.clone_from(lights);
        self.ensure_capacity(device, self.light_count);
        if !lights.is_empty() {
            queue.write_buffer(&self.light_buffer, 0, cast_slice(lights));
        }

        // The grid, ahead of the encoder for the same reason everything
        // else here is: it grows buffers, and a grown buffer is a
        // replaced one.
        let settings = resources
            .get::<ClusterSettings>()
            .copied()
            .unwrap_or_default();
        let clustered = camera
            .matrices
            .filter(|_| settings.enabled)
            .map(|(view, proj)| {
                let rebuilt = self.clusters.update(
                    device,
                    queue,
                    &settings,
                    view,
                    proj,
                    camera.viewport,
                    &self.light_buffer,
                    self.light_count,
                );
                if rebuilt {
                    self.rebuild_bind_group(device);
                }
                view
            });

        // Resolved here rather than by the editor because this is where
        // the buffer's order is decided, and the slot only means
        // anything against that order (#743).
        let debug_light = resources
            .get::<crate::DebugLight>()
            .and_then(|d| d.0)
            .and_then(|entity| light_frame.lights().slot_of(entity));

        let mut ambient = resources.get::<AmbientLight>().copied().unwrap_or_default();
        // With the GI on, the authored sky lights nothing: the surfels' bounce is the ambient, and
        // only a real sky (the atmosphere, #248) adds to it. A frame late, as `bind_gi` lands.
        if self.gi.is_some() {
            ambient.intensity = 0.0;
        }
        let exposure = resources.get::<Exposure>().copied().unwrap_or_default();
        let mut frame = IntiFrame::new(&ambient, &exposure, camera.position, self.light_count)
            .with_optional_shadows(shadows)
            .with_debug_light(debug_light)
            .with_specular_floor(
                resources
                    .get::<crate::SpecularFloor>()
                    .copied()
                    .unwrap_or_default()
                    .0,
            )
            .with_light_limit(
                resources
                    .get::<crate::LightLimit>()
                    .copied()
                    .unwrap_or_default()
                    .0,
            )
            .with_lights_hot(
                resources
                    .get::<crate::LightsHot>()
                    .copied()
                    .unwrap_or_default()
                    .0,
            )
            .with_directionals(light_frame.lights().directional_count);
        if let Some(bodies) = resources.get::<crate::Bodies>() {
            let origin = kooch_ecs::hierarchy::WorldOrigin::get(resources).cell;
            frame = frame.with_bodies(bodies.packed(origin, camera.position));
        }
        if let Some(view) = clustered {
            frame = frame.with_clusters(self.clusters.grid(), view, self.clusters.index_capacity());
        }
        queue.write_buffer(&self.frame_buffer, 0, bytemuck::bytes_of(&frame));
    }

    /// Grows geometrically to fit `needed`. Never shrinks: a scene that
    /// oscillates around a capacity boundary would otherwise reallocate
    /// every frame.
    fn ensure_capacity(&mut self, device: &wgpu::Device, needed: u32) {
        if needed <= self.capacity {
            return;
        }
        let capacity = needed.next_power_of_two().max(INITIAL_CAPACITY);
        self.light_buffer = create_light_buffer(device, capacity);
        self.capacity = capacity;
        self.rebuild_bind_group(device);
        tracing::debug!(
            target: "kooch_lighting::buffer",
            capacity,
            "grew the Inti light buffer",
        );
    }
}

/// At least one element: wgpu rejects a zero-sized storage binding.
fn create_light_buffer(device: &wgpu::Device, capacity: u32) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("inti_lights_storage"),
        size: (capacity.max(1) as u64) * std::mem::size_of::<GpuLight>() as u64,
        usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    })
}

/// 1×1 cube array when no point light casts: six layers, since a cube view of anything else fails
/// validation. Zero is far under reversed-Z — lit.
fn create_dummy_cubes(device: &wgpu::Device) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("inti_dummy_cubes"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 6,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("inti_dummy_cubes_view"),
        dimension: Some(wgpu::TextureViewDimension::CubeArray),
        ..Default::default()
    })
}

/// A 1×1 depth texture for frames with no atlas.
fn create_dummy_shadow(device: &wgpu::Device) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("inti_dummy_shadow"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::Depth32Float,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    // 🔴 `D2Array` explicitly: a one-layer default view is `D2`, which fails against the layout in
    // every sunless scene.
    texture.create_view(&wgpu::TextureViewDescriptor {
        label: Some("inti_dummy_shadow_view"),
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

#[allow(clippy::too_many_arguments)]
/// What shading needs to read a page — together or not at all, so one struct.
#[derive(Clone, Copy)]
pub struct PageBinding<'a> {
    pub uniform: &'a wgpu::Buffer,
    /// This camera's slice of `uniform`, `(0, 0)` for the whole buffer. 🔴 One slice per camera: two
    /// `write_buffer`s to one range in a frame hand both passes the second (#853).
    pub uniform_span: (u64, u64),
    pub slots: &'a wgpu::Buffer,
    /// The table's other half: only the pages debug view reads it (#1579).
    pub work: &'a wgpu::Buffer,
    pub atlas: &'a wgpu::TextureView,
    /// The panes' optical depth per atlas texel (#2134), layered like `atlas`.
    pub glass: &'a wgpu::TextureView,
    /// The lights at the pose each lamp's pages were drawn from (#1861), indexed like the lights.
    pub lamps: &'a wgpu::Buffer,
}

#[allow(clippy::too_many_arguments)]
fn create_bind_group(
    device: &wgpu::Device,
    layout: &wgpu::BindGroupLayout,
    frame: &wgpu::Buffer,
    lights: &wgpu::Buffer,
    shadow_atlas: &wgpu::TextureView,
    shadow_sampler: &wgpu::Sampler,
    shadow_point_sampler: &wgpu::Sampler,
    shadow_cubes: &wgpu::TextureView,
    clusters: &GpuClusters,
    pages: PageBinding<'_>,
    gi: &wgpu::TextureView,
    ao: &wgpu::TextureView,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("inti_lights_bg"),
        layout,
        entries: &[
            wgpu::BindGroupEntry {
                binding: 0,
                resource: frame.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 1,
                resource: lights.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 2,
                resource: wgpu::BindingResource::TextureView(shadow_atlas),
            },
            wgpu::BindGroupEntry {
                binding: 3,
                resource: wgpu::BindingResource::Sampler(shadow_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 4,
                resource: wgpu::BindingResource::Sampler(shadow_point_sampler),
            },
            wgpu::BindGroupEntry {
                binding: 5,
                resource: wgpu::BindingResource::TextureView(shadow_cubes),
            },
            wgpu::BindGroupEntry {
                binding: 6,
                resource: clusters.cells().as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 7,
                resource: clusters.indices().as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 8,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: pages.uniform,
                    offset: pages.uniform_span.0,
                    size: std::num::NonZeroU64::new(pages.uniform_span.1),
                }),
            },
            wgpu::BindGroupEntry {
                binding: 10,
                resource: pages.slots.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 12,
                resource: pages.work.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 11,
                resource: wgpu::BindingResource::TextureView(pages.atlas),
            },
            wgpu::BindGroupEntry {
                binding: 13,
                resource: pages.lamps.as_entire_binding(),
            },
            wgpu::BindGroupEntry {
                binding: 14,
                resource: wgpu::BindingResource::TextureView(pages.glass),
            },
            wgpu::BindGroupEntry {
                binding: 15,
                resource: wgpu::BindingResource::TextureView(gi),
            },
            wgpu::BindGroupEntry {
                binding: 16,
                resource: wgpu::BindingResource::TextureView(ao),
            },
        ],
    })
}

/// A 1x1 depth texture bound when no page is being sampled, for the same
/// reason `create_dummy_shadow` exists.
fn create_dummy_page_atlas(
    device: &wgpu::Device,
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("inti_dummy_page_atlas"),
        size: wgpu::Extent3d {
            width: 1,
            height: 1,
            depth_or_array_layers: 1,
        },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::RENDER_ATTACHMENT,
        view_formats: &[],
    });
    // Declared as an array of one, because the layout says array and a
    // 2D view against a `D2Array` entry is a validation error rather
    // than a silently different picture.
    texture.create_view(&wgpu::TextureViewDescriptor {
        dimension: Some(wgpu::TextureViewDimension::D2Array),
        ..Default::default()
    })
}

/// A 1×1 zero bound while the GI or the occlusion is off: zero coverage reads as the sky, zero
/// occlusion as open.
fn create_dummy(
    device: &wgpu::Device,
    label: &str,
    format: wgpu::TextureFormat,
) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: 1,
                height: 1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

mod build;
