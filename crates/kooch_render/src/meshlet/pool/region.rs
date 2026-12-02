//! A producer's share of the pool that the GPU fills (#2076): mesh ids `0..meshes` and the first
//! `sizes` of every payload array. A repack lays it out first, so it never moves and its
//! descriptors, bounds and payload stay where the GPU wrote them.

use bytemuck::Zeroable;

use crate::mesh::MeshVertex;
use crate::meshlet::asset::MeshletDescriptor;
use crate::meshlet::dispatcher::CULL_CHUNK_MESHLETS;
use crate::meshlet::scene::MeshInstance;

use super::gpu_owned::GpuMeshSizes;
use super::pool::{GlobalMeshPool, take};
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

    /// Lays `size` out at the front of this pool, which must be empty: id 0 holds the payload,
    /// the other ids hold none, and every one is GPU-owned so no CPU sync writes it.
    pub(super) fn place_region(&mut self, size: RegionSize) {
        debug_assert!(self.mesh_descriptors.is_empty(), "the region goes first");
        let payload = Slot {
            vertices: take(
                &mut self.free_vertices,
                &mut self.vertices,
                size.sizes.vertices as usize,
                MeshVertex::zeroed(),
            ),
            meshlet_vertices: take(
                &mut self.free_meshlet_vertices,
                &mut self.meshlet_vertices,
                size.sizes.meshlet_vertices as usize,
                0,
            ),
            triangles: take(
                &mut self.free_triangles,
                &mut self.meshlet_triangles,
                size.sizes.triangle_bytes as usize,
                0,
            ),
            meshlets: take(
                &mut self.free_meshlets,
                &mut self.meshlets,
                size.sizes.meshlets as usize,
                MeshletDescriptor::zeroed(),
            ),
            groups: Span::default(),
            live: true,
            gpu: true,
        };
        for id in 0..size.meshes {
            let at = self.next_id() as usize;
            self.slots[at] = match id {
                0 => payload,
                _ => Slot {
                    live: true,
                    gpu: true,
                    ..Slot::default()
                },
            };
        }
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
