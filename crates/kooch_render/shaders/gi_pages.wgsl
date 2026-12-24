// The sun's virtual shadow pages (#866), read as `inti_pages.wgsl` reads them: a ray's hit is
// shadowed by what the screen's shadow holds, not by a march cut at `gi_hardware_reach` (#2166).
@group(0) @binding(33) var<uniform> gi_pages: PageRaster;
@group(0) @binding(34) var<storage, read> gi_page_slots: array<u32>;
@group(0) @binding(35) var gi_page_atlas: texture_depth_2d_array;

const GI_PAGE_STEPS: u32 = 8u;

// As `inti_page_lookup`: a page with no content yet is a miss, so the walk climbs.
fn gi_page_lookup(page: u32) -> u32 {
    if page >= gi_pages.pool.x {
        return PAGE_MISS;
    }
    let stored = gi_page_slots[page * PAGE_READ + PAGE_SLOT];
    if stored == PAGE_ABSENT || gi_page_slots[page * PAGE_READ + PAGE_STAMP] == 0u {
        return PAGE_MISS;
    }
    return stored - 1u;
}

// As `inti_page_read`: x the stored depth, y `p`'s in the same encoding, z 1 when a page holds `p`.
fn gi_page_read(p: vec3<f32>, basis: mat3x3<f32>) -> vec3<f32> {
    let base = gi_pages.world.x;
    let side = gi_pages.space.z;
    let page_texels = gi_pages.pool.w;
    var level = sun_level(sun_reach(p, gi_pages.eye.xyz), base, side);
    // As inti: jump by `cs_lod_offsets`' hint to the first readable level; the walk stays for stale
    // hints. Without it every march step climbed the empty fine levels (#2169).
    let floor_cell = sun_cell(p, gi_pages.eye.xyz, basis, base, side, level);
    let floor_page = gi_pages.views.x * gi_pages.views.y
        + gi_pages.space.w * gi_pages.space.x
        + level * side * side
        + floor_cell.y * side
        + floor_cell.x;
    if floor_page < gi_pages.pool.x {
        let hint = gi_page_slots[floor_page * PAGE_READ + PAGE_LOD];
        if hint != PAGE_NO_LOD && level + hint < gi_pages.chain.x {
            level = level + hint;
        }
    }
    for (; level < gi_pages.chain.x; level = level + 1u) {
        let along = dot(p - gi_pages.eye.xyz, basis[2])
            + sun_drift(gi_pages.eye.xyz, basis, base, side, level);
        let span = sun_span(gi_pages.world.y, base, level);
        let mine = 1.0 - (along + span) / (2.0 * span);
        let cell = sun_cell(p, gi_pages.eye.xyz, basis, base, side, level);
        let page = gi_pages.views.x * gi_pages.views.y
            + gi_pages.space.w * gi_pages.space.x
            + level * side * side
            + cell.y * side
            + cell.x;
        let slot = gi_page_lookup(page);
        if slot == PAGE_MISS {
            continue;
        }
        let rect = sun_page_rect(level, cell, gi_pages.eye.xyz, basis, base, side);
        let within = (sun_plane(p, basis) - rect.xy) / rect.z + vec2<f32>(0.5);
        let place = page_place(slot, gi_pages.views.z, gi_pages.pool.z, page_texels);
        let texel = clamp(
            floor(within * f32(page_texels)),
            vec2<f32>(0.0),
            vec2<f32>(f32(page_texels) - 1.0),
        );
        let at = vec2<i32>(vec2<f32>(place.xy) + texel);
        return vec3<f32>(textureLoad(gi_page_atlas, at, i32(place.z), 0), mine, 1.0);
    }
    return vec3<f32>(0.0);
}

// Whether the pages let the sun reach `p`: 1 lit, 0 shadowed, -1 when no page covers the way. One
// ray of `inti_page_march`, as the probes blur a hit's light anyway.
fn gi_page_sun(p: vec3<f32>) -> f32 {
    if !(ray_frame.hardware.w > 0.5) || !(gi_pages.sun.w > 0.5) {
        return -1.0;
    }
    let basis = sun_frame(gi_pages.sun.xyz, gi_pages.anchor, gi_pages.whole);
    let base = gi_pages.world.x;
    let level = sun_level(sun_reach(p, gi_pages.eye.xyz), base, gi_pages.space.z);
    let reach = base * exp2(f32(level));
    var previous = -1.0;
    var seen = false;
    for (var i = 1u; i <= GI_PAGE_STEPS; i = i + 1u) {
        // Quadratic, as inti's: dense near the hit, where a contact shadow lives.
        let f = f32(i) / f32(GI_PAGE_STEPS);
        let read = gi_page_read(p - basis[2] * (f * f * reach), basis);
        if read.z == 0.0 {
            continue;
        }
        seen = true;
        // Reversed-Z, with inti's tolerance from the ray's own depth change.
        if previous >= 0.0 && read.x - read.y > abs(read.y - previous) * 1.05 {
            return 0.0;
        }
        previous = read.y;
    }
    return select(-1.0, 1.0, seen);
}
