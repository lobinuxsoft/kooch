// The scene's instance rows, as the GI passes read them.

// `MeshInstance` in scene.rs, field for field.
struct SurfelInstance {
    transform: mat4x4<f32>,
    mesh_id: u32,
    material_id: u32,
    lod_bias: f32,
    lod_force_level: i32,
    group_base: u32,
    flags: u32,
    layers: u32,
    // A hash of the draw key: the row's identity while the rows around it reorder.
    tint: u32,
}

@group(0) @binding(15) var<storage, read> instances: array<SurfelInstance>;
