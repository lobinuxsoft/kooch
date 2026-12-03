//! A producer's share of the pool that the GPU fills (#2076): mesh ids `0..meshes`, laid out first
//! by a repack so they never move. Its payload is the terrain's own buffers (#2078), so `sizes`
//! is what those hold, and only bounds the cull.

use crate::meshlet::dispatcher::CULL_CHUNK_MESHLETS;
use crate::meshlet::scene::MeshInstance;

use super::gpu_owned::GpuMeshSizes;
use super::pool::GlobalMeshPool;
use super::slots::{Slot, Span};

/// How much of the pool and of the instance rows a producer holds.
#[derive(Copy, Clone, Debug, Default, PartialEq, Eq)]
pub struct RegionSize {
    /// Instance rows, leading the opaque ones.
    pub rows: u32,
    /// Mesh ids, from 0.
    pub meshes: u32,
    /// Each payload array, from 0.
    pub sizes: GpuMeshSizes,
    /// The most meshlets one of its meshes holds, for the cull's chunk arena.
    pub meshlets_per_mesh: u32,
}

impl GlobalMeshPool {
    pub fn region(&self) -> Option<RegionSize> {
        self.region
    }

    /// What one cull over `rows` can emit: (meshlets, two-level chunks), never zero (#689).
    /// The region's rows lead and the GPU picks their meshes: a live row draws a mesh of its own
    /// and a hidden one has no layer, so they emit at most what the region's payload holds.
    pub fn cull_bound(&self, rows: &[MeshInstance]) -> (u32, u32) {
        let chunks = |meshlets: u32| meshlets.div_ceil(CULL_CHUNK_MESHLETS);
        let (lead, heaviest, held) = self.region.map_or((0, 0, 0), |r| {
            (r.rows as usize, r.meshlets_per_mesh, r.sizes.meshlets)
        });
        let led = rows.len().min(lead) as u32;
        let mut meshlets = led.saturating_mul(heaviest).min(held);
        let mut chunked = led
            .saturating_mul(chunks(heaviest))
            .min(chunks(held).saturating_add(led));
        for row in rows.get(lead..).unwrap_or_default() {
            let count = self
                .mesh_descriptors
                .get(row.mesh_id as usize)
                .map_or(0, |d| d.meshlet_count);
            meshlets = meshlets.saturating_add(count);
            chunked = chunked.saturating_add(chunks(count));
        }
        (meshlets.max(1), chunked.max(1))
    }

    /// Lays `size`'s ids out at the front of this pool, which must be empty. Every one is
    /// GPU-owned, so no CPU sync writes it; the payload lives in the terrain's own buffers (#2078).
    pub(super) fn place_region(&mut self, size: RegionSize) {
        debug_assert!(self.mesh_descriptors.is_empty(), "the region goes first");
        for _ in 0..size.meshes {
            let at = self.next_id() as usize;
            self.slots[at] = Slot {
                live: true,
                gpu: true,
                ..Slot::default()
            };
        }
        self.region = Some(size);
    }

    /// Takes the region's new payload sizes in place: its ids stay where they are.
    pub(crate) fn resize_region(&mut self, size: RegionSize) {
        self.region = Some(size);
    }

    /// The region's descriptors and bounds, which only the GPU writes.
    pub(super) fn region_ids(&self) -> Span {
        Span {
            start: 0,
            len: self.region.map_or(0, |r| r.meshes),
        }
    }
}
