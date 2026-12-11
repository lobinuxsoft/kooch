// gi_irradiance_filter.wgsl — the GI irradiance's spatial filter (#2151), Wicked's surfel_denoiseCS:
// an à-trous 5×5 B3 kernel, its stride doubling a pass, stopped where a tap leaves the centre's
// plane so light does not bleed across a silhouette or a crease.

struct FilterPass {
    // x the stride between taps in pixels.
    hop: vec4<i32>,
}

@group(0) @binding(0) var<uniform> filter_pass: FilterPass;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var source_tex: texture_2d<f32>;
@group(0) @binding(3) var target_out: texture_storage_2d<rgba16float, write>;

// Relative gap from the centre's plane past which a tap is another surface.
const FILTER_PLANE_GAP: f32 = 0.02;

fn depth_at(pixel: vec2<i32>, size: vec2<i32>) -> f32 {
    return textureLoad(depth_tex, clamp(pixel, vec2<i32>(0), size - vec2<i32>(1)), 0);
}

// Reversed-Z is proportional to 1 / distance, which is linear across a plane in screen space; the
// smaller one-sided difference keeps a silhouette out of the slope.
fn depth_slope(pixel: vec2<i32>, size: vec2<i32>, depth: f32, axis: vec2<i32>) -> f32 {
    let ahead = depth_at(pixel + axis, size) - depth;
    let behind = depth - depth_at(pixel - axis, size);
    return select(behind, ahead, abs(ahead) < abs(behind));
}

@compute @workgroup_size(8, 8, 1)
fn gi_filter(@builtin(global_invocation_id) id: vec3<u32>) {
    let size = vec2<i32>(textureDimensions(source_tex));
    let pixel = vec2<i32>(id.xy);
    if any(pixel >= size) {
        return;
    }
    let depth = textureLoad(depth_tex, pixel, 0);
    let centre = textureLoad(source_tex, pixel, 0);
    if depth <= 0.0 {
        textureStore(target_out, pixel, centre);
        return;
    }
    let slope = vec2<f32>(
        depth_slope(pixel, size, depth, vec2<i32>(1, 0)),
        depth_slope(pixel, size, depth, vec2<i32>(0, 1)),
    );
    var kernel = array<f32, 3>(0.375, 0.25, 0.0625);
    let stride = max(filter_pass.hop.x, 1);
    var sum = vec4<f32>(0.0);
    var weight = 0.0;
    for (var y = -2; y <= 2; y = y + 1) {
        for (var x = -2; x <= 2; x = x + 1) {
            let offset = vec2<i32>(x, y) * stride;
            let at = pixel + offset;
            if any(at < vec2<i32>(0)) || any(at >= size) {
                continue;
            }
            let d = textureLoad(depth_tex, at, 0);
            let expected = depth + dot(slope, vec2<f32>(offset));
            // NaN or the sky fails the test and is left out.
            if !(d > 0.0) || !(abs(d - expected) <= FILTER_PLANE_GAP * max(depth, d)) {
                continue;
            }
            let tap = textureLoad(source_tex, at, 0);
            // A tap no surfel reached would pull the centre toward the sky fallback.
            if !(tap.a > 0.0) {
                continue;
            }
            let w = kernel[abs(x)] * kernel[abs(y)];
            sum = sum + tap * w;
            weight = weight + w;
        }
    }
    textureStore(target_out, pixel, select(centre, sum / weight, weight > 0.0));
}
