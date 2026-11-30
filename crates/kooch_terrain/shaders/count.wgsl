// Planet meshing, first pass (#313): what each block's mesh will take of the pool, so its ranges
// can be reserved before the write pass fills them. Appended to nets.wgsl.

struct CountJob {
    slot: u32,
    near: Near,
    part: u32,
    _pad: u32,
}

@group(0) @binding(1) var<storage, read> jobs: array<CountJob>;
// Per block: vertices, meshlets, meshlet vertices, triangle bytes, each region's cuts, then which
// of its children and itself may hold surface.
@group(0) @binding(2) var<storage, read_write> counts: array<u32>;

const COUNT_WORDS: u32 = 21u;
// How near, in voxels, a sample proves surface may pass between samples: half a cell's diagonal,
// with GDVoxelTerrain's 1.75 for generators steeper than a distance (#2073).
const MARGIN: f32 = 1.52;
// The block's samples, 1 to 17, and each child's half of them.
const SPAN: u32 = 17u;

var<workgroup> totals: array<atomic<u32>, 4>;
// Per region, children 0..8 then the block itself (bit 8): a sample near the surface, one inside,
// one outside.
var<workgroup> nears: atomic<u32>;
var<workgroup> insides: atomic<u32>;
var<workgroup> outsides: atomic<u32>;
// Per cell, whether it holds two sheets or more (#2073): 5832 bits.
var<workgroup> multi: array<atomic<u32>, 183>;

fn is_multi(i: u32) -> bool {
    return ((atomicLoad(&multi[i >> 5u]) >> (i & 31u)) & 1u) != 0u;
}

@compute @workgroup_size(256)
fn count_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let block = wid.x;
    if (lid == 0u) {
        corner = tile_corner(jobs[block].slot);
        load_near(jobs[block].near);
        part = jobs[block].part;
    }
    if (lid < 4u) {
        atomicStore(&totals[lid], 0u);
    }
    if (lid == 0u) {
        atomicStore(&nears, 0u);
        atomicStore(&insides, 0u);
        atomicStore(&outsides, 0u);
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
        if (has_vertex(cell_of(i))) {
            let n = cell_sheets(cell_of(i));
            atomicAdd(&totals[0], n);
            if (n > 1u) {
                atomicOr(&multi[i >> 5u], 1u << (i & 31u));
            }
        }
    }
    for (var i = lid; i < SPAN * SPAN * SPAN; i += WORKGROUP) {
        let s = vec3<u32>(i % SPAN, (i / SPAN) % SPAN, i / (SPAN * SPAN)) + vec3<u32>(1u);
        let v = own(s);
        let regions = regions_of(s);
        if (abs(v) < MARGIN) {
            atomicOr(&nears, regions);
        }
        if (v < 0.0) {
            atomicOr(&insides, regions);
        } else {
            atomicOr(&outsides, regions);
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
        let crossed = atomicLoad(&insides) & atomicLoad(&outsides);
        counts[block * COUNT_WORDS + 20u] = atomicLoad(&nears) | crossed;
    }
}

// The children whose samples `s` is one of, and the block (bit 8). Sample 9 is in both halves.
fn regions_of(s: vec3<u32>) -> u32 {
    var out = 1u << 8u;
    for (var child = 0u; child < 8u; child++) {
        var inside = true;
        for (var a = 0u; a < 3u; a++) {
            let high = ((child >> a) & 1u) != 0u;
            inside = inside && select(s[a] <= 9u, s[a] >= 9u, high);
        }
        out |= select(0u, 1u << child, inside);
    }
    return out;
}
