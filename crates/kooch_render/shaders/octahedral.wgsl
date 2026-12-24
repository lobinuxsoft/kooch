// octahedral.wgsl: a unit vector in two numbers from 0 to 1, and back.

fn octa_encode(d: vec3<f32>) -> vec2<f32> {
    let n = d / max(abs(d.x) + abs(d.y) + abs(d.z), 1e-20);
    let signs = select(vec2<f32>(-1.0), vec2<f32>(1.0), n.xy >= vec2<f32>(0.0));
    let folded = select((vec2<f32>(1.0) - abs(n.yx)) * signs, n.xy, n.z >= 0.0);
    return folded * 0.5 + vec2<f32>(0.5);
}

fn octa_decode(uv: vec2<f32>) -> vec3<f32> {
    let v = uv * 2.0 - vec2<f32>(1.0);
    let z = 1.0 - abs(v.x) - abs(v.y);
    let signs = select(vec2<f32>(-1.0), vec2<f32>(1.0), v >= vec2<f32>(0.0));
    return normalize(vec3<f32>(select((vec2<f32>(1.0) - abs(v.yx)) * signs, v, z >= 0.0), z));
}
