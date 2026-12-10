// mesh_grid.wgsl — the cull's survivor count as a mesh dispatch grid (#2134): rows of `MESH_ROW`,
// then the count itself, which the mesh shaders bound their last row with.

// Mirrors `MESH_ROW` in `mesh_walk.wgsl`.
const MESH_ROW: u32 = 65535u;

@group(0) @binding(0) var<storage, read> count: array<u32>;
@group(0) @binding(1) var<storage, read_write> grid: array<u32>;

@compute @workgroup_size(1)
fn cs_mesh_grid() {
    let n = count[0];
    grid[0] = min(n, MESH_ROW);
    grid[1] = (n + MESH_ROW - 1u) / MESH_ROW;
    grid[2] = 1u;
    grid[3] = n;
}
