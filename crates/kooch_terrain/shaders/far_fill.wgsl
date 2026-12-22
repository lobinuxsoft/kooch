
// The GI far layer's heights (#2153): one thread per window texel, the ground's altitude along the
// planet's up there, sphere-traced down the terrain's distance from the top of everything it holds.
// Appended to common.wgsl and field_fill.wgsl, whose `planet_distance` it reads.

struct FarFill {
    // The anchor's up, w the planet's radius.
    up: vec4<f32>,
    // The anchor's first tangent, w 1 on a flat planet.
    east: vec4<f32>,
    north: vec4<f32>,
    // xyz the render origin in planet space.
    origin: vec4<f32>,
    // The window's lowest absolute texel and metres per texel.
    lo: vec2<f32>,
    texel: f32,
    planet: u32,
    // The box this dispatch fills, window-relative.
    first: vec2<u32>,
    size: vec2<u32>,
    // Where the trace starts and where it gives up, as altitudes.
    top: f32,
    bottom: f32,
    _pad0: u32,
    _pad1: u32,
}

@group(0) @binding(9) var<uniform> far_fill: FarFill;
@group(0) @binding(10) var far_heights: texture_storage_2d<r32float, write>;

const FAR_SIDE_TEXELS: u32 = 128u;
const FAR_TRACE_STEPS: u32 = 48u;

fn far_fill_point(xy: vec2<f32>, altitude: f32) -> vec3<f32> {
    let tangent = far_fill.east.xyz * xy.x + far_fill.north.xyz * xy.y;
    if (far_fill.east.w > 0.5) {
        return tangent + far_fill.up.xyz * altitude;
    }
    let radius = far_fill.up.w;
    return normalize(far_fill.up.xyz * radius + tangent) * (radius + altitude);
}

@compute @workgroup_size(8, 8, 1)
fn far_fill_main(@builtin(global_invocation_id) id: vec3<u32>) {
    if (any(id.xy >= far_fill.size)) {
        return;
    }
    let t = far_fill.first + id.xy;
    let xy = (far_fill.lo + vec2<f32>(t) + vec2<f32>(0.5)) * far_fill.texel;
    let p = far_fill.planet;
    let planet = planets[p];
    let turn = mat3x3<f32>(planet.turn_x.xyz, planet.turn_y.xyz, planet.turn_z.xyz);
    let scale = length(planet.turn_x.xyz);
    var altitude = far_fill.bottom;
    if (scale > 0.0) {
        // planet_distance is a bound in render metres: stepping by it along the up never passes
        // the ground, and a step under a hundredth of a texel is the ground.
        altitude = far_fill.top;
        let close = far_fill.texel * 0.01;
        for (var i = 0u; i < FAR_TRACE_STEPS; i++) {
            let at = far_fill_point(xy, altitude);
            let d = planet_distance(p, turn * (at - far_fill.origin.xyz)) / scale;
            if (!(d > close)) {
                break;
            }
            altitude = altitude - d;
            if (altitude < far_fill.bottom) {
                altitude = far_fill.bottom;
                break;
            }
        }
    }
    let a = vec2<i32>(floor(far_fill.lo)) + vec2<i32>(t);
    let side = i32(FAR_SIDE_TEXELS);
    let at = ((a % side) + side) % side;
    textureStore(far_heights, at, vec4<f32>(altitude, 0.0, 0.0, 0.0));
}
