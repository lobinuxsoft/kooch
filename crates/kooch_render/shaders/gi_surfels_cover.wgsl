
// Per pixel, before the shading (#2149, #2150), after Wicked Engine's surfel_coverageCS: gather the
// surfels whose disc reaches the pixel into the irradiance the shading reads, mark them seen, and
// spawn one where the nearest is farther than the level's spacing and the cover is still thin, as
// W298's placement; its removal thins what is over twice that.

// A newborn's weight ramps in over this many traced frames, so its first noisy rays do not pop; the
// floor keeps a spot only newborns reach lit with their neighbour-seeded light instead of a hole.
const SURFEL_FADE_FRAMES: f32 = 64.0;
const SURFEL_FADE_FLOOR: f32 = 0.05;
// W298's removal: when even a tile's least covered pixel sums more than this, the surfel adding most
// to it goes, with this chance a frame. Without it a camera backing away left a crowd behind, its
// edge a visible cut.
const SURFEL_REMOVE_COVER: f32 = 4.0;
// W298's placement: a spawn only where the cover is under this. Half the removal's, so a spawn can
// never push a tile over it and the two never trade the same surfel back and forth (flicker).
const SURFEL_SPAWN_COVER: f32 = 2.0;
// Cosine floor of the grazing widening, about 87 degrees.
const SURFEL_GRAZE_MIN: f32 = 0.05;
const SURFEL_REMOVE_CHANCE: f32 = 0.25;
// Spawns expected per world cell a frame however near the camera, where many subtiles share a cell.
const SURFEL_SPAWN_PER_CELL: f32 = 3.0;
// A surfel lights a pixel like a decal (#2185): only within `tune.z` metres of its plane, widened by
// this many pixel footprints of depth imprecision and never past the old fraction of its radius.
const SURFEL_SLAB_PIXELS: f32 = 4.0;
const SURFEL_SLAB_MAX: f32 = 0.7;
// The decal's facing floor near the camera; broad levels drop it, their pixel normals are noise.
const SURFEL_FACING_MIN: f32 = 0.3;
const SURFEL_SUBTILE: u32 = 8u;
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
    // The spawn's and removal's measure, as W298's coverage: smoothstep(facing · linear falloff),
    // summed; and the surfel adding most to it.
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

