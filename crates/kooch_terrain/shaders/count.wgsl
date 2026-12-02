// Planet meshing, first pass (#313): what each block's mesh will take of the pool, so its ranges
// can be reserved before the write pass fills them. Appended to nets.wgsl.

struct CountJob {
    slot: u32,
    near: Near,
    part: u32,
    _pad: u32,
}

@group(0) @binding(1) var<storage, read> jobs: array<CountJob>;
// Per block: vertices, meshlets, meshlet vertices, triangle bytes, each region's cuts, which of its
// children and itself may hold surface, then its 64 grandchildren and 512 great-grandchildren.
@group(0) @binding(2) var<storage, read_write> counts: array<u32>;
@group(0) @binding(10) var<storage, read> slice: Slice;

const COUNT_WORDS: u32 = 39u;
// How near, in voxels, a sample proves surface may pass between samples: half a cell's diagonal,
// with GDVoxelTerrain's 1.75 for generators steeper than a distance (#2073).
const MARGIN: f32 = 1.52;
// Great-grandchildren, each a 2-cell eighth of the tile on every axis (#2076).
const GREATS: u32 = 512u;

var<workgroup> totals: array<atomic<u32>, 4>;
// Per great-grandchild, by hierarchical index (child · 64 + grandchild · 8 + its own octant): a
// sample near the surface, one inside, one outside.
var<workgroup> nears: array<atomic<u32>, 16>;
var<workgroup> insides: array<atomic<u32>, 16>;
var<workgroup> outsides: array<atomic<u32>, 16>;
// Per cell, whether it holds two sheets or more (#2073): 5832 bits.
var<workgroup> multi: array<atomic<u32>, 183>;

fn is_multi(i: u32) -> bool {
    return ((atomicLoad(&multi[i >> 5u]) >> (i & 31u)) & 1u) != 0u;
}

@compute @workgroup_size(256)
fn count_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let k = flat_group(wid, groups);
    if (k >= slice.count) {
        return;
    }
    let block = slice.first + k;
    if (lid == 0u) {
        corner = tile_corner(jobs[block].slot);
        load_near(jobs[block].near);
        part = jobs[block].part;
    }
    if (lid < 4u) {
        atomicStore(&totals[lid], 0u);
    }
    if (lid < 16u) {
        atomicStore(&nears[lid], 0u);
        atomicStore(&insides[lid], 0u);
        atomicStore(&outsides[lid], 0u);
    }
    for (var w = lid; w < 183u; w += WORKGROUP) {
        atomicStore(&multi[w], 0u);
    }
    clear_edges(lid);
    workgroupBarrier();
    mark_edges(lid);
    workgroupBarrier();
    mark_bricks(lid);
    workgroupBarrier();
    for (var i = lid; i < CELL_COUNT; i += WORKGROUP) {
        let n = vertex_sheets(cell_of(i));
        if (n > 0u) {
            atomicAdd(&totals[0], n);
            if (n > 1u) {
                atomicOr(&multi[i >> 5u], 1u << (i & 31u));
            }
        }
    }
    // A region at a time, its whole cells' corners: no atomic per sample.
    for (var r = lid; r < GREATS; r += WORKGROUP) {
        let first = vec3<u32>(1u) + 2u * eighth(r);
        var near = false;
        var inside = false;
        var outside = false;
        for (var i = 0u; i < 27u; i++) {
            let v = own(first + vec3<u32>(i % 3u, (i / 3u) % 3u, i / 9u));
            near = near || abs(v) < MARGIN;
            inside = inside || v < 0.0;
            outside = outside || !(v < 0.0);
        }
        let bit = 1u << (r & 31u);
        if (near) {
            atomicOr(&nears[r >> 5u], bit);
        }
        if (inside) {
            atomicOr(&insides[r >> 5u], bit);
        }
        if (outside) {
            atomicOr(&outsides[r >> 5u], bit);
        }
    }
    workgroupBarrier();
    if (lid < REGIONS) {
        var cuts = vec2<u32>(0u);
        let p = plan(lid, &cuts);
        atomicAdd(&totals[1], p.meshlets);
        atomicAdd(&totals[2], p.vertices);
        atomicAdd(&totals[3], p.bytes);
        if (lid < INNER) {
            counts[block * COUNT_WORDS + 4u + 2u * lid] = cuts.x;
            counts[block * COUNT_WORDS + 5u + 2u * lid] = cuts.y;
        }
    }
    workgroupBarrier();
    if (lid < 4u) {
        counts[block * COUNT_WORDS + lid] = atomicLoad(&totals[lid]);
    }
    if (lid == 0u) {
        write_surface(block);
    }
}

// Where great-grandchild `r` starts, in 2-cell eighths of the tile: each level's octant bit per axis.
fn eighth(r: u32) -> vec3<u32> {
    var e = vec3<u32>(0u);
    for (var a = 0u; a < 3u; a++) {
        e[a] = 4u * ((r >> (6u + a)) & 1u) + 2u * ((r >> (3u + a)) & 1u) + ((r >> a) & 1u);
    }
    return e;
}

// Bit j: whether byte j of `v` has a bit set. A level's region is the next finer one's byte.
fn bytes_any(v: u32) -> u32 {
    var out = 0u;
    for (var j = 0u; j < 4u; j++) {
        out |= select(0u, 1u << j, ((v >> (8u * j)) & 0xffu) != 0u);
    }
    return out;
}

// Surface where a sample is near it, or where one is inside and another outside.
fn holds(near: u32, inside: u32, outside: u32) -> u32 {
    return near | (inside & outside);
}

// Word 20: children 0..8 and the block (bit 8); 21-22 the grandchildren; 23-38 the great ones.
fn write_surface(block: u32) {
    let base = block * COUNT_WORDS;
    var grand = array<vec3<u32>, 2>(vec3<u32>(0u), vec3<u32>(0u));
    for (var w = 0u; w < 16u; w++) {
        let n = atomicLoad(&nears[w]);
        let i = atomicLoad(&insides[w]);
        let o = atomicLoad(&outsides[w]);
        counts[base + 23u + w] = holds(n, i, o);
        let shift = 4u * (w & 7u);
        grand[w >> 3u] |= vec3<u32>(bytes_any(n), bytes_any(i), bytes_any(o)) << vec3<u32>(shift);
    }
    var child = vec3<u32>(0u);
    for (var k = 0u; k < 2u; k++) {
        counts[base + 21u + k] = holds(grand[k].x, grand[k].y, grand[k].z);
        child |= vec3<u32>(bytes_any(grand[k].x), bytes_any(grand[k].y), bytes_any(grand[k].z))
            << vec3<u32>(4u * k);
    }
    let children = holds(child.x, child.y, child.z);
    let whole = holds(u32(child.x != 0u), u32(child.y != 0u), u32(child.z != 0u));
    counts[base + 20u] = children | (whole << 8u);
}
