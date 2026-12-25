// The sun's virtual shadow pages (#866), read as `inti_pages.wgsl` reads them: a ray's hit is
// shadowed by what the screen's shadow holds, not by a march cut at `gi_hardware_reach` (#2166).
@group(0) @binding(33) var<uniform> gi_pages: PageRaster;
@group(0) @binding(34) var<storage, read> gi_page_slots: array<u32>;
@group(0) @binding(35) var gi_page_atlas: texture_depth_2d_array;

// Texels of depth a surface may climb inside one of its own.
const GI_PAGE_SLOPE: f32 = 4.0;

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

// How far over `p`, along the sun's line, the first thing the sun meets there lies: metres, and in y
// a texel's width there. y is 0 where no page holds `p`. As `inti_page_read`.
fn gi_page_above(p: vec3<f32>, basis: mat3x3<f32>) -> vec2<f32> {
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
        let stored = textureLoad(gi_page_atlas, at, i32(place.z), 0);
        return vec2<f32>((stored - mine) * 2.0 * span, rect.z / f32(page_texels));
    }
    return vec2<f32>(0.0);
}

// Whether the pages let the sun reach `p`: 1 lit, 0 shadowed, -1 when none holds it. One read and no
// march: every point of the sun's line falls on the same texel. What lies nearer than `slack` metres
// or the texel's own slope is left to the ray the caller sends.
fn gi_page_sun(p: vec3<f32>, slack: f32) -> f32 {
    if !(ray_frame.hardware.w > 0.5) || !(gi_pages.sun.w > 0.5) {
        return -1.0;
    }
    let above = gi_page_above(p, sun_frame(gi_pages.sun.xyz, gi_pages.anchor, gi_pages.whole));
    if !(above.y > 0.0) {
        return -1.0;
    }
    return select(1.0, 0.0, above.x > slack + above.y * GI_PAGE_SLOPE);
}
