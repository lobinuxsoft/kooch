// page_depth_clipped.wgsl — the same vertex, clipped to its page by the hardware instead of
// discarded by a fragment shader.

struct PageVertexClipped {
    @builtin(position) clip: vec4<f32>,
    // Four planes, one per edge of the page: left, right, bottom, top. Negative is outside, and the
    // clipper cuts the triangle where they cross zero. `maxClipDistances` is at least 8 wherever
    // the feature exists, so four is never the limit.
    @builtin(clip_distances) planes: array<f32, 4>,
    // For a transparent caster's coverage (#1224); read only by the alpha variant.
    @location(1) uv: vec2<f32>,
    @location(2) @interpolate(flat) material: u32,
}

@vertex
fn vs_page_clipped(
    @builtin(vertex_index) vertex_index: u32,
    @builtin(instance_index) instance_index: u32,
) -> PageVertexClipped {
    let geom = page_geometry(vertex_index, instance_index);
    var out: PageVertexClipped;
    out.clip = geom.clip;
    out.uv = geom.uv;
    out.material = geom.material;
    out.planes = page_planes(geom);
    return out;
}

/// 🔴 The page's own clip volume: in-page is `|local| <= w`, so each edge's signed distance is `w ±
/// local`. A dead vertex is already outside the standard volume, but a plane the clipper is given
/// has to agree, or a triangle survives on the strength of the one test that was left unset.
fn page_planes(geom: PageGeom) -> array<f32, 4> {
    if geom.dead {
        return array<f32, 4>(-1.0, -1.0, -1.0, -1.0);
    }
    return array<f32, 4>(
        geom.w + geom.local.x,
        geom.w - geom.local.x,
        geom.w + geom.local.y,
        geom.w - geom.local.y,
    );
}
