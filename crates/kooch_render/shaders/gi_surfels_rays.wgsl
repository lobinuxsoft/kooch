
// Hardware rays (#2152), after Wicked's surfel ray path: the screen's march first, which sees the
// frame's real textures and lights; what leaves the screen asks the scene's acceleration structure.
// An off-screen hit is lit by the surfels there (the bounce) and the sun through a shadow ray, times
// the material's base colour.

@group(0) @binding(19) var scene_bvh: acceleration_structure<vertex_return>;

fn sun_visible(p: vec3<f32>) -> bool {
    var q: ray_query<vertex_return>;
    let flags = RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_FORCE_OPAQUE;
    let toward = -surfels.sun.xyz;
    rayQueryInitialize(&q, scene_bvh, RayDesc(flags, 0xffu, 0.0, surfels.hardware.y, p, toward));
    rayQueryProceed(&q);
    return rayQueryGetCommittedIntersection(&q).kind == RAY_QUERY_INTERSECTION_NONE;
}

fn base_color(row: u32) -> vec3<f32> {
    if row >= arrayLength(&instances) {
        return vec3<f32>(0.5);
    }
    return material_albedo(instances[row].material_id);
}

struct TlasHit {
    // Negative on a miss.
    t: f32,
    row: u32,
    n: vec3<f32>,
}

// The scene's nearest hit within reach.
fn tlas_hit(origin: vec3<f32>, dir: vec3<f32>, reach: f32) -> TlasHit {
    var q: ray_query<vertex_return>;
    rayQueryInitialize(&q, scene_bvh, RayDesc(RAY_FLAG_FORCE_OPAQUE, 0xffu, 0.0, reach, origin, dir));
    while rayQueryProceed(&q) {}
    let hit = rayQueryGetCommittedIntersection(&q);
    if hit.kind != RAY_QUERY_INTERSECTION_TRIANGLE {
        return TlasHit(-1.0, 0u, vec3<f32>(0.0));
    }
    let v = getCommittedHitVertexPositions(&q);
    let a = hit.object_to_world * vec4<f32>(v[0], 1.0);
    let b = hit.object_to_world * vec4<f32>(v[1], 1.0);
    let c = hit.object_to_world * vec4<f32>(v[2], 1.0);
    return TlasHit(hit.t, hit.instance_custom_data, normalize(cross(b - a, c - a)));
}

// Where a ray ends, for the "GI rays" view: 1 on screen, 2 in the TLAS, 3 the terrain, 0 the sky.
fn ray_kind(origin: vec3<f32>, dir: vec3<f32>) -> u32 {
    if screen_trace(origin, dir).w >= 0.0 {
        return 1u;
    }
    let scene = tlas_hit(origin, dir, surfels.hardware.y);
    let reach = select(surfels.hardware.y, scene.t, scene.t >= 0.0);
    let ground = terrain_trace(origin, dir, reach, TERRAIN_STEPS);
    if ground.t >= 0.0 {
        let p = origin + dir * ground.t;
        let sunlit = terrain_lit(ground, p) && sun_visible(p + ground.n * ground.voxel);
        return select(4u, 3u, sunlit);
    }
    return select(0u, 2u, scene.t >= 0.0);
}

fn ray_light(origin: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    let screen = screen_trace(origin, dir);
    if screen.w >= 0.0 {
        return screen.rgb;
    }
    let scene = tlas_hit(origin, dir, surfels.hardware.y);
    let reach = select(surfels.hardware.y, scene.t, scene.t >= 0.0);
    let ground = terrain_trace(origin, dir, reach, TERRAIN_STEPS);
    if ground.t >= 0.0 {
        let p = origin + dir * ground.t;
        let sunlit = terrain_lit(ground, p) && sun_visible(p + ground.n * ground.voxel);
        return hit_light(p, ground.n, dir, terrain_albedo(ground.planet), sunlit);
    }
    if scene.t < 0.0 {
        return sky_radiance(dir);
    }
    let p = origin + dir * scene.t;
    var face = scene.n;
    if !(dot(face, dir) < 0.0) {
        face = -face;
    }
    let lift = p + face * SURFEL_SHADOW_BIAS;
    let sunlit = sun_visible(lift) && terrain_sunlit(lift);
    return hit_light(p, scene.n, dir, base_color(scene.row), sunlit);
}
