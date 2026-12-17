//! Per-frame meshlet culling dispatcher.
//!
//! Split in two along one question — *does its content depend on where
//! the camera is?*
//!
//! - [`MeshletCullPipelines`] — compute pipelines and bind group
//!   layouts. **No**, so one instance serves every view.
//! - [`MeshletCull`] — the per-frame [`CullParams`] / [`HiZTestParams`]
//!   UBOs, the visible-meshlet output buffer and the atomic counter
//!   that doubles as the indirect-draw `instance_count` source.
//!   **Yes**, so each view owns a set.
//!
//! One [`MeshletCull`] is reused across frames *for its view*;
//! [`MeshletCull::dispatch`] or [`MeshletCull::dispatch_with_hi_z`] is
//! called once per frame per view inside the render encoder, after that
//! view's camera matrices are known, taking the shared pipelines as its
//! first argument.
//!
//! # Pipeline (frustum + cone variant)
//!
//! ```text
//! camera matrices  →  CullParams UBO          (CPU upload)
//!                          │
//!                          ▼
//!     reset(visible_count = 0)                (clear pass)
//!                          │
//!                          ▼
//!     dispatch cs_cull, ⌈meshlet_count/64⌉ workgroups
//!                          │
//!                          ▼
//!         visible_meshlets[0..visible_count]   (atomic-appended)
//!                          │
//!                          ▼
//!     copy_buffer_to_buffer(visible_count → indirect_args[+4])
//!                          │
//!                          ▼
//!  draw_indirect(indirect_args)
//! ```
//!
//! The `instance_count` slot (offset 4 inside `DrawIndirectArgs`) is
//! kept in lock-step with `visible_count` via a single-shot
//! buffer-to-buffer copy so the cull shader stays free of indirect-args
//! bookkeeping. `vertex_count` (offset 0) is set once at construction
//! and never changes.

mod dispatch;
mod init;
mod mesh_grid;
mod pipelines;
mod types;

use crate::meshlet::cull::CullParams;
use kooch_core::gpu::count::CountedCompute as _;

/// Words before the chunk list in [`MeshletCull::chunks`]. Mirrors
/// `CHUNK_LIST` in `meshlet_cull/two_level.wgsl`.
pub(super) const CHUNK_HEADER_WORDS: u64 = 6;

/// Byte offset `cs_cull_expand_args` writes the dispatch args at, inside `chunks`. Mirrors
/// `CHUNK_ARGS`. They are copied out of here into [`MeshletCull::chunk_args`] before anything
/// dispatches off them.
pub(super) const CHUNK_ARGS_OFFSET: u64 = 3 * 4;

/// Three `u32` — the x, y, z of a `dispatch_workgroups_indirect`.
pub(super) const DISPATCH_ARGS_BYTES: u64 = 12;

/// Meshlets one chunk covers — the two-level cull's workgroup size.
/// Mirrors `CULL_GROUP`.
pub const CULL_CHUNK_MESHLETS: u32 = 64;

pub use dispatch::chunks_for;
pub use mesh_grid::{
    MESH_LANES, MESH_ROW, MESH_WALK, mesh_module, mesh_options, mesh_ready, mesh_visible_entries,
    mesh_visible_layout,
};
pub use pipelines::MeshletCullPipelines;
pub use types::{DrawIndirectArgs, HiZTestParams};

