// Hardware rays (#2152, #2166): the scene's acceleration structure and the terrain's field, the
// nearer wins, as webgiya's BVH.

@group(0) @binding(19) var scene_bvh: acceleration_structure<vertex_return>;

// `mask_of` in `gi/rays.rs`: every mesh but those that are lamps themselves (#2208).
const LAMP_MASK: u32 = 1u;
// `INSTANCE_EMITS_LIGHT` in scene.rs.
const ROW_EMITS_LIGHT: u32 = 64u;

fn row_material(row: u32) -> u32 {
    if row >= arrayLength(&instances) {
        return 0xffffffffu;
    }
    return instances[row].material_id;
}

fn row_is_lamp(row: u32) -> bool {
    return row < arrayLength(&instances) && (instances[row].flags & ROW_EMITS_LIGHT) != 0u;
}

// The nearest thing a ray meets, or whether any blocks a shadow's. The one ray query of the module:
// each takes a stack of its own in workgroup memory, and that caps how many rays run at once.
fn ray_hit(ray: Ray) -> RayHit {
    var q: ray_query<vertex_return>;
    let flags = select(0u, RAY_FLAG_TERMINATE_ON_FIRST_HIT, ray.shadow) | RAY_FLAG_FORCE_OPAQUE;
    let mask = select(0xffu, LAMP_MASK, ray.past_lamps);
    rayQueryInitialize(&q, scene_bvh, RayDesc(flags, mask, 0.0, ray.reach, ray.origin, ray.dir));
    // Once: with every triangle opaque no candidate comes back.
    rayQueryProceed(&q);
    let hit = rayQueryGetCommittedIntersection(&q);
    let met = hit.kind == RAY_QUERY_INTERSECTION_TRIANGLE;
    if met && ray.shadow {
        return ray_met(hit.t);
    }
    var ground = TerrainHit(-1.0, vec3<f32>(0.0), 0u);
    if ray.ground {
        ground = terrain_trace(ray.origin, ray.dir, select(ray.reach, hit.t, met));
    }
    if ray.shadow || (!met && ground.t < 0.0) {
        return ray_met(ground.t);
    }
    if ground.t >= 0.0 {
        return terrain_surface(ground, ray.dir);
    }
    let v = getCommittedHitVertexPositions(&q);
    let a = hit.object_to_world * vec4<f32>(v[0], 1.0);
    let b = hit.object_to_world * vec4<f32>(v[1], 1.0);
    let c = hit.object_to_world * vec4<f32>(v[2], 1.0);
    let row = hit.instance_custom_data;
    let n = normalize(cross(b - a, c - a));
    return RayHit(hit.t, n, row_material(row), GI_SHADOW_BIAS, row_is_lamp(row));
}
