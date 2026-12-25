// A block as the generator's passes read it: to generate its tile, and to paint its meshes.
// Appended to int64.wgsl; needs `nodes`, `planets` and `levels`.

// Grid period of the altitude anchors. Mirrors `ANCHOR` in generate.wgsl.
const ANCHOR: i32 = 32;

// Mirrors `Job::new` in generate.rs, with the excess exact in integers.
fn job_of(x: u32, slot: u32) -> GenJob {
    let tag = nodes[x].tag;
    let p = planet_of(tag);
    let level = level_of(tag);
    let planet = planets[p];
    let row = levels[p * LEVELS + level];
    let index = nodes[x].cell * i32(BLOCK_SAMPLES) - vec3<i32>(1);
    let base = index & vec3<i32>(-ANCHOR);
    var excess: array<f32, 8>;
    for (var k = 0u; k < 8u; k++) {
        excess[k] = excess_at(base + octant(k) * ANCHOR, row.k_hi, row.k_lo, row.k_frac, row.voxel);
    }
    var job: GenJob;
    job.index = index;
    job.voxel = row.voxel;
    job.radius = planet.radius;
    job.slot = slot;
    job.planet = p;
    job.plane = select(0u, 1u, (planet.flags & P_PLANE) != 0u);
    job.excess = excess;
    job.fine = planet.voxel;
    job.first = planet.stamps_first;
    job.count = planet.stamps_count;
    job.level = level;
    return job;
}
