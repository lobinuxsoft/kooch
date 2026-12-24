// Rays without ray queries (#2151, #2166): only the terrain's field stands in for webgiya's BVH, so
// a mesh is invisible to them and the sky shows through it.
fn ray_light(origin: vec3<f32>, dir: vec3<f32>) -> vec4<f32> {
    return ray_light_to(origin, dir, surfels.hardware.y);
}

// `ray_light` within `reach` metres: a cascade's interval (#2178).
fn ray_light_to(origin: vec3<f32>, dir: vec3<f32>, reach: f32) -> vec4<f32> {
    let hit = terrain_trace(origin, dir, reach, TERRAIN_STEPS);
    if hit.t < 0.0 {
        return vec4<f32>(sky_radiance(dir), -1.0);
    }
    let p = origin + dir * hit.t;
    let ground = RayHit(p, hit.n, terrain_material(hit.planet), hit.voxel, terrain_lit(hit, p), false);
    return vec4<f32>(hit_light(ground, dir), hit.t);
}

// Whether no terrain stands between a surface and a lamp.
fn lamp_visible(p: vec3<f32>, toward: vec3<f32>, reach: f32) -> bool {
    return terrain_trace(p, toward, reach, TERRAIN_SHADOW_STEPS).t < 0.0;
}

// Where a ray ends, for the "GI rays" view: 3 the sunlit terrain, 4 the terrain in shadow, 5 the
// terrain within two texels of the start, 0 the sky.
fn ray_kind(origin: vec3<f32>, dir: vec3<f32>) -> u32 {
    let hit = terrain_trace(origin, dir, surfels.hardware.y, TERRAIN_STEPS);
    if hit.t < 0.0 {
        return 0u;
    }
    if hit.t < 2.0 * hit.voxel {
        return 5u;
    }
    return select(4u, 3u, terrain_lit(hit, origin + dir * hit.t));
}
