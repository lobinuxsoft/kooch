//! Meshes a compute pass writes straight into the pool (#313). The producer asks for ranges, the
//! stage grants them and hands back the live buffers, and the producer's pass fills them; the
//! mesh never crosses to the CPU.

use kooch_core::Guid;

use super::pool::{GpuGlobalMeshPool, GpuMeshSizes, MeshBounds, MeshDescriptor, RegionSize};
use super::scene::MeshInstance;

/// The pool buffers a producer writes into, as they stand after this frame's sync.
#[derive(Clone, Debug)]
pub struct PoolBuffers {
    pub vertices: wgpu::Buffer,
    pub meshlet_vertices: wgpu::Buffer,
    pub meshlet_triangles: wgpu::Buffer,
    pub meshlets: wgpu::Buffer,
}

impl PoolBuffers {
    pub(crate) fn of(pool: &GpuGlobalMeshPool) -> Self {
        Self {
            vertices: pool.vertices.clone(),
            meshlet_vertices: pool.meshlet_vertices.clone(),
            meshlet_triangles: pool.meshlet_triangles.clone(),
            meshlets: pool.meshlets.clone(),
        }
    }
}

/// The channel between a producer and the meshlet stage.
///
/// 🔴 A grant is written the frame after it is made: the buffers that cover it exist once the
/// stage has synced, and the producer's pass must reach the queue before the next sync moves them.
#[derive(Debug, Default)]
pub struct GpuMeshes {
    reserve: Vec<(Guid, GpuMeshSizes, MeshBounds)>,
    release: Vec<Guid>,
    granted: Vec<(Guid, MeshDescriptor)>,
    refused: Vec<Guid>,
    buffers: Option<PoolBuffers>,
    usage: Option<PoolUsage>,
    /// The producer region (#2076): what is asked, and what the stage hands back.
    region_ask: Option<RegionAsk>,
    region: Option<GpuRegion>,
    region_moved: Vec<[f32; 4]>,
    /// The producer's own moved list on the GPU, `[0].x` the count (#2076).
    region_list: Option<wgpu::Buffer>,
    /// The region's payload, in the producer's own buffers (#2078).
    payload: Option<super::TerrainPayload>,
    /// The terrain's octree and atlas, which the GI rays march (#2155).
    field: Option<super::TerrainField>,
    /// Set when the region is given back, until the stage sees it: an ask in the same frame hides it.
    region_returned: bool,
}

/// The region a producer fills on the GPU (#2076), and how its rows are drawn: one template row
/// per renderer, resolved by the stage.
#[derive(Clone, Debug, Default)]
pub struct RegionAsk {
    pub size: RegionSize,
    pub renderers: Vec<kooch_ecs::mesh_renderer::MeshRenderer>,
}

/// What the producer writes into: the region leads the instance rows (`0..size.rows`) and the
/// mesh ids and payload arrays (from 0).
///
/// 🔴 A new `generation` means the GPU lost what the producer wrote in its rows, descriptors or
/// bounds, or the templates changed: it writes them all again. The payload is never lost.
#[derive(Clone, Debug)]
pub struct GpuRegion {
    pub size: RegionSize,
    pub generation: u32,
    /// Per renderer of the ask, the row it draws with: material, flags, layers.
    pub templates: Vec<MeshInstance>,
    pub instances: wgpu::Buffer,
    pub previous: wgpu::Buffer,
    pub descriptors: wgpu::Buffer,
    pub bounds: wgpu::Buffer,
}

/// How full the pool's arrays are against what their bindings accept, so a producer can budget
/// what it asks for (#1968).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PoolUsage {
    pub used: GpuMeshSizes,
    pub room: GpuMeshSizes,
}

impl GpuMeshes {
    pub fn new() -> Self {
        Self::default()
    }

    /// Asks for ranges under `guid`, replacing whatever it held. The sweep never frees them; see
    /// [`Self::release`].
    pub fn reserve(&mut self, guid: Guid, sizes: GpuMeshSizes, bounds: MeshBounds) {
        self.reserve.push((guid, sizes, bounds));
    }

    /// Gives `guid`'s ranges back. Its renderer must already have stopped drawing it.
    pub fn release(&mut self, guid: Guid) {
        self.release.push(guid);
    }

