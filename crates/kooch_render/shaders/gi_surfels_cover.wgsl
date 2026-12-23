
// Per pixel, before the shading (#2149, #2150): gather the surfels whose disc reaches the pixel into
// the irradiance the shading reads and mark them seen; then, as W298 SurfelGI's
// `SurfelGenerationPass` (MIT), each 16×16 tile spawns one surfel at a time and removes the top one
// over its least covered pixel, both on the tile's turn.

// A newborn's weight ramps in over this many traced frames, so its first noisy rays do not pop; the
// floor keeps a spot only newborns reach lit with their neighbour-seeded light instead of a hole.
const SURFEL_FADE_FRAMES: f32 = 64.0;
const SURFEL_FADE_FLOOR: f32 = 0.05;
// The spacing decides where surfels go; W298's covers only bound them: none spawns over the first, a
// tile removes over the second, and the gap between keeps the two from trading one (flicker).
const SURFEL_SPAWN_COVER: f32 = 3.0;
const SURFEL_REMOVE_COVER: f32 = 4.0;
// A cover tile's side in pixels: `gi_cover`'s workgroup, `TILE` in pass.rs.
const SURFEL_TILE: u32 = 16u;
// Cosine floor of the grazing widening, about 87 degrees.
const SURFEL_GRAZE_MIN: f32 = 0.05;
// A surfel lights a pixel like a decal (#2185): only within `tune.z` metres of its plane, widened by
// this many pixel footprints of depth imprecision and never past the old fraction of its radius.
const SURFEL_SLAB_PIXELS: f32 = 4.0;
const SURFEL_SLAB_MAX: f32 = 0.7;
// The decal's facing floor near the camera; broad levels drop it, their pixel normals are noise.
const SURFEL_FACING_MIN: f32 = 0.3;
// What a consistent history keeps of the fresh gather a frame, and how fast a disagreeing one gives
// way to it, as Wicked's coverage pass.
const SURFEL_TEMPORAL_BLEND: f32 = 0.2;
const SURFEL_TEMPORAL_REJECT: f32 = 2.0;
// Relative distance past which the history under a pixel was another surface: a reveal.
const SURFEL_DISOCCLUSION: f32 = 0.05;
// Levels over which the facing weight gives way to a flat one: a far surfel spans rough ground whose
// per-pixel normal is noise, and its SH, read with that normal, already carries the direction.
const SURFEL_BROAD_FROM: f32 = 6.0;
const SURFEL_BROAD_SPAN: f32 = 6.0;

// Over the last quarter before the far layer takes over, its light and how much of it to blend in,
// so the hand-over has no edge.
fn far_near(world: vec3<f32>, n: vec3<f32>) -> vec4<f32> {
    let start = far.north.w;
    let d = distance(world, surfels.eye.xyz);
    if far.count == 0u || !(start > 0.0) || d < start * 0.75 {
        return vec4<f32>(0.0);
    }
    let f = far_irradiance(world, n);
    return vec4<f32>(f.rgb, f.w * smoothstep(start * 0.75, start, d));
}

// Whether this frame is the tile's turn to spawn or remove. Tiles acting together do not see each
// other's surfels, so W298's random chance let neighbours overshoot both thresholds and trade surfels
// forever; the phase groups of parallel Poisson-disk sampling keep them `reach` pixels apart.
fn tile_turn(pixel: vec2<u32>, reach: f32) -> bool {
    let side = clamp(u32(ceil(reach / f32(SURFEL_TILE))) + 1u, 2u, 8u);
    let f = surfels.life.x % (side * side);
    return all((pixel / SURFEL_TILE) % side == vec2<u32>(f % side, f / side));
}

// Last frame's light at `world`, w 1 when it is the same surface's.
fn reproject(world: vec3<f32>) -> vec4<f32> {
    if surfels.mode.z == 0u {
        return vec4<f32>(0.0);
    }
    let uv = clip_uv(surfels.last_clip, world);
    if !in_frame(uv) {
        return vec4<f32>(0.0);
    }
    let dims = vec2<f32>(textureDimensions(history_in));
    let h = textureLoad(history_in, vec2<u32>(uv.xy * dims), 0);
    let expected = distance(world, surfels.last_eye.xyz);
    // NaN fails both comparisons and is turned away with the reveal.
    if !(abs(h.a - expected) <= expected * SURFEL_DISOCCLUSION) || !all(h.rgb >= vec3<f32>(0.0)) {
        return vec4<f32>(0.0);
    }
    return vec4<f32>(h.rgb, 1.0);
}

