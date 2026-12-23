// The occlusion itself (#2162), after Bevy's visibility-bitmask `ssao` (MIT/Apache): each slice
// marks which of its sectors a nearby surface hides, so thin objects stop hiding everything behind
// them. Stores occlusion, not visibility, so a cleared target reads as open.
// SSILVB (#2185, Therrien et al. 2023; SSRT3): the sectors a sample hides first also gather its
// radiance from last frame's image, the near bounce the surfels are too coarse to carry.

@group(0) @binding(0) var<uniform> ao: AoFrame;
@group(0) @binding(1) var depth_mips: texture_2d<f32>;
@group(0) @binding(2) var hilbert_index_lut: texture_2d<u32>;
// x the occlusion, yzw the near bounce.
@group(0) @binding(3) var occlusion_out: texture_storage_2d<rgba16float, write>;
@group(0) @binding(4) var depth_differences: texture_storage_2d<r32uint, write>;
@group(0) @binding(5) var point_clamp: sampler;
@group(0) @binding(6) var radiance: texture_2d<f32>;

// The radius on screen, in pixels, over which the occlusion fades in.
const AO_FADE_PIXELS: vec2<f32> = vec2<f32>(1.5, 4.0);

fn load_noise(pixel_coordinates: vec2<i32>) -> vec2<f32> {
    // Turned each frame so the temporal pass averages new samples, not the same ones.
    let index = textureLoad(hilbert_index_lut, pixel_coordinates % 64, 0).r + u32(ao.history.y) * 288u;
    // R2 sequence: extremelearning.com.au/unreasonable-effectiveness-of-quasirandom-sequences
    return fract(0.5 + f32(index % 4096u) * vec2<f32>(0.75487766624669276005, 0.5698402909980532659114));
}

// Depth differences to the four neighbours, which the denoise reads to keep object edges.
fn neighbour_differences(pixel_coordinates: vec2<i32>) -> f32 {
    let uv = vec2<f32>(pixel_coordinates) * ao.size.zw;
    let depths_upper_left = textureGather(0, depth_mips, point_clamp, uv);
    let depths_bottom_right = textureGather(0, depth_mips, point_clamp, uv, vec2<i32>(1i, 1i));
    let depth_center = depths_upper_left.y;
    let depth_left = depths_upper_left.x;
    let depth_top = depths_upper_left.z;
    let depth_bottom = depths_bottom_right.x;
    let depth_right = depths_bottom_right.z;

    var edge_info = vec4<f32>(depth_left, depth_right, depth_top, depth_bottom) - depth_center;
    let slope_left_right = (edge_info.y - edge_info.x) * 0.5;
    let slope_top_bottom = (edge_info.w - edge_info.z) * 0.5;
    let edge_info_slope_adjusted = edge_info + vec4<f32>(slope_left_right, -slope_left_right, slope_top_bottom, -slope_top_bottom);
    edge_info = min(abs(edge_info), abs(edge_info_slope_adjusted));
    let bias = 0.25;
    let scale = max(depth_center * 0.011, 1e-12);
    edge_info = saturate((1.0 + bias) - edge_info / scale);

    textureStore(depth_differences, pixel_coordinates, vec4<u32>(pack4x8unorm(edge_info), 0u, 0u, 0u));
    return depth_center;
}

// The point drawn at `uv` from the mip a sample this far apart reads; w 0 on the sky.
fn position_at(uv: vec2<f32>, mip: f32) -> vec4<f32> {
    let depth = textureSampleLevel(depth_mips, point_clamp, uv, mip).r;
    if !(depth > 0.0) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(ao_position(ao, uv, depth), 1.0);
}