    /// The ranges granted since the last call; each descriptor names where its arrays start.
    pub fn take_granted(&mut self) -> Vec<(Guid, MeshDescriptor)> {
        std::mem::take(&mut self.granted)
    }

    /// The asks the pool turned down since the last call: granting them would cross a binding.
    pub fn take_refused(&mut self) -> Vec<Guid> {
        std::mem::take(&mut self.refused)
    }

    /// The pool's fill as of the last sync; `None` before the first.
    pub fn usage(&self) -> Option<PoolUsage> {
        self.usage
    }

    pub(crate) fn refuse(&mut self, guid: Guid) {
        self.refused.push(guid);
    }

    pub(crate) fn publish_usage(&mut self, usage: PoolUsage) {
        self.usage = Some(usage);
    }

    /// The buffers to write the granted ranges into; `None` before the pool first syncs.
    pub fn buffers(&self) -> Option<&PoolBuffers> {
        self.buffers.as_ref()
    }

    /// What the producer asked since the last call: releases first, so reserves reuse their ranges.
    #[allow(clippy::type_complexity)]
    pub(crate) fn take_asked(&mut self) -> (Vec<Guid>, Vec<(Guid, GpuMeshSizes, MeshBounds)>) {
        (
            std::mem::take(&mut self.release),
            std::mem::take(&mut self.reserve),
        )
    }

    pub(crate) fn grant(&mut self, guid: Guid, descriptor: MeshDescriptor) {
        self.granted.push((guid, descriptor));
    }

    /// Points every grant not taken yet at where its mesh now sits; one gone is dropped.
    pub(crate) fn refresh(&mut self, current: impl Fn(Guid) -> Option<MeshDescriptor>) {
        self.granted
            .retain_mut(|(guid, descriptor)| match current(*guid) {
                Some(now) => {
                    *descriptor = now;
                    true
                }
                None => false,
            });
    }

    pub(crate) fn publish(&mut self, buffers: PoolBuffers) {
        self.buffers = Some(buffers);
    }

    /// Asks for a region of `ask.size`; `None` gives it back. Kept until changed.
    pub fn ask_region(&mut self, ask: Option<RegionAsk>) {
        self.region_returned |= ask.is_none() && self.region_ask.is_some();
        self.region_ask = ask;
    }

    /// Whether the region was given back since the stage last asked.
    pub(crate) fn take_returned(&mut self) -> bool {
        std::mem::take(&mut self.region_returned)
    }

    pub fn region_ask(&self) -> Option<&RegionAsk> {
        self.region_ask.as_ref()
    }

    /// The region as of the last sync; `None` until granted.
    pub fn region(&self) -> Option<&GpuRegion> {
        self.region.as_ref()
    }

    /// Bounds (origin-relative centre, radius) the region's rows left or took this frame, for the
    /// shadow page cache: the CPU never sees those rows change.
    pub fn moved(&mut self, spheres: impl IntoIterator<Item = [f32; 4]>) {
        self.region_moved.extend(spheres);
    }

    /// A moved list the producer writes on the GPU, read beside [`Self::moved`]'s.
    pub fn set_moved_list(&mut self, list: Option<wgpu::Buffer>) {
        self.region_list = list;
    }

    pub(crate) fn moved_list(&self) -> Option<&wgpu::Buffer> {
        self.region_list.as_ref()
    }

    /// The buffers the region's meshlets live in, current this frame: a grown one replaces them.
    pub fn set_payload(&mut self, payload: Option<super::TerrainPayload>) {
        self.payload = payload;
    }

    pub(crate) fn payload(&self) -> Option<&super::TerrainPayload> {
        self.payload.as_ref()
    }

    /// The terrain's octree and atlas as of this frame: growth replaces them.
    pub fn set_field(&mut self, field: Option<super::TerrainField>) {
        self.field = field;
    }

    pub(crate) fn field(&self) -> Option<&super::TerrainField> {
        self.field.as_ref()
    }

    pub(crate) fn take_moved(&mut self) -> Vec<[f32; 4]> {
        std::mem::take(&mut self.region_moved)
    }

    /// Public only so a headless test can stand in for the stage that grants the region.
    #[doc(hidden)]
    pub fn publish_region(&mut self, region: Option<GpuRegion>) {
        self.region = region;
    }
}
