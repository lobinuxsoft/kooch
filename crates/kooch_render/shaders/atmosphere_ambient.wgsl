// Kóoch (#248): the sky-view LUT seen from the camera, ground included, projected to the linear
// radiance `a + B·d` the GI's missed rays read (`SurfelFrame::sky`). One workgroup, once a frame.

@group(0) @binding(13) var<storage, read_write> ambient: array<vec4<f32>, 4>;

const AMBIENT_THREADS: u32 = 64u;
const AMBIENT_PER_THREAD: u32 = 4u;
const GOLDEN_ANGLE: f32 = 2.39996323;

var<workgroup> sums: array<array<vec3<f32>, 4>, 64>;

// Directions spread evenly over the sphere.
fn fibonacci_direction(i: u32, count: u32) -> vec3<f32> {
    let y = 1.0 - 2.0 * (f32(i) + 0.5) / f32(count);
    let ring = sqrt(max(1.0 - y * y, 0.0));
    let phi = GOLDEN_ANGLE * f32(i);
    return vec3(cos(phi) * ring, y, sin(phi) * ring);
}

@compute @workgroup_size(64)
fn main(@builtin(local_invocation_index) lane: u32) {
    let count = AMBIENT_THREADS * AMBIENT_PER_THREAD;
    let r = length(get_view_position());
    var sum = array<vec3<f32>, 4>(vec3(0.0), vec3(0.0), vec3(0.0), vec3(0.0));
    for (var k = 0u; k < AMBIENT_PER_THREAD; k++) {
        let dir_ws = fibonacci_direction(lane * AMBIENT_PER_THREAD + k, count);
        let radiance = sample_sky_view_lut(r, direction_world_to_atmosphere(dir_ws));
        sum[0] += radiance;
        sum[1] += radiance * dir_ws.x;
        sum[2] += radiance * dir_ws.y;
        sum[3] += radiance * dir_ws.z;
    }
    sums[lane] = sum;
    workgroupBarrier();
    for (var stride = AMBIENT_THREADS / 2u; stride > 0u; stride /= 2u) {
        if lane < stride {
            for (var j = 0u; j < 4u; j++) {
                sums[lane][j] += sums[lane + stride][j];
            }
        }
        workgroupBarrier();
    }
    if lane == 0u {
        // Over the sphere: `a` is the mean radiance and `B` three times the mean of radiance × d.
        let n = f32(count);
        ambient[0] = vec4(sums[0][0] / n, 0.0);
        ambient[1] = vec4(3.0 * sums[0][1] / n, 0.0);
        ambient[2] = vec4(3.0 * sums[0][2] / n, 0.0);
        ambient[3] = vec4(3.0 * sums[0][3] / n, 0.0);
    }
}
