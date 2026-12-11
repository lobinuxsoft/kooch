
// The GI debug views. "GI surfels" (#2149): each pixel blends the colours of the surfels that reach
// it, as their light blends, with a white dot at a centre and magenta where none reaches.
// "GI irradiance" (#2150): what the ambient reads, magenta where it falls back to the sky. The top
// rows are the ledger: green while alive + dead = capacity, red when a slot was lost or handed out
// twice, orange when a cell list overflowed.

fn ledger_color(pixel: vec2<u32>) -> vec3<f32> {
    let alive = atomicLoad(&state[STATE_NEXT]);
    let dead = atomicLoad(&state[STATE_DEAD]);
    let cap = i32(capacity());
    let filled = (f32(pixel.x) + 0.5) / f32(surfels.size.x) <= f32(alive) / f32(max(cap, 1));
    if filled {
        return select(vec3<f32>(0.9, 0.1, 0.1), vec3<f32>(0.1, 0.85, 0.2), alive + dead == cap);
    }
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

@compute @workgroup_size(16, 16, 1)
fn gi_paint(@builtin(global_invocation_id) id: vec3<u32>) {
    let pixel = id.xy;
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
    let g = gather(world, depth_normal(pixel, world), false);
    var rgb = vec3<f32>(1.0, 0.0, 1.0);
    if !(g.weight > 0.0) {
        paint_block(pixel, rgb);
        return;
    }
    if surfels.mode.x == 2u {
        // What the ambient adds to a white surface, through a plain Reinhard.
        let c = g.light / g.weight * surfels.tune.y;
        rgb = mix(rgb, c / (vec3<f32>(1.0) + c), saturate(g.weight));
    } else {
        rgb = g.tint / g.weight;
        let dot_size = cell_size(level_of(world)) * 0.1;
        if g.nearest < dot_size * dot_size {
            rgb = vec3<f32>(1.0);
        }
    }
    paint_block(pixel, rgb);
}
