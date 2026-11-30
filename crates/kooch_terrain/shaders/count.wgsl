// Planet meshing, first pass (#313): what each block's mesh will take of the pool, so its ranges
// can be reserved before the write pass fills them. Appended to nets.wgsl.

struct CountJob {
    slot: u32,
    near: Near,
    part: u32,
    _pad: u32,
}

@group(0) @binding(1) var<storage, read> jobs: array<CountJob>;
// Per block: vertices, meshlets, meshlet vertices, triangle bytes, then each region's cuts.
@group(0) @binding(2) var<storage, read_write> counts: array<u32>;

const COUNT_WORDS: u32 = 20u;

var<workgroup> totals: array<atomic<u32>, 4>;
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
}
