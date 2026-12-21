// Temporal accumulation of the occlusion (#2162): last frame's result, reprojected through last
// frame's camera, clamped to this frame's neighbourhood and blended with this one's. A texel whose
// distance changed is a new surface, so it starts over instead of ghosting. The near bounce (#2185)
// rides along in `lit`'s yzw, reprojected with the same test and blend.

@group(0) @binding(0) var<uniform> ao: AoFrame;
@group(0) @binding(1) var depth_mips: texture_2d<f32>;
@group(0) @binding(2) var current: texture_2d<f32>;
@group(0) @binding(3) var history: texture_2d<f32>;
// r the occlusion, g the distance to the eye it was taken at.
@group(0) @binding(4) var history_out: texture_storage_2d<rg32float, write>;
// What the shading reads: x the occlusion, yzw the near bounce.
@group(0) @binding(5) var lit: texture_2d<f32>;
@group(0) @binding(6) var lit_out: texture_storage_2d<rgba16float, write>;

// The weight of this frame's result: about ten frames of memory.
const AO_TEMPORAL_BLEND: f32 = 0.1;
// How far, as a fraction of the distance, a reprojected texel may move and stay the same surface.
const AO_TEMPORAL_TOLERANCE: f32 = 0.02;

// `now` blended over its reprojected history: x the occlusion, yzw the bounce.
fn ao_reprojected(world: vec3<f32>, now: vec4<f32>, span: vec2<f32>) -> vec4<f32> {
    if !(ao.history.x > 0.5) {
        return now;
    }
    let uv = ao_last_uv(ao, world);
    if any(uv < vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) {
        return now;
    }
    let texel = vec2<i32>(uv * ao.size.xy);
    let past = textureLoad(history, texel, 0);
    let expected = length(world - ao.last_eye.xyz);
    if !(abs(past.g - expected) < AO_TEMPORAL_TOLERANCE * expected + 0.01) {
        return now;
    }
    let bounce = textureLoad(lit, texel, 0).yzw;
    let kept = vec4<f32>(clamp(past.r, span.x, span.y), select(vec3<f32>(0.0), bounce, all(bounce >= vec3<f32>(0.0))));
    return mix(kept, now, AO_TEMPORAL_BLEND);
}

// This frame's occlusion range around `pixel`: a static floor keeps its distance when the occluder
// over it leaves, so only the neighbourhood tells its history went stale (#2168).
fn ao_span(pixel: vec2<i32>) -> vec2<f32> {
    let last = vec2<i32>(ao.size.xy) - 1;
    var span = vec2<f32>(1.0, 0.0);
    for (var y = -1; y <= 1; y = y + 1) {
        for (var x = -1; x <= 1; x = x + 1) {
            let v = textureLoad(current, clamp(pixel + vec2<i32>(x, y), vec2<i32>(0), last), 0).r;
            span = vec2<f32>(min(span.x, v), max(span.y, v));
        }
    }
    return span;
}

@compute @workgroup_size(8, 8, 1)
fn ao_temporal(@builtin(global_invocation_id) global_id: vec3<u32>) {
    if any(vec2<f32>(global_id.xy) >= ao.size.xy) {
        return;
    }
    let pixel = vec2<i32>(global_id.xy);
    let depth = textureLoad(depth_mips, pixel, 0).r;
    if !(depth > 0.0) {
        textureStore(history_out, pixel, vec4<f32>(0.0));
        textureStore(lit_out, pixel, vec4<f32>(0.0));
        return;
    }
    let rel = ao_position(ao, (vec2<f32>(pixel) + 0.5) * ao.size.zw, depth);
    let now = textureLoad(current, pixel, 0);
    let blended = ao_reprojected(rel + ao.eye.xyz, now, ao_span(pixel));
    textureStore(history_out, pixel, vec4<f32>(blended.x, length(rel), 0.0, 0.0));
    textureStore(lit_out, pixel, blended);
}
