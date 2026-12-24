// Rays without ray queries (#2151, #2166): only the terrain's field stands in for webgiya's BVH, so
// a mesh is invisible to them and the sky shows through it.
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
