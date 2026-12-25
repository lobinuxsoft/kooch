// gi_split_normals.wgsl: each pixel's vertex normal out of the visibility buffer, for the split
// cascades. Appended to `surface_reconstruct.wgsl`, which reads `camera` and `screen`.

struct NormalFrame {
    view_proj: mat4x4<f32>,
    eye: vec4<f32>,
    size: vec2<u32>,
    pad: vec2<u32>,
}

@group(0) @binding(0) var vbuf64: texture_storage_2d<r64uint, read>;
// One buffer under the two names the reconstruction asks for.
@group(0) @binding(1) var<uniform> camera: NormalFrame;
@group(0) @binding(2) var<uniform> screen: NormalFrame;
@group(0) @binding(3) var normals_out: texture_storage_2d<r32uint, write>;

// Three.js PR 35349's rule: the vertex normal on the side of the visible face, not turned to the eye,
// which would push a smooth normal at a grazing angle into the surface; the flat one without it.
@compute @workgroup_size(8, 8)
fn split_normals(@builtin(global_invocation_id) id: vec3<u32>) {
    if any(id.xy >= screen.size) {
        return;
    }
    let packed = textureLoad(vbuf64, vec2<i32>(id.xy)).x;
    if (packed >> 32u) == 0lu {
        textureStore(normals_out, vec2<i32>(id.xy), vec4<u32>(0u));
        return;
    }
    let ids = u32(packed);
    let tri = ids & 0x7Fu;
    let visible = visible_meshlets[ids >> 7u];
    let inst = instances[visible.x];
    let desc = meshlet_at(visible.y);
    let g0 = global_vertex_id(visible.y, desc, tri, 0u);
    let g1 = global_vertex_id(visible.y, desc, tri, 1u);
    let g2 = global_vertex_id(visible.y, desc, tri, 2u);
    let p0 = corner_world_position(inst, g0);
    let p1 = corner_world_position(inst, g1);
    let p2 = corner_world_position(inst, g2);

    let toward = screen.eye.xyz - p0.xyz;
    let face = cross(p1.xyz - p0.xyz, p2.xyz - p0.xyz);
    let facing = select(-face, face, dot(face, toward) >= 0.0);

    let at = frag_coord_to_ndc(vec2<f32>(id.xy) + vec2<f32>(0.5));
    let step = 2.0 / vec2<f32>(screen.size);
    let part = compute_partial_derivatives(array<vec4<f32>, 3>(p0, p1, p2), at, step).barycentrics;
    var smooth_normal = corner_world_normal(inst, g0) * part.x
        + corner_world_normal(inst, g1) * part.y
        + corner_world_normal(inst, g2) * part.z;
    // A distant terrain face is lit by its tile's (#2067), and gathers with the same.
    let tiled = face_point(visible.y, desc, tri, part);
    if tiled.tile != NO_TILE {
        smooth_normal = (inst.transform * vec4<f32>(face_normal(tiled), 0.0)).xyz;
    }

    var normal = toward;
    if dot(facing, facing) > 0.0 {
        normal = facing;
    }
    // False for a NaN too, from a triangle seen edge on.
    if dot(smooth_normal, smooth_normal) > 1e-12 {
        normal = select(smooth_normal, -smooth_normal, dot(smooth_normal, facing) < 0.0);
    }
    let packed_normal = pack2x16unorm(octa_encode(normalize(normal)));
    textureStore(normals_out, vec2<i32>(id.xy), vec4<u32>(packed_normal, 0u, 0u, 0u));
}
