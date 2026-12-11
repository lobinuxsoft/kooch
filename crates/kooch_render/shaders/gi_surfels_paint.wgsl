
// The GI debug views. "GI surfels" (#2149): each pixel takes the colour of the surfel that covers it
// most, a white dot at every centre, magenta where none does. "GI irradiance" (#2150): what the
// ambient reads, magenta where it falls back to the sky. The top rows are the ledger: green while
// alive + free = capacity, red when a slot was lost or handed out twice.

fn surfel_color(slot: u32) -> vec3<f32> {
    let h = surfel_hash(slot + 1u);
    let rgb = vec3<f32>(vec3<u32>(h, h >> 8u, h >> 16u) & vec3<u32>(0xffu)) / 255.0;
    return rgb * 0.8 + vec3<f32>(0.2);
}

fn ledger_color(pixel: vec2<u32>) -> vec3<f32> {
    let alive = atomicLoad(&state[STATE_ALIVE]) + atomicLoad(&state[STATE_SPAWNED]);
    let free = atomicLoad(&state[STATE_HEAD]);
    let capacity = i32(surfels.life.x);
    let filled = (f32(pixel.x) + 0.5) / f32(surfels.size.x) <= f32(alive) / f32(max(capacity, 1));
    if filled {
        return select(vec3<f32>(0.9, 0.1, 0.1), vec3<f32>(0.1, 0.85, 0.2), alive + free == capacity);
    }
    // Orange when a tile's list overflowed and dropped surfels.
    return select(vec3<f32>(0.08), vec3<f32>(0.9, 0.5, 0.0), atomicLoad(&state[STATE_DROPPED]) > 0);
}

// The block of output pixels one render pixel covers, filled whole.
fn paint_block(pixel: vec2<u32>, rgb: vec3<f32>) {
    let scale = surfels.paint.xy;
    let size = vec2<u32>(surfels.paint.zw);
    let lo = vec2<u32>(floor(vec2<f32>(pixel) * scale));
    let hi = min(vec2<u32>(ceil(vec2<f32>(pixel + vec2<u32>(1u)) * scale)), size);
    for (var y = lo.y; y < hi.y; y = y + 1u) {
        for (var x = lo.x; x < hi.x; x = x + 1u) {
            textureStore(color_out, vec2<i32>(vec2<u32>(x, y)), vec4<f32>(rgb, 1.0));
        }
    }
}

@compute @workgroup_size(SURFEL_TILE, SURFEL_TILE, 1)
fn gi_paint(
    @builtin(workgroup_id) group: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    let listed = load_tile(group.y * surfels.size.z + group.x, lane);
    let pixel = group.xy * SURFEL_TILE + local.xy;
    if any(pixel >= surfels.size.xy) {
        return;
    }
    if pixel.y < 4u {
        paint_block(pixel, ledger_color(pixel));
        return;
    }
    let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
    if depth <= 0.0 {
        return;
    }
    let world = world_at(pixel, depth);
    var strongest = 0.0;
    var owner = 0u;
    for (var i = 0u; i < listed; i = i + 1u) {
        let w = surfel_weight(i, world);
        if w > strongest {
            strongest = w;
            owner = i;
        }
    }
    var rgb = vec3<f32>(1.0, 0.0, 1.0);
    if surfels.mode.x == 2u {
        let gi = resolve_pixel(pixel, listed);
        if gi.a > 0.0 {
            // What the ambient adds to a white surface, through a plain Reinhard.
            let c = gi.rgb * surfels.tune.y;
            rgb = mix(rgb, c / (vec3<f32>(1.0) + c), gi.a);
        }
    } else if strongest > 0.0 {
        rgb = surfel_color(near_slot[owner]) * (0.3 + 0.7 * strongest);
        let s = near_place[owner];
        if distance(world, s.xyz) < s.w * 0.12 {
            rgb = vec3<f32>(1.0);
        }
    }
    paint_block(pixel, rgb);
}
