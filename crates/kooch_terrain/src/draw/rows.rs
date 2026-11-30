//! The region's rows and descriptors (#2076): draw `d` is row `d`. The CPU still decides what
//! shows, so it writes them; a new region generation means the GPU lost them, and all are written
//! again. The payload is never lost.

use glam::Mat4;
use kooch_core::resource::Resources;
use kooch_ecs::MeshRenderer;
use kooch_ecs::hierarchy::WorldOrigin;
use kooch_render::meshlet::{GpuMeshes, GpuRegion, MeshInstance};

use super::arena::{Arena, EMPTY};
use super::{Blocks, Frame, PARTS, Pose};
use crate::sync::Found;

/// What a row holds on the GPU.
#[derive(Clone, Copy, PartialEq)]
pub(crate) struct Row {
    mesh: u32,
    planet: usize,
    matrix: Mat4,
}

/// Writes mesh `id`'s descriptor and bounds into the region.
pub(super) fn describe(queue: &wgpu::Queue, region: &GpuRegion, arena: &Arena, id: u32) {
    let (Some(descriptor), Some(bounds)) = (
        arena.descriptors.get(id as usize),
        arena.bounds.get(id as usize),
    ) else {
        return;
    };
    let at = u64::from(id);
    queue.write_buffer(
        &region.descriptors,
        at * size_of_val(descriptor) as u64,
        bytemuck::bytes_of(descriptor),
    );
    let sphere = [
        bounds.center.x,
        bounds.center.y,
        bounds.center.z,
        bounds.radius,
    ];
    queue.write_buffer(&region.bounds, at * 16, bytemuck::cast_slice(&sphere));
}

impl Blocks {
    /// One renderer per planet, its rows' template: what material they draw with.
    pub(super) fn renderers(&self, frame: &Frame) -> Vec<MeshRenderer> {
        frame
            .placed
            .iter()
            .map(|at| MeshRenderer {
                material: at
                    .and_then(|at| frame.found.get(at))
                    .and_then(|f| f.planet.material),
                ..Default::default()
            })
            .collect()
    }

    /// Writes the rows that changed: a block shown, hidden or given another mesh, and every block
    /// of a planet that moved, turned or saw the origin move. Says where they were and are, for
    /// the shadow page cache.
    pub(crate) fn submit(
        &mut self,
        resources: &mut Resources,
        queue: &wgpu::Queue,
        placed: &[Option<usize>],
        found: &[Found],
    ) {
        let origin = WorldOrigin::get(resources);
        let Some(meshes) = resources.get_mut::<GpuMeshes>() else {
            return;
        };
        let Some(region) = meshes.region().cloned() else {
            return;
        };
        let lost = self.generation != Some(region.generation);
        if lost {
            self.generation = Some(region.generation);
            self.sent.clear();
            for id in self.arena.live() {
                describe(queue, &region, &self.arena, id);
            }
        }
        let poses: Vec<Option<Pose>> = placed
            .iter()
            .map(|at| at.and_then(|at| found.get(at)).map(|f| Pose::of(f, origin)))
            .collect();
        // A new region may hold rows the CPU wrote before it was reserved: every one is written.
        let rows = match lost {
            true => region.size.rows as usize,
            false => self.mesh.len().min(region.size.rows as usize),
        };
        self.sent.resize(rows, None);
        let mut moved = Vec::new();
        for d in 0..rows {
            let s = d / PARTS;
            let planet = self
                .key
                .get(s)
                .copied()
                .flatten()
                .map(|key| key.planet as usize);
            let pose = planet.and_then(|p| poses.get(p).copied().flatten());
            let shown = self.shown.get(s).copied().unwrap_or(false);
            let mesh = self.mesh.get(d).copied().flatten();
            let want = match (shown, planet, pose, mesh) {
                (true, Some(planet), Some(pose), Some(mesh)) => Some(Row {
                    mesh,
                    planet,
                    matrix: pose.place(self.origin[s]),
                }),
                _ => None,
            };
            if want == self.sent[d] && !lost {
                continue;
            }
            let was = std::mem::replace(&mut self.sent[d], want);
            moved.extend(was.and_then(|row| self.sphere(row)));
            moved.extend(want.and_then(|row| self.sphere(row)));
            let instance = match want {
                Some(row) => {
                    let mut instance = region
                        .templates
                        .get(row.planet)
                        .copied()
                        .unwrap_or_default();
                    instance.transform = row.matrix.to_cols_array_2d();
                    instance.mesh_id = row.mesh;
                    instance.tint = (d as u32).wrapping_mul(0x9e37_79b9);
                    instance
                }
                None => hidden(),
            };
            // Motion vectors: only a row that keeps its mesh moved; any other change is a cut.
            let previous = match (was, want) {
                (Some(was), Some(now)) if was.mesh == now.mesh => was.matrix,
                _ => Mat4::from_cols_array_2d(&instance.transform),
            };
            let at = d as u64;
            queue.write_buffer(
                &region.instances,
                at * size_of::<MeshInstance>() as u64,
                bytemuck::bytes_of(&instance),
            );
            queue.write_buffer(
                &region.previous,
                at * 64,
                bytemuck::cast_slice(&previous.to_cols_array()),
            );
        }
        meshes.moved(moved);
    }

    /// A row's bounds, relative to the world origin.
    fn sphere(&self, row: Row) -> Option<[f32; 4]> {
        let bounds = self.arena.bounds.get(row.mesh as usize)?;
        let (centre, radius) = bounds.transformed(row.matrix);
        Some([centre.x, centre.y, centre.z, radius])
    }
}

/// A row nothing shows: no layer, so every cull skips it, and the empty mesh.
fn hidden() -> MeshInstance {
    MeshInstance {
        flags: kooch_render::meshlet::INSTANCE_EMPTY,
        layers: 0,
        ..MeshInstance::new(Mat4::IDENTITY, EMPTY, 0)
    }
}