// The fresh gather over a reprojected history that agrees with it; a disagreeing one, a lighting
// change or a bad reprojection, falls back to the fresh value instead of ghosting.
fn accumulate(fresh: vec3<f32>, world: vec3<f32>) -> vec3<f32> {
    let h = reproject(world);
    if h.w == 0.0 {
        return fresh;
    }
    let a = dot(h.rgb, SURFEL_LUMA);
    let b = dot(fresh, SURFEL_LUMA);
    let rel = abs(a - b) / max(a + b, 1e-4);
    let alpha = mix(SURFEL_TEMPORAL_BLEND, 1.0, saturate(rel * SURFEL_TEMPORAL_REJECT));
    return mix(h.rgb, fresh, alpha);
}

struct Gather {
    light: vec3<f32>,
    weight: f32,
    // The spawn's and removal's measure, as W298's coverage: smoothstep(facing · linear falloff) of
    // every surfel facing the pixel within its radius, summed; and the surfel adding most to it.
    cover: f32,
    top: u32,
    top_cover: f32,
    // Squared distance to the nearest surfel facing the same way; the debug view draws it as a disc
    // of its own light, sized to its spawn gap so neighbours do not overlap.
    nearest: f32,
    near_light: vec3<f32>,
    near_gap: f32,
    // The debug view's colour, weighted like the light.
    tint: vec3<f32>,
    // The albedo the surfels learnt, weighted like the light, and the weight of those that did.
    albedo: vec3<f32>,
    known: f32,
    // How far its surfels are through their fade-in, weighted like the light: the age view.
    settled: f32,
}

fn surfel_color(slot: u32) -> vec3<f32> {
    let h = surfel_hash(slot + 1u);
    let rgb = vec3<f32>(vec3<u32>(h, h >> 8u, h >> 16u) & vec3<u32>(0xffu)) / 255.0;
    return rgb * 0.8 + vec3<f32>(0.2);
}

// The surfels listed in `world`'s froxel, as Wicked's gather reads its cell.
fn gather(world: vec3<f32>, n: vec3<f32>, mark: bool) -> Gather {
    var g = Gather(vec3<f32>(0.0), 0.0, 0.0, 0u, 0.0, 1e30, vec3<f32>(0.0), 0.0, vec3<f32>(0.0), vec3<f32>(0.0), 0.0, 0.0);
    // A grazing pixel's depth error along the normal grows as the view flattens onto it.
    let toward = surfels.eye.xyz - world;
    let graze = max(abs(dot(normalize(toward), n)), SURFEL_GRAZE_MIN);
    let footprint = surfels.eye.w * length(toward) / graze;
    let slab = surfels.tune.z + footprint * SURFEL_SLAB_PIXELS;
    {
        let k = froxel_of(world);
        let first = cell_first(k);
        let last = min(first + min(atomicLoad(&grid[k]), 2u * SURFEL_CELL_LIMIT), surfels.life.y);
        for (var i = first; i < last; i = i + 1u) {
            let slot = items[i];
            let s = place[slot];
            let d = world - s.xyz;
            let d2 = dot(d, d);
            let r2 = s.w * s.w;
            if !(d2 < r2) {
                continue;
            }
            let m = surfel_meta[slot];
            let sn = oct_unpack(m.x);
            let facing = dot(n, sn);
            if !(facing > 0.0) {
                continue;
            }
            // W298's coverage counts every facing surfel; the slab, facing floor and walls below
            // only weigh its light, or a corner they turn away never gets a spawn.
            let covers = smoothstep(0.0, 1.0, facing * saturate(1.0 - sqrt(d2) / s.w));
            g.cover = g.cover + covers;
            if covers > g.top_cover {
                g.top_cover = covers;
                g.top = slot;
            }
            if mark {
                surfel_meta[slot].z = surfels.life.x;
            }
            let broad = saturate((radius_level(s.w) - SURFEL_BROAD_FROM) / SURFEL_BROAD_SPAN);
            // Off its slab it is another surface's surfel: its light does not reach here.
            let plane = saturate(1.0 - abs(dot(d, sn)) / min(slab, s.w * SURFEL_SLAB_MAX));
            if !(facing > SURFEL_FACING_MIN * (1.0 - broad)) || !(plane > 0.0) {
                continue;
            }
            // webgiya's radial occlusion: what the surfel's rays found nearer than here is a wall.
            let dist = sqrt(d2);
            var seen = 1.0;
            if dist > 1e-4 {
                seen = radial_visibility(slot, d / dist, sn, dist, true);
            }
            if !(seen > 0.0) {
                continue;
            }
            var falloff = 1.0 - d2 / r2;
            falloff = falloff * falloff;
            if facing > 0.5 && d2 < g.nearest {
                g.nearest = d2;
                g.near_light = surfel_irradiance(slot, sn);
                g.near_gap = spacing(s.w);
            }
            let fade = max(saturate(f32(m.y & 0xffu) / SURFEL_FADE_FRAMES), SURFEL_FADE_FLOOR);
            let spatial = falloff * mix(facing * facing, 1.0, broad) * plane;
            let w = spatial * fade * seen;
            if w > 0.0 {
                g.light = g.light + w * surfel_irradiance(slot, n);
                g.weight = g.weight + w;
                g.tint = g.tint + w * surfel_color(slot);
                g.settled = g.settled + w * saturate(f32(m.y & 0xffu) / SURFEL_FADE_FRAMES);
                let albedo = unpack4x8unorm(surfel_albedo[slot]);
                g.albedo = g.albedo + (w * albedo.a) * albedo.rgb;
                g.known = g.known + w * albedo.a;
            }
        }
    }
    return g;
}

