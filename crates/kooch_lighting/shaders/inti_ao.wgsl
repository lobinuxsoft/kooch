// Short-range ambient occlusion (#2162): what the screen-space pass measured as hidden around each
// render pixel, stored as occlusion so the 1×1 zero bound while it is off reads as "open".
@group({{INTI_GROUP}}) @binding(16) var inti_ao: texture_2d<f32>;

fn inti_ao_at(frag_coord: vec2<f32>) -> f32 {
    let last = textureDimensions(inti_ao) - vec2<u32>(1u);
    let occlusion = textureLoad(inti_ao, min(vec2<u32>(max(frag_coord, vec2<f32>(0.0))), last), 0).x;
    return saturate(1.0 - occlusion);
}

// Single-bounce visibility to multi-bounce: light that bounced inside the crevice returns, more of
// it the brighter the albedo (Jimenez et al. 2016, as Bevy's `ssao_multibounce`).
fn inti_ao_bounce(visibility: f32, albedo: vec3<f32>) -> vec3<f32> {
    let a = 2.0404 * albedo - 0.3324;
    let b = -4.7951 * albedo + 0.6417;
    let c = 2.7552 * albedo + 0.6903;
    let x = vec3<f32>(visibility);
    return max(x, ((x * a + b) * x + c) * x);
}

// Specular occlusion from the visibility alone (Lagarde & de Rousiers 2014): the reflection lobe
// narrows with smoothness, so a smooth surface keeps more of its sky.
fn inti_ao_specular(visibility: f32, n_dot_v: f32, perceptual: f32) -> f32 {
    let lobe = exp2(-16.0 * perceptual * perceptual - 1.0);
    return saturate(pow(n_dot_v + visibility, lobe) - 1.0 + visibility);
}
