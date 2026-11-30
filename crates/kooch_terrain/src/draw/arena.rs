//! The terrain's share of the meshlet pool (#2076): a region the renderer leaves to the GPU, whose
//! payload ranges and mesh ids are handed out here. No ask crosses to the renderer per mesh.

use bytemuck::Zeroable;
use kooch_render::meshlet::{GpuMeshSizes, Holes, MeshBounds, MeshDescriptor, RegionSize, Span};

/// One payload array of the region: its holes, and where the next append lands.
struct Array {
    holes: Holes,
    end: u32,
}

impl Array {
    fn new(align: u32) -> Self {
        Self {
            holes: Holes::aligned(align),
            end: 0,
        }
    }

    fn take(&mut self, len: u32) -> Span {
        let len = self.holes.rounded(len);
        self.holes.take(len).unwrap_or_else(|| {
            let span = Span {
                start: self.end,
                len,
            };
            self.end += len;
            span
        })
    }

    fn give(&mut self, span: Span) {
        self.holes.give(span);
        self.end = self.holes.trim(self.end);
    }
}

/// What a mesh id holds: its ranges in each array.
#[derive(Clone, Copy)]
struct Held {
    vertices: Span,
    meshlet_vertices: Span,
    triangles: Span,
    meshlets: Span,
}

pub(crate) struct Arena {
    vertices: Array,
    meshlet_vertices: Array,
    triangles: Array,
    meshlets: Array,
    free_ids: Vec<u32>,
    /// Per id, its ranges, descriptor and bounds: what is written again when the GPU loses them.
    held: Vec<Option<Held>>,
    pub(crate) descriptors: Vec<MeshDescriptor>,
    pub(crate) bounds: Vec<MeshBounds>,
    /// The region to ask for: grows when a mesh does not fit.
    want: RegionSize,
}

/// Id 0 holds nothing: a hidden row points at it and culls to nothing.
pub(crate) const EMPTY: u32 = 0;

impl Default for Arena {
    fn default() -> Self {
        Self {
            vertices: Array::new(1),
            meshlet_vertices: Array::new(1),
            // The cull reads triangle bytes as words, so every mesh starts on one.
            triangles: Array::new(4),
            meshlets: Array::new(1),
            free_ids: Vec::new(),
            held: vec![None],
            descriptors: vec![MeshDescriptor::zeroed()],
            bounds: vec![MeshBounds::default()],
            // About 1000 blocks; each limit doubles when crossed, and each doubling is a repack.
            want: RegionSize {
                rows: 1 << 12,
                meshes: 1 << 12,
                sizes: GpuMeshSizes {
                    vertices: 1 << 19,
                    meshlet_vertices: 1 << 20,
                    triangle_bytes: 1 << 22,
                    meshlets: 1 << 15,
                },
                meshlets_per_mesh: 64,
            },
        }
    }
}

impl Arena {
    /// The region this arena needs, `rows` instance rows included.
    pub(crate) fn want(&mut self, rows: u32) -> RegionSize {
        if rows > self.want.rows {
            self.want.rows = rows.next_power_of_two();
        }
        self.want
    }

    /// Ranges and an id for a mesh of `sizes` inside `granted`, or `None` when it does not fit: the
    /// next ask grows the region, and the mesh tries again once it is granted.
    pub(crate) fn alloc(
        &mut self,
        sizes: GpuMeshSizes,
        bounds: MeshBounds,
        granted: RegionSize,
    ) -> Option<(u32, MeshDescriptor)> {
        let held = Held {
            vertices: self.vertices.take(sizes.vertices),
            meshlet_vertices: self.meshlet_vertices.take(sizes.meshlet_vertices),
            triangles: self.triangles.take(sizes.triangle_bytes),
            meshlets: self.meshlets.take(sizes.meshlets),
        };
        let id = self.free_ids.pop().unwrap_or(self.held.len() as u32);
        let room = granted.sizes;
        let fits = held.vertices.end() <= room.vertices
            && held.meshlet_vertices.end() <= room.meshlet_vertices
            && held.triangles.end() <= room.triangle_bytes
            && held.meshlets.end() <= room.meshlets
            && id < granted.meshes
            && sizes.meshlets <= granted.meshlets_per_mesh;
        if !fits {
            self.give(held);
            if id < self.held.len() as u32 {
                self.free_ids.push(id);
            }
            self.grow(sizes);
            return None;
        }
        let descriptor = MeshDescriptor {
            first_meshlet: held.meshlets.start,
            meshlet_count: sizes.meshlets,
            vertex_offset: held.vertices.start,
            meshlet_vertex_offset: held.meshlet_vertices.start,
            meshlet_triangle_offset: held.triangles.start,
            group_base: 0,
            group_count: 0,
            _pad0: 0,
        };
        let at = id as usize;
        if at == self.held.len() {
            self.held.push(None);
            self.descriptors.push(MeshDescriptor::zeroed());
            self.bounds.push(MeshBounds::default());
        }
        self.held[at] = Some(held);
        self.descriptors[at] = descriptor;
        self.bounds[at] = bounds;
        Some((id, descriptor))
    }

    pub(crate) fn free(&mut self, id: u32) {
        let Some(held) = self.held.get_mut(id as usize).and_then(Option::take) else {
            return;
        };
        self.give(held);
        self.free_ids.push(id);
    }

    /// Every live id, for writing its descriptor and bounds again.
    pub(crate) fn live(&self) -> impl Iterator<Item = u32> + '_ {
        self.held
            .iter()
            .enumerate()
            .filter(|(_, held)| held.is_some())
            .map(|(id, _)| id as u32)
    }

    /// What live meshes hold, holes left out.
    pub(crate) fn used(&self) -> GpuMeshSizes {
        let mut sum = GpuMeshSizes::default();
        for held in self.held.iter().flatten() {
            sum.vertices += held.vertices.len;
            sum.meshlet_vertices += held.meshlet_vertices.len;
            sum.triangle_bytes += held.triangles.len;
            sum.meshlets += held.meshlets.len;
        }
        sum
    }

    fn give(&mut self, held: Held) {
        self.vertices.give(held.vertices);
        self.meshlet_vertices.give(held.meshlet_vertices);
        self.triangles.give(held.triangles);
        self.meshlets.give(held.meshlets);
    }

    /// Doubles every limit a mesh of `sizes` would cross.
    fn grow(&mut self, sizes: GpuMeshSizes) {
        let want = &mut self.want;
        let grown = |room: &mut u32, end: u32, len: u32| {
            while end + len > *room {
                *room = room.saturating_mul(2);
            }
        };
        grown(&mut want.sizes.vertices, self.vertices.end, sizes.vertices);
        grown(
            &mut want.sizes.meshlet_vertices,
            self.meshlet_vertices.end,
            sizes.meshlet_vertices,
        );
        grown(
            &mut want.sizes.triangle_bytes,
            self.triangles.end,
            sizes.triangle_bytes,
        );
        grown(&mut want.sizes.meshlets, self.meshlets.end, sizes.meshlets);
        grown(&mut want.meshes, self.held.len() as u32, 1);
        if sizes.meshlets > want.meshlets_per_mesh {
            want.meshlets_per_mesh = sizes.meshlets.next_power_of_two();
        }
    }
}