/// One **view's** cull state: every buffer the cull pass writes.
pub struct MeshletCull {
    pub(super) params_buffer: wgpu::Buffer,
    pub(super) hi_z_params_buffer: wgpu::Buffer,
    pub(super) scene_params_buffer: wgpu::Buffer,
    pub(super) visible_meshlets: wgpu::Buffer,
    pub(super) visible_count: wgpu::Buffer,
    /// Pass-A reject queue for the Hi-Z 2-pass cull (#445). Sized to the same capacity as
    /// `visible_meshlets` so the worst case where every meshlet is occluded fits without overflow.
    /// Cleared each frame before pass A.
    pub(super) culled_meshlets: wgpu::Buffer,
    /// Atomic counter for `culled_meshlets`. Pass B reads this both
    /// as the workgroup count and the loop bound.
    pub(super) culled_count: wgpu::Buffer,
    pub(super) indirect_args: wgpu::Buffer,
    /// The same survivors as a mesh-shader grid, where the device has mesh shaders (#2134).
    pub(super) mesh_grid: Option<mesh_grid::MeshGrid>,
    /// Per-group atomic<u32> buffer the 2-pass cull (#465) writes in pass 1 and reads in pass 2.
    /// Sized to `group_capacity`, resized geometrically by [`Self::ensure_group_capacity`] when a
    /// scene's pool grows past it. Cleared each frame before pass 1.
    pub(super) group_max_err: wgpu::Buffer,
    pub(super) group_capacity: u32,
    /// Per-thread reject-reason tag buffer (#454.4), indexed by thread rather than by survivor.
    /// `reject_capacity` slots while [`Self::rejects`] holds, one otherwise.
    pub(super) reject_reasons: wgpu::Buffer,
    pub(super) reject_capacity: u32,
    /// Per-stage cull survivor counters (#454.6). 16-byte buffer holding `atomic<u32>.
    pub(super) stage_counters: wgpu::Buffer,
    /// The two-level cull's chunk list and its header (#1002).
    pub(super) chunks: wgpu::Buffer,
    /// The chunk count, copied out of `chunks` into a buffer of its own so the expansion can
    /// dispatch off it.
    pub(super) chunk_args: wgpu::Buffer,
    /// Chunk slots `chunks` holds, not counting the header.
    pub(super) chunk_capacity: u32,
    /// Whether anyone reads `reject_reasons`. See [`Self::set_rejects`].
    pub(super) rejects: bool,
    /// Indirect args the scene-wide passes dispatch off instead of their own size. See
    /// [`Self::set_gate`].
    pub(super) gate: Option<(wgpu::Buffer, u64)>,

    pub(super) capacity: u32,
    pub(super) vertex_count_per_instance: u32,

    /// Bytes between two parameter slots in `params_buffer`, rounded up
    /// to the device's `min_uniform_buffer_offset_alignment`.
    pub(super) params_stride: u64,
    /// Which slot the next dispatch writes. See [`Self::stage_params`].
    pub(super) params_cursor: std::sync::atomic::AtomicU32,
    /// The scene-wide cull's bind groups, kept until a buffer they bind is replaced.
    pub(super) binds: std::sync::Mutex<Option<std::sync::Arc<dispatch::CullBinds>>>,
    /// What `scene_params_buffer` holds, so an unchanged scene is not written again.
    pub(super) scene_written: std::sync::Mutex<Option<crate::meshlet::scene::SceneCullParams>>,
}

/// How many parameter sets `params_buffer` holds.
pub(super) const VIEWS_ASSUMED: u64 = 4;

pub(super) const PARAMS_RING: u64 = kooch_lighting::MAX_POINT_SHADOWS as u64 * VIEWS_ASSUMED * 2;

impl MeshletCull {
    /// Storage capacity (in meshlets) of the visible-output buffer.
    /// Use [`Self::ensure_capacity`] before dispatching to grow the
    /// buffer when a scene exceeds the current allocation.
    /// What this view's cull holds on the device.
    pub fn device_bytes(&self) -> u64 {
        kooch_core::gpu::buffer_bytes(&[
            &self.params_buffer,
            &self.hi_z_params_buffer,
            &self.scene_params_buffer,
            &self.visible_meshlets,
            &self.visible_count,
            &self.culled_meshlets,
            &self.culled_count,
            &self.indirect_args,
            &self.group_max_err,
            &self.reject_reasons,
            &self.stage_counters,
            &self.chunks,
            &self.chunk_args,
        ])
    }

    pub fn capacity(&self) -> u32 {
        self.capacity
    }

    /// Storage capacity (in u32 slots) of the per-group `group_max_err` buffer. Use
    /// [`Self::ensure_group_capacity`] before dispatching the 2-pass atomic cull when a scene's
    /// pool exceeds the current allocation.
    pub fn group_capacity(&self) -> u32 {
        self.group_capacity
    }

    /// Whether anything will READ `reject_reasons` after the dispatch.
    pub fn set_rejects(&mut self, rejects: bool) {
        self.rejects = rejects;
    }

    /// Dispatches the scene-wide passes off `(buffer, offset)` rather than their own size, so the
    /// GPU can zero a cull nobody needs this frame (#1860). The args must hold that size otherwise.
    pub fn set_gate(&mut self, gate: Option<(wgpu::Buffer, u64)>) {
        self.gate = gate;
    }

