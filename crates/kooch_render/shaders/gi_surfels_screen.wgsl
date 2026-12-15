// The screen's rays (#2151): what leaves the screen marches the terrain's SDF (#2155), else reads
// the sky.
fn ray_light(origin: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    let screen = screen_trace(origin, dir);
    if screen.w >= 0.0 {
        return screen.rgb;
    }
    let hit = terrain_trace(origin, dir, surfels.hardware.y, TERRAIN_STEPS);
    if hit.t < 0.0 {
        return screen.rgb;
    }
    let p = origin + dir * hit.t;
    return hit_light(p, hit.n, dir, terrain_albedo(hit.planet), terrain_lit(hit, p));
}

// Where a ray ends, for the "GI rays" view: 1 on screen, 3 the sunlit terrain, 4 the terrain in
// shadow, 0 the sky.
fn ray_kind(origin: vec3<f32>, dir: vec3<f32>) -> u32 {
    if screen_trace(origin, dir).w >= 0.0 {
        return 1u;
    }
    let hit = terrain_trace(origin, dir, surfels.hardware.y, TERRAIN_STEPS);
    if hit.t < 0.0 {
        return 0u;
    }
    return select(4u, 3u, terrain_lit(hit, origin + dir * hit.t));
}
