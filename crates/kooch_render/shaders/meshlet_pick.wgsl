// meshlet_pick.wgsl — what the R64 visibility buffer holds under one point of a view (#2110).
// One thread: the pixel's instance and its distance along the view axis, read back by the CPU.

struct PickUbo {
    pixel: vec2<u32>,
    // The request, 0..1 across the view, handed back so the answer names what it answers.
    at: vec2<f32>,
    near: f32,
    // The producer region's rows lead the instance buffer: below this, a planet's ground.
    rows: u32,
    _pad0: u32,
    _pad1: u32,
}

@group(0) @binding(0) var vbuf64: texture_storage_2d<r64uint, read>;
@group(0) @binding(1) var<uniform> pick: PickUbo;
@group(0) @binding(2) var<storage, read> visible_meshlets: array<vec2<u32>>;
// hit, axis depth, instance, region, at.x, at.y.
@group(0) @binding(3) var<storage, read_write> answer: array<u32, 6>;

// `TRI_ID_BITS` in vbuf64.rs.
const TRI_ID_BITS: u32 = 7u;

@compute @workgroup_size(1)
fn pick_main() {
    let packed = textureLoad(vbuf64, vec2<i32>(pick.pixel)).x;
    answer[4] = bitcast<u32>(pick.at.x);
    answer[5] = bitcast<u32>(pick.at.y);
    let depth = bitcast<f32>(u32(packed >> 32u));
    // Nothing rasterised: the sky, or infinity under reversed-Z.
    if (packed == 0lu || !(depth > 0.0)) {
        answer[0] = 0u;
        answer[1] = 0u;
        answer[2] = 0u;
        answer[3] = 0u;
        return;
    }
    let instance = visible_meshlets[u32(packed) >> TRI_ID_BITS].x;
    answer[0] = 1u;
    // Infinite reversed-Z: depth = near / distance along the view axis.
    answer[1] = bitcast<u32>(pick.near / depth);
    answer[2] = instance;
    answer[3] = u32(instance < pick.rows);
}
