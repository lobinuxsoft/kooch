// Short-range ambient occlusion (#2162): Bevy's visibility-bitmask port of XeGTAO (MIT/Apache,
// github.com/bevyengine/bevy crates/bevy_pbr/src/ssao; XeGTAO MIT, Intel; Therrien et al. 2023),
// in world space around the eye, since the frame hands over clip_from_world and not a view matrix.

struct AoFrame {
    world_from_clip: mat4x4<f32>,
    clip_from_world: mat4x4<f32>,
    // xyz the eye; the positions below are relative to it.
    eye: vec4<f32>,
    // The camera's right and up in world space: a slice's screen direction.
    right: vec4<f32>,
    up: vec4<f32>,
    // xy the render size, zw its inverse.
    size: vec4<f32>,
    // x the radius in metres, y the assumed thickness, z slices, w samples per slice side.
    tune: vec4<f32>,
    // Last frame's camera, which the history is reprojected through.
    last_clip: mat4x4<f32>,
    last_eye: vec4<f32>,
    // x 1 when the history holds last frame, y the frame index that turns the noise, z the near
    // bounce's strength, 0 without last frame's image (#2185).
    history: vec4<f32>,
}

const AO_PI: f32 = 3.1415926535897932384626433832795;
const AO_HALF_PI: f32 = 1.57079632679489661923;

fn ao_fast_acos(in_x: f32) -> f32 {
    let x = abs(in_x);
    var res = -0.156583 * x + AO_HALF_PI;
    res *= sqrt(1.0 - x);
    return select(AO_PI - res, res, in_x >= 0.0);
}

// The point a reversed-Z depth draws at `uv`, relative to the eye.
fn ao_position(f: AoFrame, uv: vec2<f32>, depth: f32) -> vec3<f32> {
    let clip = vec4<f32>(uv.x * 2.0 - 1.0, 1.0 - 2.0 * uv.y, depth, 1.0);
    let w = f.world_from_clip * clip;
    return w.xyz / w.w - f.eye.xyz;
}

// Where last frame drew `world`, in uv; outside [0, 1) when it was off screen.
fn ao_last_uv(f: AoFrame, world: vec3<f32>) -> vec2<f32> {
    let clip = f.last_clip * vec4<f32>(world, 1.0);
    if !(clip.w > 1e-4) {
        return vec2<f32>(-1.0);
    }
    let ndc = clip.xy / clip.w;
    return vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}

fn ao_uv(f: AoFrame, rel: vec3<f32>) -> vec2<f32> {
    let clip = f.clip_from_world * vec4<f32>(rel + f.eye.xyz, 1.0);
    let ndc = clip.xy / clip.w;
    return vec2<f32>(ndc.x * 0.5 + 0.5, 0.5 - ndc.y * 0.5);
}