    /// The scene-wide dispatch: `groups` directly, or the gate's args when one is set.
    pub(super) fn dispatch_gated(&self, pass: &mut wgpu::ComputePass<'_>, groups: (u32, u32)) {
        match &self.gate {
            Some((args, offset)) => pass.dispatch_indirect_counted(args, *offset),
            None => pass.dispatch_counted(groups.0, groups.1, 1),
        }
    }

    /// Sizes `group_max_err` to `required` group ids. See [`kooch_core::gpu::resized`].
    pub fn ensure_group_capacity(&mut self, device: &wgpu::Device, required: u32) {
        let Some(new_capacity) = kooch_core::gpu::resized(required, self.group_capacity) else {
            return;
        };
        self.group_max_err = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("meshlet_group_max_err"),
            size: new_capacity as u64 * 4,
            usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        tracing::debug!(
            target: "kooch_render::meshlet::cull",
            old_capacity = self.group_capacity,
            new_capacity,
            required,
            "resized group_max_err to fit scene",
        );
        self.group_capacity = new_capacity;
    }

    /// Sizes the two-level cull's chunk list to `required` chunks (#1002).
    pub fn ensure_chunk_capacity(&mut self, device: &wgpu::Device, required: u32) {
        let Some(new_capacity) = kooch_core::gpu::resized(required, self.chunk_capacity) else {
            return;
        };
        self.chunks = Self::chunk_buffer(device, new_capacity);
        tracing::debug!(
            target: "kooch_render::meshlet::cull",
            old_capacity = self.chunk_capacity,
            new_capacity,
            required,
            "resized the two-level cull chunk list to fit scene",
        );
        self.chunk_capacity = new_capacity;
    }

    /// Header plus one word per chunk. See [`Self::chunks`].
    pub(super) fn chunk_buffer(device: &wgpu::Device, chunks: u32) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("meshlet_cull_chunks"),
            size: (CHUNK_HEADER_WORDS + chunks as u64) * 4,
            // No `INDIRECT`: it is bound as storage for the whole pass
            // and wgpu treats the two as exclusive within one scope.
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Sizes `visible_meshlets` and `culled_meshlets` to `required` surviving meshlets: the sum of
    /// what the rows' meshes hold, not instances × the heaviest mesh (#689).
    pub fn ensure_capacity(&mut self, device: &wgpu::Device, required: u32) {
        let Some(new_capacity) = kooch_core::gpu::resized(required, self.capacity) else {
            return;
        };
        let ids = |label| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: new_capacity as u64 * 8,
                usage: wgpu::BufferUsages::STORAGE
                    | wgpu::BufferUsages::COPY_SRC
                    | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        // Pass A queues every occluded meshlet in `culled`: a queue smaller than `visible` drops them.
        self.visible_meshlets = ids("meshlet_visible_ids");
        self.culled_meshlets = ids("meshlet_culled_ids");
        tracing::debug!(
            target: "kooch_render::meshlet::cull",
            old_capacity = self.capacity,
            new_capacity,
            required,
            "resized the visible and culled buffers to fit scene",
        );
        self.capacity = new_capacity;
    }

    /// Sizes `reject_reasons` to `threads` while it is read, and to one slot otherwise: it is
    /// indexed by thread, so it is the one buffer the instances × heaviest-mesh rectangle still sizes.
    pub fn ensure_rejects(&mut self, device: &wgpu::Device, threads: u32) {
        let new_capacity = match self.rejects {
            true => kooch_core::gpu::resized(threads, self.reject_capacity),
            false => (self.reject_capacity != 1).then_some(1),
        };
        let Some(new_capacity) = new_capacity else {
            return;
        };
        self.reject_reasons = Self::reject_buffer(device, new_capacity);
        self.reject_capacity = new_capacity;
    }

