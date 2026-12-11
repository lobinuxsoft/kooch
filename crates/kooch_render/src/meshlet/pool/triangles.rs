//! A mesh's finest triangles as a plain list, for an acceleration structure (#2152).

use super::GlobalMeshPool;

/// Positions and the triangles over them, three indices each.
pub(crate) struct Triangles {
    pub positions: Vec<[f32; 3]>,
    pub indices: Vec<u32>,
}

impl GlobalMeshPool {
    /// What identifies `mesh_id`'s geometry: it changes when the id is reused or the mesh moves.
    pub fn geometry_key(&self, mesh_id: u32) -> Option<[u32; 4]> {
        let d = self.mesh_descriptors.get(mesh_id as usize)?;
        Some([
            d.first_meshlet,
            d.meshlet_count,
            d.vertex_offset,
            d.meshlet_triangle_offset,
        ])
    }

    /// The LOD 0 meshlets of `mesh_id`, the unsimplified ones; `None` for a mesh the GPU wrote
    /// or one with no triangle.
    pub(crate) fn finest_triangles(&self, mesh_id: u32) -> Option<Triangles> {
        let mesh = self.extract(mesh_id)?;
        let mut indices = Vec::new();
        for m in mesh.meshlets.iter().filter(|m| m.lod_error == 0.0) {
            for corner in 0..m.triangle_count * 3 {
                let at = m.triangle_offset.checked_add(corner)? as usize;
                let local = u32::from(*mesh.meshlet_triangles.get(at)?);
                let vertex = *mesh
                    .meshlet_vertices
                    .get(m.vertex_offset.checked_add(local)? as usize)?;
                if vertex as usize >= mesh.vertices.len() {
                    return None;
                }
                indices.push(vertex);
            }
        }
        if indices.is_empty() {
            return None;
        }
        let positions = mesh.vertices.iter().map(|v| v.position).collect();
        Some(Triangles { positions, indices })
    }
}