// The tile's least covered pixel, as W298's `groupShareMinCoverage`: f16 coverage, a random byte
// that breaks ties, then the lane.
var<workgroup> least_key: atomic<u32>;
// The tile's pixel farthest from any surfel, packed alike: Mitchell's best candidate, the one to spawn.
var<workgroup> lone_key: atomic<u32>;
// The tile's covered light, summed down to [0], for the pixels no surfel reaches yet (#2168).
var<workgroup> tile_lit: array<vec4<f32>, 256>;

@compute @workgroup_size(16, 16, 1)
fn gi_cover(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    if lane == 0u {
        atomicStore(&least_key, SURFEL_NO_KEY);
        atomicStore(&lone_key, SURFEL_NO_KEY);
    }
    workgroupBarrier();
    let pixel = id.xy;
    var depth = 0.0;
    var world = vec3<f32>(0.0);
    var n = vec3<f32>(0.0, 1.0, 0.0);
    var g = Gather(vec3<f32>(0.0), 0.0, 0.0, 0u, 0.0, 1e30, vec3<f32>(0.0), 0.0, vec3<f32>(0.0), vec3<f32>(0.0), 0.0, 0.0);
    let inside = all(pixel < surfels.size.xy);
    var reached = false;
    var out = vec4<f32>(0.0);
    var history = vec4<f32>(0.0, 0.0, 0.0, -1.0);
    var far_lit = vec4<f32>(0.0);
    if inside {
        depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
        // Reversed-Z: zero is the sky, which neither reads nor spawns.
        if depth > 0.0 && beyond_reach(world_at(pixel, depth)) {
            world = world_at(pixel, depth);
            far_lit = far_irradiance(world, depth_normal(pixel, world));
            if far_lit.w > 0.0 {
                out = vec4<f32>(far_lit.rgb, 1.0);
                history = vec4<f32>(far_lit.rgb, distance(world, surfels.eye.xyz));
            }
        } else if depth > 0.0 {
            reached = true;
            world = world_at(pixel, depth);
            n = depth_normal(pixel, world);
            g = gather(world, n, true);
            far_lit = far_near(world, n);
            let noise = surfel_hash(pixel.x + pixel.y * surfels.size.x + surfels.life.x * 7919u);
            let cover = pack2x16float(vec2<f32>(g.cover, 0.0)) & 0xffffu;
            atomicMin(&least_key, (cover << 16u) | ((noise & 0xffu) << 8u) | lane);
            let near = 1.0 - saturate(sqrt(g.nearest) / surfel_radius(world));
            atomicMin(&lone_key, (u32(near * 65534.0) << 16u) | ((noise & 0xffu) << 8u) | lane);
            if g.weight > 0.0 {
                var light = accumulate(g.light / g.weight, world);
                light = mix(light, far_lit.rgb, far_lit.w);
                // Any reach is trusted: a newborn starts from its neighbours' light or the sky's, so
                // a trust that dropped as one spawned only flashed the sky's brighter fallback.
                out = vec4<f32>(light, 1.0);
                history = vec4<f32>(light, distance(world, surfels.eye.xyz));
            }
        }
    }
    tile_lit[lane] = select(vec4<f32>(0.0), vec4<f32>(out.rgb, 1.0), out.a > 0.0);
    workgroupBarrier();
    for (var s = 128u; s > 0u; s = s >> 1u) {
        if lane < s {
            tile_lit[lane] = tile_lit[lane + s] + tile_lit[lane];
        }
        workgroupBarrier();
    }
    let tile = tile_lit[0];
    let least = atomicLoad(&least_key);
    let chosen = least != SURFEL_NO_KEY && (least & 0xffu) == lane;
    // `tune.x` is the radius in pixels: past it one tile's surfel does not cover another's.
    if chosen && g.cover > SURFEL_REMOVE_COVER && tile_turn(pixel, surfels.tune.x) {
        surfel_meta[g.top].y = surfel_meta[g.top].y | SURFEL_CROWDED;
    }
    // Uncovered floor takes its tile's light: the sky is far brighter than a shadow, so falling
    // back to it painted a bright trail wherever the camera revealed ground (#2168).
    if reached && out.a == 0.0 && tile.w > 0.0 {
        let fill = tile.rgb / tile.w;
        out = vec4<f32>(fill, 1.0);
        history = vec4<f32>(fill, distance(world, surfels.eye.xyz));
    } else if reached && out.a == 0.0 {
        let fill = far_irradiance(world, n);
        if fill.w > 0.0 {
            out = vec4<f32>(fill.rgb, 1.0);
            history = vec4<f32>(fill.rgb, distance(world, surfels.eye.xyz));
        }
    }
    if inside {
        textureStore(irradiance_out, vec2<i32>(pixel), out);
        textureStore(history_out, vec2<i32>(pixel), history);
    }
    let loneliest = atomicLoad(&lone_key);
    if loneliest == SURFEL_NO_KEY || (loneliest & 0xffu) != lane || g.cover > SURFEL_SPAWN_COVER
        || !tile_turn(pixel, surfels.tune.x * surfels.tune.w) {
        return;
    }
    // A grazing pixel's position is too imprecise to anchor a surfel (src-dgi).
    if !(dot(normalize(surfels.eye.xyz - world), n) > 0.05) || atomicLoad(&grid[froxel_of(world)]) >= SURFEL_CELL_LIMIT {
        return;
    }
    let radius = surfel_radius(world);
    // Poisson-disk spacing: closer than the gap `redundant` would recycle it and the spot would spawn
    // again. Only a surfel that lights this pixel counts, so corners and walls still fill.
    let gap = spacing(radius);
    if g.nearest < gap * gap {
        return;
    }
    if atomicAdd(&state[STATE_SPAWNED], 1) >= i32(capacity() / 8u) {
        return;
    }
    // Only pops in this pass, so a failed pop handing its count back cannot hand out a slot twice.
    let top = atomicSub(&state[STATE_DEAD], 1);
    if top <= 0 {
        atomicAdd(&state[STATE_DEAD], 1);
        return;
    }
    let slot = lists[dead_base() + u32(top - 1)];
    let at = u32(atomicAdd(&state[STATE_NEXT], 1));
    lists[surfels.life.w + at] = slot;
    place[slot] = vec4<f32>(world, radius);
    anchor_to(slot, row_at(pixel), world, n);
    // Learnt after the shading, by the rays this same frame.
    surfel_albedo[slot] = 0u;
    slg_clear(slot);
    for (var i = 0u; i < DEPTH_TEXELS * DEPTH_TEXELS; i = i + 1u) {
        radial[depth_base(slot) + i] = vec4<f32>(0.0);
    }
    // Seeded with what its neighbours gave this pixel: uniform light L is mean L, direction L n / 2.
    // Without neighbours, the tile's light; the sky only when the whole tile is uncovered.
    var seeded = 0u;
    var e = open_sky(world, n);
    if g.weight > 0.0 {
        e = g.light / g.weight;
        seeded = 2u;
    } else if tile.w > 0.0 {
        e = tile.rgb / tile.w;
        seeded = 1u;
    } else {
        let f = far_irradiance(world, n);
        e = mix(e, f.rgb, f.w);
    }
    let base = slot * 3u;
    sh[base] = sh_pack(vec4<f32>(e.r, 0.5 * e.r * n));
    sh[base + 1u] = sh_pack(vec4<f32>(e.g, 0.5 * e.g * n));
    sh[base + 2u] = sh_pack(vec4<f32>(e.b, 0.5 * e.b * n));
    surfel_meta[slot] = vec4<u32>(oct_pack(n), 0u, surfels.life.x, seeded);
    estimate_store(slot, Estimate(e, vec3<f32>(0.0), 0.0, 1.0));
}