    pub(super) fn reject_buffer(device: &wgpu::Device, slots: u32) -> wgpu::Buffer {
        device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("meshlet_reject_reasons"),
            size: slots.max(1) as u64 * 4,
            usage: wgpu::BufferUsages::STORAGE
                | wgpu::BufferUsages::COPY_SRC
                | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        })
    }

    /// Number of vertices the rasterizer fetches per meshlet instance. Equals `MAX_TRIANGLES * 3`;
    /// degenerate triangles (idx >= triangle_count) collapse to off-screen vertices in the meshlet
    /// vertex shader.
    pub fn vertex_count_per_instance(&self) -> u32 {
        self.vertex_count_per_instance
    }

    /// `wgpu::Buffer` holding `[DrawIndirectArgs; 1]`. Bound as
    /// `BufferUsages::INDIRECT | STORAGE` so future variants can also
    /// write it from the cull shader.
    pub fn indirect_args_buffer(&self) -> &wgpu::Buffer {
        &self.indirect_args
    }

    /// `draw_mesh_tasks_indirect` args over the survivors, then their count (#2134). `None`
    /// without mesh shaders.
    pub fn mesh_args(&self) -> Option<&wgpu::Buffer> {
        self.mesh_grid.as_ref().map(|grid| &grid.args)
    }

    /// `wgpu::Buffer` holding the `vec2<u32>(instance, meshlet)` pairs that
    /// survived culling. Length is `visible_count` (read from the atomic). The
    /// rasterizer binds this and indexes by `@builtin(instance_index)`.
    pub fn visible_meshlets_buffer(&self) -> &wgpu::Buffer {
        &self.visible_meshlets
    }

    /// `wgpu::Buffer` holding `atomic<u32>` (single u32). Written by the
    /// cull shader, read back by tests, and copied into the indirect
    /// args' `instance_count` slot.
    pub fn visible_count_buffer(&self) -> &wgpu::Buffer {
        &self.visible_count
    }

    /// Atomic counter for `culled_meshlets`. Doubles as the pass-B
    /// dispatch length.
    pub fn culled_count_buffer(&self) -> &wgpu::Buffer {
        &self.culled_count
    }

    /// Per-thread reject-reason tag buffer (#454.4). One u32 per cull thread; the cull pass writes
    /// a reason code on every return path when `CullParams.debug_active != 0`. The reject overlay
    /// raster pass reads this back to paint rejection bounding boxes on top of the shaded image.
    pub fn reject_reasons_buffer(&self) -> &wgpu::Buffer {
        &self.reject_reasons
    }

    /// Per-stage cull survivor counters (#454.6). 16-byte buffer holding 4 atomic u32s — see the
    /// field doc on `Self::stage_counters` for the slot layout.
    pub fn stage_counters_buffer(&self) -> &wgpu::Buffer {
        &self.stage_counters
    }

    /// Puts one dispatch's [`CullParams`] somewhere the previous dispatch's copy is not, and hands
    /// back its offset: the dynamic offset of `cull_bgl`'s binding 0.
    pub(super) fn stage_params(&self, queue: &wgpu::Queue, params: &CullParams) -> u32 {
        use std::sync::atomic::Ordering;
        let slot = self.params_cursor.fetch_add(1, Ordering::Relaxed) as u64 % PARAMS_RING;
        let offset = slot * self.params_stride;
        queue.write_buffer(&self.params_buffer, offset, bytemuck::bytes_of(params));
        offset as u32
    }

    /// Writes `params` into `scene_params_buffer` unless it already holds them.
    pub(super) fn stage_scene(
        &self,
        queue: &wgpu::Queue,
        params: &crate::meshlet::scene::SceneCullParams,
    ) {
        let mut written = self
            .scene_written
            .lock()
            .unwrap_or_else(std::sync::PoisonError::into_inner);
        if written.is_some_and(|was| bytemuck::bytes_of(&was) == bytemuck::bytes_of(params)) {
            return;
        }
        *written = Some(*params);
        queue.write_buffer(&self.scene_params_buffer, 0, bytemuck::bytes_of(params));
    }

    /// The ring slot at `offset`, for a layout that binds it statically (the Hi-Z path).
    pub(super) fn params_at(&self, offset: u32) -> wgpu::BufferBinding<'_> {
        wgpu::BufferBinding {
            buffer: &self.params_buffer,
            offset: offset as u64,
            size: std::num::NonZeroU64::new(std::mem::size_of::<CullParams>() as u64),
        }
    }

    /// The slot the most recent [`Self::stage_params`] wrote, for a second pass that shares one
    /// pass's parameters — the Hi-Z 2-pass cull's pass B, which deliberately re-reads what pass A
    /// was dispatched with.
    pub(super) fn last_params(&self) -> wgpu::BufferBinding<'_> {
        use std::sync::atomic::Ordering;
        let written = self.params_cursor.load(Ordering::Relaxed).wrapping_sub(1);
        self.params_at(((written as u64 % PARAMS_RING) * self.params_stride) as u32)
    }

    /// `wgpu::Buffer` holding the per-frame `SceneCullParams` UBO.
    pub fn scene_params_buffer(&self) -> &wgpu::Buffer {
        &self.scene_params_buffer
    }
}

#[cfg(test)]
mod tests;
