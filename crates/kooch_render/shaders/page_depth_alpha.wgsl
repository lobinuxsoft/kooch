// page_depth_alpha.wgsl — the page passes' fragments where a caster is transparent (#1224). Masked
// cuts write depth; panes write none and add their optical depth to the glass atlas, so the shading
// attenuates smoothly instead of through a dither. Composed only while a transparent material
// casts, so an opaque scene's pages keep the fragment-less path.

// What a pane of opacity `alpha` adds to the glass atlas: `-ln(1 - α)`, scaled into unorm. Additive,
// so the panes' order does not matter, and a never-written texel reads as no glass.
fn page_glass_depth(alpha: f32) -> f32 {
    return -log(max(1.0 - alpha, PAGE_GLASS_CLEAR)) / PAGE_GLASS_DENSITY;
}

fn page_in_rect(at: vec2<f32>, rect: vec4<f32>) -> bool {
    return all(at >= rect.xy) && all(at < rect.xy + rect.zw);
}

// The fragment path: the page scissor, then the coverage.
@fragment
fn fs_page_alpha(in: PageVertex) {
    let read = shadow_alpha_read(in.material, in.uv);
    if !page_in_rect(in.clip.xy, in.rect) || read.y > 1.0 || read.x < 0.5 {
        discard;
    }
}

// The clipped path: the hardware already cut the triangle to its page.
@fragment
fn fs_page_alpha_clipped(
    @builtin(position) position: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) material: u32,
) {
    let read = shadow_alpha_read(material, uv);
    if read.y > 1.0 || read.x < 0.5 {
        discard;
    }
}

fn page_glass(material: u32, uv: vec2<f32>) -> vec4<f32> {
    let read = shadow_alpha_read(material, uv);
    if read.y < 2.0 {
        discard;
    }
    return vec4<f32>(page_glass_depth(read.x), 0.0, 0.0, 0.0);
}

@fragment
fn fs_page_glass(in: PageVertex) -> @location(0) vec4<f32> {
    if !page_in_rect(in.clip.xy, in.rect) {
        discard;
    }
    return page_glass(in.material, in.uv);
}

@fragment
fn fs_page_glass_clipped(
    @builtin(position) position: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) material: u32,
) -> @location(0) vec4<f32> {
    return page_glass(material, uv);
}

// The glass clear: a dirty page's rect back to "no glass", paired with `vs_page_clear`.
@fragment
fn fs_page_glass_clear() -> @location(0) vec4<f32> {
    return vec4<f32>(0.0);
}