// The surface's normal from its depth neighbours, each axis from the side nearer in depth so an
// edge does not bend it; facing the eye.
fn depth_normal(pixel: vec2<i32>, centre: vec3<f32>, depth: f32) -> vec3<f32> {
    let px = ao.size.zw;
    let uv = (vec2<f32>(pixel) + 0.5) * px;
    let dl = textureSampleLevel(depth_mips, point_clamp, uv - vec2<f32>(px.x, 0.0), 0.0).r;
    let dr = textureSampleLevel(depth_mips, point_clamp, uv + vec2<f32>(px.x, 0.0), 0.0).r;
    let dt = textureSampleLevel(depth_mips, point_clamp, uv - vec2<f32>(0.0, px.y), 0.0).r;
    let db = textureSampleLevel(depth_mips, point_clamp, uv + vec2<f32>(0.0, px.y), 0.0).r;
    let use_r = abs(dr - depth) < abs(dl - depth) && dr > 0.0;
    let use_b = abs(db - depth) < abs(dt - depth) && db > 0.0;
    let hx = select(uv - vec2<f32>(px.x, 0.0), uv + vec2<f32>(px.x, 0.0), use_r);
    let hy = select(uv - vec2<f32>(0.0, px.y), uv + vec2<f32>(0.0, px.y), use_b);
    let dx = (ao_position(ao, hx, select(dl, dr, use_r)) - centre) * select(-1.0, 1.0, use_r);
    let dy = (ao_position(ao, hy, select(dt, db, use_b)) - centre) * select(-1.0, 1.0, use_b);
    var n = normalize(cross(dx, dy));
    if dot(n, -centre) < 0.0 {
        n = -n;
    }
    return select(normalize(-centre), n, all(n == n));
}

// Last frame's radiance where `world` was drawn; black off screen or when it is not finite.
fn last_radiance(world: vec3<f32>) -> vec3<f32> {
    let uv = ao_last_uv(ao, world);
    if any(uv < vec2<f32>(0.0)) || any(uv >= vec2<f32>(1.0)) {
        return vec3<f32>(0.0);
    }
    let last = vec2<i32>(textureDimensions(radiance)) - 1;
    let l = textureLoad(radiance, min(vec2<i32>(uv * ao.size.xy), last), 0).rgb;
    return select(vec3<f32>(0.0), l, all(l >= vec3<f32>(0.0)) && all(l < vec3<f32>(65000.0)));
}

// How much the surface drawn at `uv` faces back along `dir`, SSRT3's `lightNormalDotLightDirection`:
// without it a surface lights what is behind it (#2200).
fn facing_back(uv: vec2<f32>, dir: vec3<f32>) -> f32 {
    let pixel = clamp(vec2<i32>(uv * ao.size.xy), vec2<i32>(0), vec2<i32>(ao.size.xy) - 1);
    let centre_uv = (vec2<f32>(pixel) + 0.5) * ao.size.zw;
    let depth = textureSampleLevel(depth_mips, point_clamp, centre_uv, 0.0).r;
    if !(depth > 0.0) {
        return 0.0;
    }
    return saturate(-dot(depth_normal(pixel, ao_position(ao, centre_uv, depth), depth), dir));
}

// What a sample's newly hidden sectors bounce onto the pixel: its radiance over their share of the
// slice, weighted by both cosines. `uv` is where the sample was drawn.
fn bounce_of(delta: vec3<f32>, uv: vec2<f32>, n: vec3<f32>, fresh: u32, sectors: f32) -> vec3<f32> {
    if fresh == 0u {
        return vec3<f32>(0.0);
    }
    let dir = normalize(delta);
    let cosine = dot(n, dir);
    if !(cosine > 0.001) {
        return vec3<f32>(0.0);
    }
    let light = last_radiance(delta + ao.eye.xyz);
    if !any(light > vec3<f32>(0.0)) {
        return vec3<f32>(0.0);
    }
    let share = f32(countOneBits(fresh)) / sectors;
    return light * (share * cosine * facing_back(uv, dir) * AO_HALF_PI);
}

fn update_sectors(min_horizon: f32, max_horizon: f32, samples_per_slice: f32, bitmask: u32) -> u32 {
    let start_horizon = u32(min_horizon * samples_per_slice);
    let angle_horizon = u32(ceil((max_horizon - min_horizon) * samples_per_slice));
    return insertBits(bitmask, 0xFFFFFFFFu, start_horizon, angle_horizon);
}

fn process_sample(
    delta_position: vec3<f32>,
    view_vec: vec3<f32>,
    sampling_direction: f32,
    n: vec2<f32>,
    samples_per_slice: f32,
    bitmask: ptr<function, u32>,
) {
    let delta_position_back_face = delta_position - view_vec * ao.tune.y;

    var front_back_horizon = vec2(
        ao_fast_acos(dot(normalize(delta_position), view_vec)),
        ao_fast_acos(dot(normalize(delta_position_back_face), view_vec)),
    );

    front_back_horizon = saturate(fma(vec2(sampling_direction), -front_back_horizon * (1.0 / AO_PI), n));
    front_back_horizon = select(front_back_horizon.xy, front_back_horizon.yx, sampling_direction >= 0.0);

    *bitmask = update_sectors(front_back_horizon.x, front_back_horizon.y, samples_per_slice, *bitmask);
}