// The surfels of `world`'s level and the two either side, as Wicked's gather.
fn gather(world: vec3<f32>, n: vec3<f32>, mark: bool) -> Gather {
    var g = Gather(vec3<f32>(0.0), 0.0, 0.0, 0u, 0.0, 1e30, vec3<f32>(0.0), 0.0, vec3<f32>(0.0), vec3<f32>(0.0), 0.0, 0.0);
    let base = level_of(world);
    // A grazing pixel's depth error along the normal grows as the view flattens onto it.
    let toward = surfels.eye.xyz - world;
    let graze = max(abs(dot(normalize(toward), n)), SURFEL_GRAZE_MIN);
    let footprint = surfels.eye.w * length(toward) / graze;
    let slab = surfels.tune.z + footprint * SURFEL_SLAB_PIXELS;
    let lo = select(0u, base - 1u, base > 0u);
    let hi = min(base + 1u, SURFEL_LEVELS - 1u);
    for (var level = lo; level <= hi; level = level + 1u) {
        let k = cell_index(cell_of(world, level), level);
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
            let broad = saturate((f32(level) - SURFEL_BROAD_FROM) / SURFEL_BROAD_SPAN);
            // Off its slab it is another surface's surfel: it neither counts as a neighbour here
            // nor is seen from here.
            let plane = saturate(1.0 - abs(dot(d, sn)) / min(slab, s.w * SURFEL_SLAB_MAX));
            if !(facing > SURFEL_FACING_MIN * (1.0 - broad)) || !(plane > 0.0) {
                continue;
            }
            if mark {
                surfel_meta[slot].z = surfels.life.x;
            }
            // webgiya's radial occlusion: what the surfel's rays found nearer than here is a wall.
            // A surfel walled off from here does not cover it either, or the hole never spawns one.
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
            let covers = smoothstep(0.0, 1.0, saturate(facing) * saturate(1.0 - dist / s.w));
            g.cover = g.cover + covers;
            if covers > g.top_cover {
                g.top_cover = covers;
                g.top = slot;
            }
            if facing > 0.5 && d2 < g.nearest {
                g.nearest = d2;
                g.near_light = surfel_irradiance(slot, sn);
                g.near_gap = s.w * spacing(level_of_radius(s.w));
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

var<workgroup> spawn_key: array<atomic<u32>, 4>;
// The tile's least covered pixel: f16 coverage over the lane.
var<workgroup> crowd_key: atomic<u32>;
// The tile's covered light, summed down to [0], for the pixels no surfel reaches yet (#2168).
var<workgroup> tile_lit: array<vec4<f32>, 256>;

@compute @workgroup_size(16, 16, 1)
fn gi_cover(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_id) local: vec3<u32>,
    @builtin(local_invocation_index) lane: u32,
) {
    if lane < 4u {
        atomicStore(&spawn_key[lane], SURFEL_NO_KEY);
    }
    if lane == 0u {
        atomicStore(&crowd_key, SURFEL_NO_KEY);
    }
    workgroupBarrier();
    let pixel = id.xy;
    let subtile = (local.y / SURFEL_SUBTILE) * 2u + local.x / SURFEL_SUBTILE;
    var key = SURFEL_NO_KEY;
    var world = vec3<f32>(0.0);
    var n = vec3<f32>(0.0, 1.0, 0.0);
    var g = Gather(vec3<f32>(0.0), 0.0, 0.0, 0u, 0.0, 1e30, vec3<f32>(0.0), 0.0, vec3<f32>(0.0), vec3<f32>(0.0), 0.0, 0.0);
    var level = 0u;
    let inside = all(pixel < surfels.size.xy);
    var reached = false;
    var out = vec4<f32>(0.0);
    var history = vec4<f32>(0.0, 0.0, 0.0, -1.0);
    var far_lit = vec4<f32>(0.0);
    if inside {
        let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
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
            // Uncovered pixels count too: a tile with a hole is not over-covered.
            atomicMin(&crowd_key, ((pack2x16float(vec2<f32>(g.cover, 0.0)) & 0xffffu) << 16u) | lane);
            if g.weight > 0.0 {
                var light = accumulate(g.light / g.weight, world);
                light = mix(light, far_lit.rgb, far_lit.w);
                // Any reach is trusted: a newborn starts from its neighbours' light or the sky's, so
                // a trust that dropped as one spawned only flashed the sky's brighter fallback.
                out = vec4<f32>(light, 1.0);
                history = vec4<f32>(light, distance(world, surfels.eye.xyz));
            }
            level = level_of(world);
            let crowd = atomicLoad(&grid[cell_index(cell_of(world, level), level)]);
            // A grazing pixel's position is too imprecise to anchor a surfel (src-dgi).
            let toward = normalize(surfels.eye.xyz - world);
            if crowd < SURFEL_CELL_LIMIT && dot(toward, n) > 0.05 {
                let noise = surfel_hash(pixel.x + pixel.y * surfels.size.x + surfels.life.x * 7919u);
                key = (min(u32(g.cover * 64.0), 0xffffu) << 16u) | ((noise & 0xffu) << 8u) | lane;
                atomicMin(&spawn_key[subtile], key);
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
    let crowd = atomicLoad(&crowd_key);
    if crowd != SURFEL_NO_KEY && (crowd & 0xffffu) == lane && g.cover > SURFEL_REMOVE_COVER
        && hash01(lane ^ (surfels.life.x * 2246822519u) ^ (id.x * 3266489917u)) < SURFEL_REMOVE_CHANCE {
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
    if key == SURFEL_NO_KEY || key != atomicLoad(&spawn_key[subtile]) {
        return;
    }
    let radius = surfel_radius(world);
    let gap = radius * spacing(level);
    if g.nearest < gap * gap || !(g.cover < SURFEL_SPAWN_COVER) {
        return;
    }
    let span = f32(SURFEL_SUBTILE) * surfels.eye.w * distance(world, surfels.eye.xyz);
    let odds = saturate(SURFEL_SPAWN_PER_CELL * (span / radius) * (span / radius));
    if hash01(key ^ (surfels.life.x * 2654435761u)) > odds {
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
    var e = sky_radiance(n);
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
