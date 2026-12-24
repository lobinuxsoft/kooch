
// Hardware rays (#2152, #2166): the scene's acceleration structure and the terrain's field, the
// nearer wins, as webgiya's BVH.

@group(0) @binding(19) var scene_bvh: acceleration_structure<vertex_return>;

fn sun_visible(p: vec3<f32>) -> bool {
    var q: ray_query<vertex_return>;
    let flags = RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_FORCE_OPAQUE;
    let toward = -ray_frame.sun.xyz;
    rayQueryInitialize(&q, scene_bvh, RayDesc(flags, 0xffu, 0.0, ray_frame.hardware.y, p, toward));
    rayQueryProceed(&q);
    return rayQueryGetCommittedIntersection(&q).kind == RAY_QUERY_INTERSECTION_NONE;
}

// `mask_of` in `gi/rays.rs`: every mesh but those that are lamps themselves (#2208).
const LAMP_MASK: u32 = 1u;
// `INSTANCE_EMITS_LIGHT` in scene.rs.
const ROW_EMITS_LIGHT: u32 = 64u;

// Whether nothing stands between a surface and a lamp.
fn lamp_visible(p: vec3<f32>, toward: vec3<f32>, reach: f32) -> bool {
    var q: ray_query<vertex_return>;
    let flags = RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_FORCE_OPAQUE;
    rayQueryInitialize(&q, scene_bvh, RayDesc(flags, LAMP_MASK, 0.0, reach, p, toward));
    rayQueryProceed(&q);
    return rayQueryGetCommittedIntersection(&q).kind == RAY_QUERY_INTERSECTION_NONE
        && terrain_trace(p, toward, reach, TERRAIN_SHADOW_STEPS).t < 0.0;
}

fn row_material(row: u32) -> u32 {
    if row >= arrayLength(&instances) {
        return 0xffffffffu;
    }
    return instances[row].material_id;
}

fn row_is_lamp(row: u32) -> bool {
    return row < arrayLength(&instances) && (instances[row].flags & ROW_EMITS_LIGHT) != 0u;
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

// The light a ray brings back, and in w how far it went, negative on a miss.
fn ray_light_to(origin: vec3<f32>, dir: vec3<f32>, limit: f32) -> vec4<f32> {
    let scene = tlas_hit(origin, dir, limit);
    let reach = select(limit, scene.t, scene.t >= 0.0);
    let ground = terrain_trace(origin, dir, reach, TERRAIN_STEPS);
    if ground.t >= 0.0 {
        let p = origin + dir * ground.t;
        let sunlit = terrain_lit(ground, p) && sun_visible(p + ground.n * ground.voxel);
        let hit = RayHit(p, ground.n, terrain_material(ground.planet), ground.voxel, sunlit, false);
        return vec4<f32>(hit_light(hit, dir), ground.t);
    }
    if scene.t < 0.0 {
        return vec4<f32>(sky_radiance(dir), -1.0);
    }
    let p = origin + dir * scene.t;
    var face = scene.n;
    if !(dot(face, dir) < 0.0) {
        face = -face;
    }
    let lift = p + face * GI_SHADOW_BIAS;
    let sunlit = sun_visible(lift) && terrain_sunlit(lift);
    let hit = RayHit(
        p, scene.n, row_material(scene.row), GI_SHADOW_BIAS, sunlit, row_is_lamp(scene.row));
    return vec4<f32>(hit_light(hit, dir), scene.t);
}
