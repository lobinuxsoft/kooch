// A block as the generator's passes read it: to generate its tile, and to paint its meshes.
// Needs `nodes`, `planets` and `levels`.

// Mirrors `UNIT_LEVELS` in generate.rs.
const UNIT_LEVELS: u32 = 12u;

// Mirrors `Job::new` in generate.rs.
fn job_of(x: u32, slot: u32) -> GenJob {
    let tag = nodes[x].tag;
    let p = planet_of(tag);
    let level = level_of(tag);
    let planet = planets[p];
    let unit = levels[p * LEVELS + level - min(level, UNIT_LEVELS)];
    let index = nodes[x].cell * i32(BLOCK_SAMPLES) - vec3<i32>(1);
    var job: GenJob;
    job.index = index;
    job.voxel = levels[p * LEVELS + level].voxel;
    job.radius = planet.radius;
    job.slot = slot;
    job.planet = p;
    job.plane = select(0u, 1u, (planet.flags & P_PLANE) != 0u);
    job.square = vec2<u32>(unit.k_lo, unit.k_hi);
    job.square_rest = unit.k_frac;
    job.unit = unit.voxel;
    job.fine = planet.voxel;
    job.first = planet.stamps_first;
    job.count = planet.stamps_count;
    job.level = level;
    return job;
}
