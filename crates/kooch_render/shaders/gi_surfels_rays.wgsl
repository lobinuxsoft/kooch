
// Hardware rays (#2152), after Wicked's surfel ray path: the screen's march first, which sees the
// frame's real textures and lights; what leaves the screen asks the scene's acceleration structure.
// An off-screen hit is lit by the surfels there (the bounce) and the sun through a shadow ray, times
// the material's base colour.

// Mirrors `MaterialParams`: the base colour, then 128 bytes this pass does not read.
struct SurfelMaterial {
    base_color: vec4<f32>,
    rest: array<vec4<f32>, 8>,
}

@group(0) @binding(19) var scene_bvh: acceleration_structure<vertex_return>;
@group(0) @binding(20) var<storage, read> materials: array<SurfelMaterial>;
// The row each terrain BLAS triangle came from (#2155).
@group(0) @binding(21) var<storage, read> terrain_rows: array<u32>;

// The terrain BLAS's custom data. Mirrors `TERRAIN_HIT` in gi/rays.rs.
const SURFEL_TERRAIN_HIT: u32 = 0xffffffu;

// Off the surface a shadow ray starts, against hitting its own triangle.
const SURFEL_SHADOW_BIAS: f32 = 0.02;
// A hit on screen this close to the depth there, relative to the distance, is the drawn surface.
const SURFEL_SAME_SURFACE: f32 = 0.02;

fn sun_visible(p: vec3<f32>) -> bool {
    var q: ray_query<vertex_return>;
    let flags = RAY_FLAG_TERMINATE_ON_FIRST_HIT | RAY_FLAG_FORCE_OPAQUE;
    let toward = -surfels.sun.xyz;
    rayQueryInitialize(&q, scene_bvh, RayDesc(flags, 0xffu, 0.0, surfels.hardware.y, p, toward));
    rayQueryProceed(&q);
    return rayQueryGetCommittedIntersection(&q).kind == RAY_QUERY_INTERSECTION_NONE;
}

// The shading's own radiance when `p` is the surface drawn under it.
fn drawn_at(p: vec3<f32>, dir: vec3<f32>) -> vec4<f32> {
    let uv = clip_uv(surfels.clip_from_world, p);
    if !in_frame(uv) {
        return vec4<f32>(0.0);
    }
    let pixel = min(vec2<u32>(uv.xy * vec2<f32>(surfels.size.xy)), surfels.size.xy - vec2<u32>(1u));
    let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
    if !(depth > 0.0) {
        return vec4<f32>(0.0);
    }
    let surface = world_at(pixel, depth);
    let far = distance(p, surfels.eye.xyz);
    if !(abs(distance(surface, surfels.eye.xyz) - far) <= far * SURFEL_SAME_SURFACE) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(radiance_at(surface, dir), 1.0);
}

fn base_color(row: u32) -> vec3<f32> {
    if row >= arrayLength(&instances) {
        return vec3<f32>(0.5);
    }
    let id = instances[row].material_id;
    if id >= arrayLength(&materials) {
        return vec3<f32>(0.5);
    }
    return saturate(materials[id].base_color.rgb);
}

// Where a ray ends, for the "GI rays" view: 1 on screen, 2 in the TLAS, 0 the sky.
fn ray_kind(origin: vec3<f32>, dir: vec3<f32>) -> u32 {
    if screen_trace(origin, dir).w >= 0.0 {
        return 1u;
    }
    var q: ray_query<vertex_return>;
    rayQueryInitialize(
        &q,
        scene_bvh,
        RayDesc(RAY_FLAG_FORCE_OPAQUE, 0xffu, 0.0, surfels.hardware.y, origin, dir),
    );
    while rayQueryProceed(&q) {}
    return select(0u, 2u, rayQueryGetCommittedIntersection(&q).kind == RAY_QUERY_INTERSECTION_TRIANGLE);
}

fn ray_light(origin: vec3<f32>, dir: vec3<f32>) -> vec3<f32> {
    let screen = screen_trace(origin, dir);
    if screen.w >= 0.0 {
        return screen.rgb;
    }
    var q: ray_query<vertex_return>;
    rayQueryInitialize(
        &q,
        scene_bvh,
        RayDesc(RAY_FLAG_FORCE_OPAQUE, 0xffu, 0.0, surfels.hardware.y, origin, dir),
    );
    while rayQueryProceed(&q) {}
    let hit = rayQueryGetCommittedIntersection(&q);
    if hit.kind != RAY_QUERY_INTERSECTION_TRIANGLE {
        return sky_radiance(dir);
    }
    let p = origin + dir * hit.t;
    let drawn = drawn_at(p, dir);
    if drawn.w > 0.0 {
        return drawn.rgb;
    }
    let v = getCommittedHitVertexPositions(&q);
    let a = hit.object_to_world * vec4<f32>(v[0], 1.0);
    let b = hit.object_to_world * vec4<f32>(v[1], 1.0);
    let c = hit.object_to_world * vec4<f32>(v[2], 1.0);
    var n = normalize(cross(b - a, c - a));
    // A degenerate triangle's NaN normal reads as facing the ray, like a back face.
    if !(dot(n, dir) < 0.0) {
        n = -n;
    }
    if !all(n == n) {
        n = -dir;
    }
    // Irradiance over π, as `surfel_irradiance` keeps it: the surfels there, else the sky's.
    let g = gather(p, n, false);
    var e = sky_radiance(n);
    if g.weight > 0.0 {
        e = g.light / g.weight;
    }
    let lit = dot(n, -surfels.sun.xyz);
    if surfels.sun.w > 0.0 && lit > 0.0 && sun_visible(p + n * SURFEL_SHADOW_BIAS) {
        e = e + surfels.sun_color.rgb * (lit / 3.14159265);
    }
    var row = hit.instance_custom_data;
    if row == SURFEL_TERRAIN_HIT {
        row = terrain_rows[min(hit.primitive_index, arrayLength(&terrain_rows) - 1u)];
    }
    let l = base_color(row) * e;
    return min(max(l, vec3<f32>(0.0)), vec3<f32>(SURFEL_RADIANCE_CAP));
}
