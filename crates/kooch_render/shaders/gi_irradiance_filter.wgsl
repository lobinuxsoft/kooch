// gi_irradiance_filter.wgsl — the GI irradiance's spatial filter (#2151): one separable pass a
// direction, depth-aware so light does not bleed across a silhouette. What is left after the
// surfels' own averaging is grain a few pixels wide; this takes it out.

struct FilterPass {
    // xy the step between taps in pixels, z the taps either side.
    hop: vec4<i32>,
}

@group(0) @binding(0) var<uniform> filter_pass: FilterPass;
@group(0) @binding(1) var depth_tex: texture_depth_2d;
@group(0) @binding(2) var source_tex: texture_2d<f32>;
@group(0) @binding(3) var target_out: texture_storage_2d<rgba16float, write>;

// Relative depth gap past which a tap is another surface.
const FILTER_DEPTH_GAP: f32 = 0.05;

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
    var sum = vec4<f32>(0.0);
    var weight = 0.0;
    let taps = filter_pass.hop.z;
    for (var k = -taps; k <= taps; k = k + 1) {
        let at = clamp(pixel + filter_pass.hop.xy * k, vec2<i32>(0), size - vec2<i32>(1));
        let d = textureLoad(depth_tex, at, 0);
        // Reversed-Z is proportional to 1 / distance, so the ratio is the relative gap.
        if d <= 0.0 || abs(1.0 - d / depth) > FILTER_DEPTH_GAP {
            continue;
        }
        let x = f32(k) / f32(max(taps, 1));
        let w = exp(-2.0 * x * x);
        sum = sum + textureLoad(source_tex, at, 0) * w;
        weight = weight + w;
    }
    textureStore(target_out, pixel, select(centre, sum / weight, weight > 0.0));
}
