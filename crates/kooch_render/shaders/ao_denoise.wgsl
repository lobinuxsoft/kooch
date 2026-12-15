// A 3×3 edge-preserving blur of the occlusion (#2162), after Bevy's `spatial_denoise` (MIT/Apache):
// uniform weights across the neighbourhood, cut where the depth differences say an edge lies.

@group(0) @binding(0) var occlusion_noisy: texture_2d<f32>;
@group(0) @binding(1) var depth_differences: texture_2d<u32>;
@group(0) @binding(2) var occlusion_out: texture_storage_2d<r32float, write>;
@group(0) @binding(3) var point_clamp: sampler;

@compute @workgroup_size(8, 8, 1)
fn ao_denoise(@builtin(global_invocation_id) global_id: vec3<u32>) {
    let pixel_coordinates = vec2<i32>(global_id.xy);
    let uv = vec2<f32>(pixel_coordinates) / vec2<f32>(textureDimensions(occlusion_noisy));

    let edges0 = textureGather(0, depth_differences, point_clamp, uv);
    let edges1 = textureGather(0, depth_differences, point_clamp, uv, vec2<i32>(2i, 0i));
    let edges2 = textureGather(0, depth_differences, point_clamp, uv, vec2<i32>(1i, 2i));
    let visibility0 = textureGather(0, occlusion_noisy, point_clamp, uv);
    let visibility1 = textureGather(0, occlusion_noisy, point_clamp, uv, vec2<i32>(2i, 0i));
    let visibility2 = textureGather(0, occlusion_noisy, point_clamp, uv, vec2<i32>(0i, 2i));
    let visibility3 = textureGather(0, occlusion_noisy, point_clamp, uv, vec2<i32>(2i, 2i));

    let left_edges = unpack4x8unorm(edges0.x);
    let right_edges = unpack4x8unorm(edges1.x);
    let top_edges = unpack4x8unorm(edges0.z);
    let bottom_edges = unpack4x8unorm(edges2.w);
    var center_edges = unpack4x8unorm(edges0.y);
    center_edges *= vec4<f32>(left_edges.y, right_edges.x, top_edges.w, bottom_edges.z);

    let center_weight = 1.2;
    let left_weight = center_edges.x;
    let right_weight = center_edges.y;
    let top_weight = center_edges.z;
    let bottom_weight = center_edges.w;
    let top_left_weight = 0.425 * (top_weight * top_edges.x + left_weight * left_edges.z);
    let top_right_weight = 0.425 * (top_weight * top_edges.y + right_weight * right_edges.z);
    let bottom_left_weight = 0.425 * (bottom_weight * bottom_edges.x + left_weight * left_edges.w);
    let bottom_right_weight = 0.425 * (bottom_weight * bottom_edges.y + right_weight * right_edges.w);

    var sum = visibility0.y * center_weight;
    sum += visibility0.x * left_weight;
    sum += visibility1.x * right_weight;
    sum += visibility0.z * top_weight;
    sum += visibility2.z * bottom_weight;
    sum += visibility0.w * top_left_weight;
    sum += visibility1.w * top_right_weight;
    sum += visibility2.w * bottom_left_weight;
    sum += visibility3.w * bottom_right_weight;

    var sum_weight = center_weight + left_weight + right_weight + top_weight + bottom_weight;
    sum_weight += top_left_weight + top_right_weight + bottom_left_weight + bottom_right_weight;

    textureStore(occlusion_out, pixel_coordinates, vec4<f32>(sum / sum_weight, 0.0, 0.0, 0.0));
}
