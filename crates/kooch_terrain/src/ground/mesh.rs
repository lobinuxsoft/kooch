//! Dual marching cubes of one block on the CPU, as `nets.wgsl` does it for a block whose neighbours
//! are all of its level: the same corners, the same sheets and vertices in f32, the same quads. Collision near a body is
//! level 0 all around it, so the seams to coarser leaves never arise.

use glam::Vec3;

use crate::TILE_SAMPLES;
use crate::dmc;

const TILE: usize = TILE_SAMPLES as usize;
/// Cells between the tile's samples; a cell's corners are samples `c..=c + 1`.
const CELLS: usize = TILE - 1;
const NONE: u32 = u32::MAX;

/// A block's ground as triangles, in metres from the block's corner (its sample 1).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct GroundMesh {
    pub vertices: Vec<Vec3>,
    pub indices: Vec<[u32; 3]>,
}

/// Meshes a tile of `TILE_SAMPLES³` samples, x fastest, in voxels as the atlas stores them.
pub fn mesh_block(samples: &[f32], voxel: f32) -> GroundMesh {
    let mut mesh = GroundMesh::default();
    if samples.len() != TILE * TILE * TILE {
        return mesh;
    }
    let at = |s: [usize; 3]| samples[s[0] + TILE * (s[1] + TILE * s[2])];
    let mut vertex = vec![NONE; CELLS * CELLS * CELLS];
    // Every sign-changing edge whose start is one of the block's samples (1..=16) gives a quad over
    // the four cells around it, so a neighbour of the same level emits the rest.
    for z in 1..=16 {
        for y in 1..=16 {
            for x in 1..=16 {
                let s = [x, y, z];
                for axis in 0..3 {
                    let mut e = s;
                    e[axis] += 1;
                    let (a, b) = (at(s), at(e));
                    if (a < 0.0) == (b < 0.0) {
                        continue;
                    }
                    let q = quad(s, axis).map(|c| {
                        let first = cell_vertex(c, &at, &mut vertex, &mut mesh, voxel);
                        let k = (0..3).fold(0, |k, a| k | ((s[a] - c[a]) << a));
                        first + dmc::sheet(dmc::TABLE[cell_case(c, &at)], dmc::edge(k, axis))
                    });
                    // Starting inside, the surface faces +axis; outside, the other way.
                    mesh.indices.extend(match a < 0.0 {
                        true => [[q[0], q[1], q[2]], [q[0], q[2], q[3]]],
                        false => [[q[0], q[2], q[1]], [q[0], q[3], q[2]]],
                    });
                }
            }
        }
    }
    mesh
}

/// The four cells around the edge from `s` along `axis`; u × v = axis.
fn quad(s: [usize; 3], axis: usize) -> [[usize; 3]; 4] {
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    let step = |c: [usize; 3], du: usize, dv: usize| {
        let mut c = c;
        c[u] -= du;
        c[v] -= dv;
        c
    };
    [step(s, 1, 1), step(s, 0, 1), s, step(s, 1, 0)]
}

fn corners(c: [usize; 3], at: &impl Fn([usize; 3]) -> f32) -> [f32; 8] {
    std::array::from_fn(|k| at([c[0] + (k & 1), c[1] + ((k >> 1) & 1), c[2] + (k >> 2)]))
}

fn cell_case(c: [usize; 3], at: &impl Fn([usize; 3]) -> f32) -> usize {
    dmc::case(corners(c, at))
}

/// The first of cell `c`'s vertices, one a sheet, placed the first time a quad reaches it.
fn cell_vertex(
    c: [usize; 3],
    at: &impl Fn([usize; 3]) -> f32,
    vertex: &mut [u32],
    mesh: &mut GroundMesh,
    voxel: f32,
) -> u32 {
    let i = c[0] + CELLS * (c[1] + CELLS * c[2]);
    if vertex[i] == NONE {
        let v = corners(c, at);
        let word = dmc::TABLE[dmc::case(v)];
        let cell = Vec3::new(c[0] as f32, c[1] as f32, c[2] as f32);
        vertex[i] = mesh.vertices.len() as u32;
        // Sample 1 is the block's corner.
        for sheet in 0..dmc::sheets(word).max(1) {
            mesh.vertices
                .push((cell + place(v, word, sheet) - Vec3::ONE) * voxel);
        }
    }
    vertex[i]
}

/// `place` in `nets.wgsl`, position only: the mean of the crossings of `sheet`.
fn place(v: [f32; 8], word: u32, sheet: u32) -> Vec3 {
    let (mut mass, mut count) = (Vec3::ZERO, 0.0_f32);
    for k in 0..8 {
        for axis in 0..3 {
            let bit = 1 << axis;
            if k & bit != 0 {
                continue;
            }
            let (a, b) = (v[k], v[k | bit]);
            if (a < 0.0) == (b < 0.0) || dmc::sheet(word, dmc::edge(k, axis)) != sheet {
                continue;
            }
            let mut p = Vec3::new((k & 1) as f32, ((k >> 1) & 1) as f32, (k >> 2) as f32);
            p[axis] = a / (a - b);
            mass += p;
            count += 1.0;
        }
    }
    match count > 0.0 {
        true => mass / count,
        false => Vec3::splat(0.5),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A flat ground at `height` voxels above sample 0, across the whole tile.
    fn flat(height: f32) -> Vec<f32> {
        (0..TILE * TILE * TILE)
            .map(|i| (i / (TILE * TILE)) as f32 - height)
            .collect()
    }

    #[test]
    fn flat_ground_lies_flat() {
        let mesh = mesh_block(&flat(8.4), 0.5);
        // 16 × 16 z-edges cross, one quad each.
        assert_eq!(mesh.indices.len(), 2 * 16 * 16);
        for p in &mesh.vertices {
            assert!((p.z - (8.4 - 1.0) * 0.5).abs() < 1e-4, "{p}");
        }
    }

    #[test]
    fn air_meshes_nothing() {
        assert!(
            mesh_block(&vec![1.0; TILE * TILE * TILE], 0.5)
                .indices
                .is_empty()
        );
    }
}
