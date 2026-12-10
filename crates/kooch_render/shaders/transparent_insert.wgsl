// transparent_insert.wgsl — every transparent fragment offered to its pixel's four layers (#452).
// One pipeline for every material without a clip: nothing is shaded here, only kept or pushed out.
// A material with one gets its own, whose `transparent_keeps` asks its surface.

@group(0) @binding(5) var<storage, read_write> layers: array<atomic<u64>>;
@group(0) @binding(6) var<storage, read_write> overflow: array<atomic<u32>>;

@fragment
fn fs_insert(in: ForwardOut) {
    insert_body(in);
}

// The body, so the mesh path's entry (`transparent_mesh.wgsl`) runs the same insertion.
fn insert_body(in: ForwardOut) {
    if (opaque_covers(in.position) || !transparent_keeps(in)) {
        return;
    }
    let pixel = vec2<u32>(in.position.xy);
    var key = layer_key(in.position.z, in.slot, in.triangle);
    // Insertion from the nearest layer down: each keeps the larger (nearer) of what it held and
    // what arrived, and the smaller moves on. What leaves the last layer is the tail's.
    for (var layer = 0u; layer < LAYERS; layer += 1u) {
        let held = atomicMax(&layers[layer_at(pixel, screen.size.x, layer)], key);
        key = min(held, key);
        if (key == 0lu) {
            return;
        }
    }
    atomicMax(&overflow[0], 1u);
}
