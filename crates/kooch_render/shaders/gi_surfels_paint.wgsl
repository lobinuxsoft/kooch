
// The GI debug views. "GI surfels" (#2149): each pixel blends the colours of the surfels that reach
// it, as their light blends, with a white dot at a centre, magenta where none reaches and grey past
// the surfels' reach, which the far layer lights. "GI cascades" (#2178) is `cascades_color`.
// "GI irradiance" (#2150): what the ambient reads, magenta where it falls back to the sky.
// "GI rays" (#2155): where a few rays from each pixel end, green on screen, blue in the TLAS, orange
// the sunlit terrain, dark red the terrain in shadow, magenta terrain within two field texels of
// the start (a ray hitting the ground it left), grey the sky, mixed by share; the same directions
// every frame, so it holds still. Cyan paints a pixel drawn more than two texels inside the terrain
// field's solid, yellow one floating above it: the field is not where the ground is. The top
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

const PAINT_RAYS: u32 = 8u;
// By `ray_kind`: sky, unused, TLAS, sunlit terrain, terrain in shadow, terrain at the start.
const RAY_COLORS: array<vec3<f32>, 6> = array<vec3<f32>, 6>(
    vec3<f32>(0.15),
    vec3<f32>(0.1, 0.8, 0.2),
    vec3<f32>(0.15, 0.35, 1.0),
    vec3<f32>(1.0, 0.55, 0.1),
    vec3<f32>(0.45, 0.08, 0.05),
    vec3<f32>(1.0, 0.0, 1.0),
);

fn rays_color(pixel: vec2<u32>, world: vec3<f32>, n: vec3<f32>) -> vec3<f32> {
    if terrain_on() {
        let i = field_pick(world);
        if i < FIELD_CASCADES {
            let gap = field_sample(i, world) / gi_field.cascades[i].texel;
            if gap < -2.0 {
                return vec3<f32>(0.0, 1.0, 1.0);
            }
            if gap > 2.0 {
                return vec3<f32>(1.0, 0.9, 0.0);
            }
        }
    }
    let frame_basis = surfel_basis(n);
    let origin = world + n * (surfel_radius(world) * 0.25);
    var rgb = vec3<f32>(0.0);
    for (var k = 0u; k < PAINT_RAYS; k = k + 1u) {
        let h = surfel_hash(pixel.x * 7919u + pixel.y * 104729u + k * 26699u);
        let u = vec2<f32>(f32(h >> 8u), f32(surfel_hash(h) >> 8u)) / 16777216.0;
        let ring = sqrt(max(1.0 - u.x * u.x, 0.0));
        let phi = 6.2831853 * u.y;
        let dir = frame_basis * vec3<f32>(ring * cos(phi), ring * sin(phi), u.x);
        let kind = ray_kind(origin, dir);
        rgb = rgb + RAY_COLORS[min(kind, 5u)];
    }
    return rgb / f32(PAINT_RAYS);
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
    if surfels.mode.x == 3u {
        paint_block(pixel, rays_color(pixel, world, depth_normal(pixel, world)));
        return;
    }
    if beyond_reach(world) {
        paint_block(pixel, vec3<f32>(0.35));
        return;
    }
    if surfels.mode.x == 5u {
        paint_block(pixel, cascades_color(world, depth_normal(pixel, world)));
        return;
    }
    let g = gather(world, depth_normal(pixel, world), false);
    var rgb = vec3<f32>(1.0, 0.0, 1.0);
    if !(g.weight > 0.0) {
        paint_block(pixel, rgb);
        return;
    }
    if surfels.mode.x == 4u {
        // Red newborn, green once through its fade-in (#2166).
        let settled = g.settled / g.weight;
        rgb = mix(vec3<f32>(1.0, 0.1, 0.05), vec3<f32>(0.1, 0.9, 0.2), settled);
    } else if surfels.mode.x == 2u {
        // What the ambient adds to a white surface, through a plain Reinhard.
        let c = g.light / g.weight * surfels.tune.y;
        rgb = mix(rgb, c / (vec3<f32>(1.0) + c), saturate(g.weight));
    } else {
        // Each surfel as a disc of its own light, as W298's view; dark between them.
        let disc = 0.5 * g.near_gap;
        rgb = vec3<f32>(0.02);
        if g.nearest < disc * disc {
            let c = g.near_light * surfels.tune.y;
            rgb = c / (vec3<f32>(1.0) + c);
        }
    }
    paint_block(pixel, rgb);
}
