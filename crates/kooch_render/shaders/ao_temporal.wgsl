// Temporal accumulation of the occlusion (#2162): last frame's result, reprojected through last
// frame's camera, blended with this one's. A texel whose distance changed is a new surface, so it
// starts over instead of ghosting.

@group(0) @binding(0) var<uniform> ao: AoFrame;
@group(0) @binding(1) var depth_mips: texture_2d<f32>;
@group(0) @binding(2) var current: texture_2d<f32>;
@group(0) @binding(3) var history: texture_2d<f32>;
// r the occlusion, g the distance to the eye it was taken at.
@group(0) @binding(4) var history_out: texture_storage_2d<rg32float, write>;

// The weight of this frame's result: about ten frames of memory.
const AO_TEMPORAL_BLEND: f32 = 0.1;
// How far, as a fraction of the distance, a reprojected texel may move and stay the same surface.
const AO_TEMPORAL_TOLERANCE: f32 = 0.02;

fn ao_reprojected(world: vec3<f32>, now: f32) -> f32 {
    if !(ao.history.x > 0.5) {
        return now;
    }
    let clip = ao.last_clip * vec4<f32>(world, 1.0);
    if !(clip.w > 1e-4) {
        return now;
    }
    let ndc = clip.xy / clip.w;
    let uv = vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
    if any(uv < vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) {
        return now;
    }
    let past = textureLoad(history, vec2<i32>(uv * ao.size.xy), 0);
    let expected = length(world - ao.last_eye.xyz);
    if !(abs(past.g - expected) < AO_TEMPORAL_TOLERANCE * expected + 0.01) {
        return now;
    }
    return mix(past.r, now, AO_TEMPORAL_BLEND);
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
        return;
    }
    let rel = ao_position(ao, (vec2<f32>(pixel) + 0.5) * ao.size.zw, depth);
    let now = textureLoad(current, pixel, 0).r;
    let blended = ao_reprojected(rel + ao.eye.xyz, now);
    textureStore(history_out, pixel, vec4<f32>(blended, length(rel), 0.0, 0.0));
}
