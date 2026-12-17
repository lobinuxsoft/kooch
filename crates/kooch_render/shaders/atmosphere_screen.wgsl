// What the atmosphere's raster passes share: the fullscreen triangle, the scene depth, and the
// backdrop that makes the sky behind the primary atmosphere opaque.

// The target is Rgba16Float before exposure: the sun disk's ~1e9 would store as inf.
const HDR_MAX: f32 = 60000.0;

@group(0) @binding(13) var depth_texture: texture_depth_2d;

struct FullscreenVertexOutput {
    @builtin(position) position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

@vertex
fn vs_fullscreen(@builtin(vertex_index) vertex_index: u32) -> FullscreenVertexOutput {
    let uv = vec2<f32>(f32(vertex_index >> 1u), f32(vertex_index & 1u)) * 2.0;
    return FullscreenVertexOutput(vec4(uv * vec2(2.0, -2.0) + vec2(-1.0, 1.0), 0.0, 1.0), uv);
}

// Alpha only: inside an atmosphere nothing of the present's sky shows, so every pixel is covered
// before the shells and the sky blend over it.
@fragment
fn backdrop() -> @location(0) vec4<f32> {
    return vec4(0.0, 0.0, 0.0, 1.0);
}

// Premultiplied coverage: what lies behind keeps `transmittance` of itself.
fn layer(inscattering: vec3<f32>, transmittance: vec3<f32>) -> vec4<f32> {
    let mean_transmittance = (transmittance.r + transmittance.g + transmittance.b) / 3.0;
    return vec4(min(inscattering, vec3(HDR_MAX)), 1.0 - mean_transmittance);
}
