// The far layer's light (#2153), one level a dispatch: per texel, the horizon over eight azimuths
// marched across the height clipmap, as Stewart's horizon maps. The sky it sees is one minus the
// cosine-weighted ground; the ground that rises into view returns the sun its texels caught last
// frame, a bounce with no rays.

struct FarStep {
    // Toward the sun in render space, w 1 with a sun.
    sun: vec4<f32>,
    level: u32,
    albedo: f32,
    pad0: u32,
    pad1: u32,
}

@group(0) @binding(0) var<uniform> far: GiFar;
@group(0) @binding(1) var<uniform> far_step: FarStep;
@group(0) @binding(2) var far_heights: texture_2d_array<f32>;
@group(0) @binding(3) var far_last: texture_2d_array<f32>;
@group(0) @binding(4) var far_out: texture_storage_2d<rgba16float, write>;

const FAR_AZIMUTHS: u32 = 8u;
const FAR_STEPS: u32 = 16u;
// Each step this many times the last, from one texel: 16 steps reach ~200 texels.
const FAR_STRIDE: f32 = 1.42;
// The sun's elevation sine over which it rises off a horizon: about its disk and some haze.
const FAR_SUN_EDGE: f32 = 0.015;
const FAR_TAU: f32 = 6.2831853;

// The ground's altitude at `xy` from the finest level holding it; y 0 outside every window.
fn height_at(xy: vec2<f32>) -> vec2<f32> {
    let k = far_level_of(xy, 0.5);
    if k >= FAR_LEVELS {
        return vec2<f32>(0.0);
    }
    return vec2<f32>(textureLoad(far_heights, far_texel(k, xy), k, 0).x, 1.0);
}

// What the ground at `xy` caught of the sun last frame: its sunlit cosine.
fn caught_at(xy: vec2<f32>) -> f32 {
    let k = far_level_of(xy, 0.5);
    if k >= FAR_LEVELS {
        return 0.0;
    }
    return textureLoad(far_last, far_texel(k, xy), k, 0).z;
}

fn ground_at(xy: vec2<f32>, fallback: f32) -> vec3<f32> {
    let h = height_at(xy);
    return far_point(xy, select(fallback, h.x, h.y > 0.0));
}

@compute @workgroup_size(8, 8, 1)
fn far_light_main(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= vec2<u32>(u32(FAR_SIDE))) {
        return;
    }
    let k = far_step.level;
    let l = far.levels[k];
    if l.ready == 0u {
        textureStore(far_out, vec2<i32>(id.xy), vec4<f32>(0.0));
        return;
    }
    // The absolute texel stored at `id`.
    let wrap = l.lo - FAR_SIDE * floor(l.lo / FAR_SIDE);
    let off = vec2<f32>(id.xy) - wrap;
    let t = l.lo + off - FAR_SIDE * floor(off / FAR_SIDE);
    let xy = (t + vec2<f32>(0.5)) * l.texel;
    let h0 = textureLoad(far_heights, vec2<i32>(id.xy), k, 0).x;
    let p0 = far_point(xy, h0);
    let up = far_up_at(p0);
    let e = l.texel;
    let dx = ground_at(xy + vec2<f32>(e, 0.0), h0) - ground_at(xy - vec2<f32>(e, 0.0), h0);
    let dy = ground_at(xy + vec2<f32>(0.0, e), h0) - ground_at(xy - vec2<f32>(0.0, e), h0);
    var n = normalize(cross(dx, dy));
    n = select(-n, n, dot(n, up) >= 0.0);

    var horizons: array<f32, 8>;
    var open = 0.0;
    var bounce = 0.0;
    for (var a = 0u; a < FAR_AZIMUTHS; a++) {
        let angle = f32(a) * FAR_TAU / f32(FAR_AZIMUTHS);
        let dir = vec2<f32>(cos(angle), sin(angle));
        // The horizon's elevation sine; the tangent plane at least, as the ground below it is
        // behind the surface.
        var top = 0.0;
        var s = e;
        for (var i = 0u; i < FAR_STEPS; i++) {
            let q = xy + dir * s;
            s = s * FAR_STRIDE;
            let hq = height_at(q);
            if hq.y == 0.0 {
                break;
            }
            let v = far_point(q, hq.x) - p0;
            let rise = dot(v, up) / max(length(v), 1e-3);
            if rise > top {
                // The ground newly in view fills the cosine-weighted band between the two
                // horizons, and gives back what it caught.
                bounce = bounce + (rise * rise - top * top) * caught_at(q);
                top = rise;
            }
        }
        horizons[a] = top;
        open = open + 1.0 - top * top;
    }

    var caught = 0.0;
    if far_step.sun.w > 0.0 {
        let sun = far_turn(far_step.sun.xyz);
        let elevation = dot(sun, up);
        let flat_sun = vec2<f32>(dot(sun, far.east.xyz), dot(sun, far.north.xyz));
        let turn = atan2(flat_sun.y, flat_sun.x) / FAR_TAU * f32(FAR_AZIMUTHS);
        let at = turn - f32(FAR_AZIMUTHS) * floor(turn / f32(FAR_AZIMUTHS));
        let i0 = u32(at) % FAR_AZIMUTHS;
        let horizon = mix(horizons[i0], horizons[(i0 + 1u) % FAR_AZIMUTHS], fract(at));
        let lit = smoothstep(-FAR_SUN_EDGE, FAR_SUN_EDGE, elevation - horizon);
        caught = lit * max(dot(sun, n), 0.0);
    }
    let count = f32(FAR_AZIMUTHS);
    textureStore(
        far_out,
        vec2<i32>(id.xy),
        vec4<f32>(open / count, bounce / count * far_step.albedo, caught, 1.0),
    );
}