@compute @workgroup_size(8, 8, 1)
fn ao_trace(@builtin(global_invocation_id) global_id: vec3<u32>) {
    let pixel_coordinates = vec2<i32>(global_id.xy);
    if any(vec2<f32>(global_id.xy) >= ao.size.xy) {
        return;
    }
    let slice_count = ao.tune.z;
    let samples_per_slice_side = ao.tune.w;
    let uv = (vec2<f32>(pixel_coordinates) + 0.5) * ao.size.zw;

    let pixel_depth = neighbour_differences(pixel_coordinates);
    // Reversed-Z: zero is the sky, which nothing occludes.
    if !(pixel_depth > 0.0) {
        textureStore(occlusion_out, pixel_coordinates, vec4<f32>(0.0));
        return;
    }
    let pixel_position = ao_position(ao, uv, pixel_depth + 0.00001);
    let pixel_normal = depth_normal(pixel_coordinates, pixel_position, pixel_depth);
    let view_vec = normalize(-pixel_position);

    let noise = load_noise(pixel_coordinates);
    let safe_radius = max(ao.tune.x, 0.0001);
    // The radius in uv at this pixel's distance: Bevy's `0.5 * radius * P00 / z`.
    let sample_scale = length(ao_uv(ao, pixel_position + ao.right.xyz * safe_radius) - uv);

    var occluded_sample_count = 0u;
    var bounce = vec3<f32>(0.0);
    let bouncing = ao.history.z > 0.0;
    let sectors = samples_per_slice_side * 2.0;
    for (var slice_t = 0.0; slice_t < slice_count; slice_t += 1.0) {
        let slice = slice_t + noise.x;
        let phi = (AO_PI / slice_count) * slice;
        let omega = vec2<f32>(cos(phi), sin(phi));

        let direction = ao.right.xyz * omega.x + ao.up.xyz * omega.y;
        let orthographic_direction = direction - (dot(direction, view_vec) * view_vec);
        let axis = cross(direction, view_vec);
        let projected_normal = pixel_normal - axis * dot(pixel_normal, axis);
        let projected_normal_length = max(length(projected_normal), 1e-6);

        let sign_norm = sign(dot(orthographic_direction, projected_normal));
        let cos_norm = saturate(dot(projected_normal, view_vec) / projected_normal_length);
        let n = vec2((AO_HALF_PI - sign_norm * ao_fast_acos(cos_norm)) * (1.0 / AO_PI));

        var bitmask = 0u;

        let sample_mul = vec2<f32>(omega.x, -omega.y) * sample_scale;
        for (var sample_t = 0.0; sample_t < samples_per_slice_side; sample_t += 1.0) {
            var sample_noise = (slice_t + sample_t * samples_per_slice_side) * 0.6180339887498948482;
            sample_noise = fract(noise.y + sample_noise);

            var s = (sample_t + sample_noise) / samples_per_slice_side;
            s *= s;
            let offset = s * sample_mul;

            let mip = clamp(log2(length(offset * ao.size.xy)) - 3.3, 0.0, 4.0);
            let a = position_at(uv + offset, mip);
            let b = position_at(uv - offset, mip);
            // A sample on the sky hides nothing.
            if a.w > 0.0 {
                let before = bitmask;
                process_sample(a.xyz - pixel_position, view_vec, -1.0, n, sectors, &bitmask);
                if bouncing {
                    bounce += bounce_of(a.xyz - pixel_position, uv + offset, pixel_normal, bitmask & ~before, sectors);
                }
            }
            if b.w > 0.0 {
                let before = bitmask;
                process_sample(b.xyz - pixel_position, view_vec, 1.0, n, sectors, &bitmask);
                if bouncing {
                    bounce += bounce_of(b.xyz - pixel_position, uv - offset, pixel_normal, bitmask & ~before, sectors);
                }
            }
        }

        occluded_sample_count += countOneBits(bitmask);
    }

    var visibility = 1.0 - f32(occluded_sample_count) / max(slice_count * 2.0 * samples_per_slice_side, 1.0);
    visibility = clamp(visibility, 0.03, 1.0);
    // A radius under a few pixels samples the depth's own quantisation steps: stripes, not occlusion.
    let fade = smoothstep(AO_FADE_PIXELS.x, AO_FADE_PIXELS.y, sample_scale * ao.size.x);

    bounce *= ao.history.z / max(slice_count, 1.0);
    textureStore(occlusion_out, pixel_coordinates, vec4<f32>((1.0 - visibility) * fade, bounce * fade));
}
