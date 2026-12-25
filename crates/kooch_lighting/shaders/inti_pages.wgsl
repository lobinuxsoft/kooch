/// Where a virtual page lives, or `PAGE_MISS` — one indexed read (#477); the hash walk it replaced
/// cost 10.4 ms of shading against 0.884 ms for the whole shadow track.
fn inti_page_lookup(page: u32) -> u32 {
    if page >= inti_pages.pool.x {
        return PAGE_MISS;
    }
    let stored = inti_page_slots[page * PAGE_READ + PAGE_SLOT];
    if stored == PAGE_ABSENT {
        return PAGE_MISS;
    }
    // 🔴 Resident is not readable: stamp 0 means no content and the atlas answers lit. A miss lets
    // the walk climb, as Unreal; an older stamp still reads, and `PAGE_EMPTY` is a true "cleared".
    if inti_page_slots[page * PAGE_READ + PAGE_STAMP] == 0u {
        return PAGE_MISS;
    }
    return stored - 1u;
}

/// Page PCF by hand, since hardware filters cross page edges: taps clamp to the page, weights cross
/// it. `width` is the footprint in texels (#941, #2124), tent-weighted over `(⌈W⌉ + 1)²` taps.
fn inti_page_filter(
    origin: vec2<f32>,
    layer: i32,
    texel: vec2<f32>,
    receiver: f32,
    // The receiver's depth gradient per texel (#1017). Zero puts every tap back on the pixel's own
    // depth, which is what a scalar bias assumes and what the lamps still pass.
    slope: vec2<f32>,
    page_texels: u32,
    // Where neighbouring pages are, for taps off this one's edge. See `PageGrid`.
    grid: PageGrid,
    width: f32,
) -> f32 {
    let half = width * 0.5;
    // A fractional width's last tap weighs what the tent leaves it; an integer one is as before.
    let taps = u32(ceil(width));
    let last = f32(page_texels) - 1.0;
    let corner = floor(texel - vec2<f32>(half));
    let frac = texel - vec2<f32>(half) - corner;
    // Most footprints sit inside their page: no tap needs the table, so gather four at a time.
    if all(corner >= vec2<f32>(0.0)) && all(corner + f32(taps) <= vec2<f32>(last)) {
        return inti_page_filter_inside(origin, layer, texel, receiver, slope, corner, frac, half);
    }
    var lit = 0.0;
    for (var y = 0u; y <= taps; y = y + 1u) {
        let wy = inti_tap_weight(y, half, frac.y);
        for (var x = 0u; x <= taps; x = x + 1u) {
            let wx = inti_tap_weight(x, half, frac.x);
            let tap = inti_page_tap(
                origin,
                layer,
                corner + vec2<f32>(f32(x), f32(y)),
                page_texels,
                grid,
            );
            let stored = textureLoad(inti_page_atlas, tap.at, tap.layer, 0);
            // 🔴 The tap's own receiver depth, `dot(slope, k)` along the plane — comparing against
            // the pixel's makes tilted surfaces self-shadow. From the tap's CENTRE: its index is a
            // corner, half a texel short, which self-shadowed every slope facing one way (#2008).
            let here = receiver + dot(slope, tap.reach + 0.5 - texel);
            // Reversed-Z: a LARGER stored depth is closer to the light, so it is an occluder.
            // What reaches past the panes in front of the tap: the optical depth the page stored.
            let glass = exp(-textureLoad(inti_page_glass, tap.at, tap.layer, 0).r * PAGE_GLASS_DENSITY);
            let hit = select(glass, 0.0, stored > here);
            lit = lit + hit * wx * wy;
        }
    }
    return lit;
}

/// `inti_page_filter` for a footprint wholly inside its page, with the same weights and per-tap
/// receiver depth: `textureGather` returns a 2×2 block per fetch, so `(W + 1)²` loads become
/// `⌈(W + 1) / 2⌉²`. Taps past the box weigh 0, so a block may overhang it.
fn inti_page_filter_inside(
    origin: vec2<f32>,
    layer: i32,
    texel: vec2<f32>,
    receiver: f32,
    slope: vec2<f32>,
    corner: vec2<f32>,
    frac: vec2<f32>,
    half: f32,
) -> f32 {
    let size = vec2<f32>(textureDimensions(inti_page_atlas));
    let taps = u32(ceil(half * 2.0));
    var lit = 0.0;
    for (var y = 0u; y <= taps; y = y + 2u) {
        let wy = vec2<f32>(inti_tap_weight(y, half, frac.y), inti_tap_weight(y + 1u, half, frac.y));
        for (var x = 0u; x <= taps; x = x + 2u) {
            let wx = vec2<f32>(
                inti_tap_weight(x, half, frac.x),
                inti_tap_weight(x + 1u, half, frac.x),
            );
            let base = corner + vec2<f32>(f32(x), f32(y));
            // The shared corner of the four texels, so the gather picks exactly them.
            let uv = (origin + base + 1.0) / size;
            let depths = textureGather(inti_page_atlas, inti_shadow_point_sampler, uv, layer);
            let glass = exp(
                -textureGather(0, inti_page_glass, inti_shadow_point_sampler, uv, layer)
                    * PAGE_GLASS_DENSITY,
            );
            // Gather order: x = (0, 1), y = (1, 1), z = (1, 0), w = (0, 0).
            // From the taps' centres, as `inti_page_filter`.
            let r = receiver + dot(slope, base + 0.5 - texel);
            let here = vec4<f32>(r + slope.y, r + slope.x + slope.y, r + slope.x, r);
            // Reversed-Z: a LARGER stored depth is closer to the light, so it is an occluder.
            let hit = select(glass, vec4<f32>(0.0), depths > here);
            lit = lit + dot(hit, vec4<f32>(wx.x * wy.y, wx.y * wy.y, wx.y * wy.x, wx.x * wy.x));
        }
    }
    return lit;
}

/// A tap's weight along one axis: a tent over the box's span, integrated over the tap's texel
/// (Castaño's PCF). Softer penumbrae than a box from the same taps; each axis sums to 1.
fn inti_tap_weight(i: u32, half: f32, frac: f32) -> f32 {
    let low = f32(i) - half - frac;
    return inti_tent_cdf(low + 1.0, half) - inti_tent_cdf(low, half);
}

/// The integral of a unit-area tent of half-width `half` from its left foot to `u`.
fn inti_tent_cdf(u: f32, half: f32) -> f32 {
    let t = clamp(u / half, -1.0, 1.0);
    return select(1.0 - 0.5 * (1.0 - t) * (1.0 - t), 0.5 * (1.0 + t) * (1.0 + t), t < 0.0);
}

/// One probe of the sun's atlas: `x` stored depth, `y` this position's depth in the same encoding,
/// `z` 1 when a page was found. Shared by the walk and the march.
fn inti_page_read(p: vec3<f32>, basis: mat3x3<f32>) -> vec3<f32> {
    let base = inti_pages.world.x;
    let side = inti_pages.space.z;
    let page_texels = inti_pages.pool.w;

    var level = sun_level(sun_reach(p, inti_pages.eye.xyz), base, side);

    for (; level < inti_pages.chain.x; level = level + 1u) {
        let along = dot(p - inti_pages.eye.xyz, basis[2])
            + sun_drift(inti_pages.eye.xyz, basis, base, side, level);
        let span = sun_span(inti_pages.world.y, base, level);
        let mine = 1.0 - (along + span) / (2.0 * span);

        let cell = sun_cell(p, inti_pages.eye.xyz, basis, base, side, level);
        let page = inti_pages.views.x * inti_pages.views.y
            + inti_pages.space.w * inti_pages.space.x
            + level * side * side
            + cell.y * side
            + cell.x;
        let slot = inti_page_lookup(page);
        if slot == PAGE_MISS {
            continue;
        }
        let rect = sun_page_rect(level, cell, inti_pages.eye.xyz, basis, base, side);
        let within = (sun_plane(p, basis) - rect.xy) / rect.z + vec2<f32>(0.5);
        let place = page_place(slot, inti_pages.views.z, inti_pages.pool.z, page_texels);
        let texel = clamp(
            floor(within * f32(page_texels)),
            vec2<f32>(0.0),
            vec2<f32>(f32(page_texels) - 1.0),
        );
        let at = vec2<i32>(vec2<f32>(place.xy) + texel);
        let stored = textureLoad(inti_page_atlas, at, i32(place.z), 0);
        return vec3<f32>(stored, mine, 1.0);
    }
    return vec3<f32>(0.0, 0.0, 0.0);
}

/// Rays over the sun's disc. 🔴 One ray is useless: stepping along the sun's axis stays in the same
/// texel, so the rays must open across the source's angular size.
const PAGE_RAYS: u32 = 4u;
const PAGE_STEPS: u32 = 8u;

/// The receiver's step along its normal, as Unreal's `VirtualShadowMapGetNormalBiasLength`: a
/// share of the pixel footprint, so it grows with the texel without a cap or a jump between levels.
fn page_normal_offset(world_position: vec3<f32>) -> f32 {
    return max(0.02, inti_pages.bias.x * distance(world_position, inti_pages.eye.xyz));
}

/// Unreal clamps the receiver-plane bias so a surface turning edge-on cannot extrapolate a tap to any
/// depth. `tan 76°`, what #1017 shipped with.
const RECEIVER_SLOPE_LIMIT: f32 = 4.0;

/// Occlusion by marching rays across the sun's disc: one tap misses occluders outside its texel.
/// Tolerance is the ray's own depth change per step — no bias constant, as Unreal.
fn inti_page_march(
    world_position: vec3<f32>,
    normal: vec3<f32>,
    n_dot_l: f32,
    jitter: f32,
) -> f32 {
    let basis = sun_frame(inti_pages.sun.xyz, inti_pages.anchor, inti_pages.whole);
    let base = inti_pages.world.x;
    let side = inti_pages.space.z;
    // Along the sun's axis, towards it. `basis[2]` points the way the
    // light travels, so the ray runs against it.
    let to_light = -basis[2];

    // 🔴 Ray reach from the level's extent, not the 2000 m orthographic span, whose quadratic steps
    // put the first sample 60 m away.
    let level = sun_level(sun_reach(world_position, inti_pages.eye.xyz), base, side);
    let extent = base * exp2(f32(level));
    let reach = extent;

    // The sun's angular radius, as the tangent of the half-angle. Zero makes every ray identical
    // and the march degenerate, so it has a floor: a disc that small is a hard shadow either way.
    let spread = max(inti.sun_softness, 1e-3);

    // Off the surface by the same step the box reader uses, so the first samples do not read the
    // receiver itself.
    let start = world_position + normal * page_normal_offset(world_position);

    var lit = 0.0;
    for (var r = 0u; r < PAGE_RAYS; r = r + 1u) {
        // Golden-angle spiral over the disc, rotated per pixel so the
        // pattern does not print itself onto flat ground.
        let t = (f32(r) + 0.5) / f32(PAGE_RAYS);
        let angle = f32(r) * 2.39996323 + jitter * 6.2831853;
        let radius = sqrt(t) * spread;
        let dir = normalize(
            to_light + basis[0] * (cos(angle) * radius) + basis[1] * (sin(angle) * radius),
        );

        var blocked = false;
        var previous = -1.0;
        for (var i = 1u; i <= PAGE_STEPS; i = i + 1u) {
            // Quadratic in the step index: dense near the receiver, where contact shadows live and
            // where a miss is most visible, sparse further out.
            let f = f32(i) / f32(PAGE_STEPS);
            let at = start + dir * (f * f * reach);
            let read = inti_page_read(at, basis);
            if read.z == 0.0 {
                continue;
            }
            let reference = read.y;
            if previous >= 0.0 {
                // 🔴 Tolerance from the geometry; the 1.05 slack is Unreal's, or precision makes
                // shadowed regions sparkle.
                let tolerance = abs(reference - previous) * 1.05;
                // 🔴 Reversed-Z: blocked when stored depth exceeds the sample's. Inverted, every ray
                // climbed past its own ground and the frame went uniformly dark.
                if read.x - reference > tolerance {
                    blocked = true;
                    break;
                }
            }
            previous = reference;
        }
        if !blocked {
            lit = lit + 1.0;
        }
    }
    return lit / f32(PAGE_RAYS);
}


/// Sun shadow from the page pool. Near its edge a level mixes with the next one, and the last with
/// no shadow, or each handover draws a line on the ground (#2164).
fn inti_page_shadow(
    world_position: vec3<f32>,
    normal: vec3<f32>,
    to_light: vec3<f32>,
    n_dot_l: f32,
) -> f32 {
    // Which reader answers, from `shadow_page_march`. See
    // `inti_page_march` for what the two ask differently.
    if inti_pages.layer.z != 0u {
        return inti_page_march(world_position, normal, n_dot_l, 0.0);
    }
    let base = inti_pages.world.x;
    let side = inti_pages.space.z;
    let band = inti_pages.eye.w;
    let last = inti_pages.chain.x - 1u;
    let reach = sun_reach(world_position, inti_pages.eye.xyz);
    let edge = sun_edge(reach, base, side);
    if u32(edge) > last {
        return 1.0;
    }
    // The level the marking asked for, and not the finest page at hand: a neighbour's finer page
    // ends in a line of its own.
    let depth = dot(world_position - inti.camera_position, inti.camera_forward);
    let first = inti_pages.views.x * inti_pages.views.y;
    let pushed = inti_page_slots[first * PAGE_READ + PAGE_LOD];
    let wanted = inti_pages.bias.y * abs(depth) * exp2(f32(pushed));
    let octave = sun_octave(reach, wanted, base, side, inti_pages.pool.w);
    let level = min(u32(octave), last);
    let near = inti_page_walk(world_position, normal, level);
    var lit = near.x;
    let coarse = sun_blend(octave, band);
    // A walk that already climbed past this level has read the next one.
    if coarse > 0.0 && level < last && near.y <= f32(level) {
        lit = mix(lit, inti_page_walk(world_position, normal, level + 1u).x, coarse);
    }
    if u32(edge) == last {
        lit = mix(lit, 1.0, sun_blend(edge, band));
    }
    return lit;
}

/// The sun's occlusion from `first` or the first readable level past it: x how lit, y that level.
/// No constant depth bias, as Unreal: the normal step and the receiver plane cover it (#2008).
fn inti_page_walk(world_position: vec3<f32>, normal: vec3<f32>, first: u32) -> vec2<f32> {
    let basis = sun_frame(inti_pages.sun.xyz, inti_pages.anchor, inti_pages.whole);
    let base = inti_pages.world.x;
    let side = inti_pages.space.z;
    let page_texels = inti_pages.pool.w;
    var level = first;

    // 🔴 Jump instead of walk: `cs_lod_offsets` stored how many levels up the first readable page is
    // (Unreal's `LODOffset`). The loop stays for stale hints.
    let floor_cell = sun_cell(world_position, inti_pages.eye.xyz, basis, base, side, level);
    let floor_page = inti_pages.views.x * inti_pages.views.y
        + inti_pages.space.w * inti_pages.space.x
        + level * side * side
        + floor_cell.y * side
        + floor_cell.x;
    if floor_page < inti_pages.pool.x {
        let hint = inti_page_slots[floor_page * PAGE_READ + PAGE_LOD];
        if hint != PAGE_NO_LOD && level + hint < inti_pages.chain.x {
            level = level + hint;
        }
    }

    let step = page_normal_offset(world_position);
    let asked = inti_pages.bias.y * distance(world_position, inti_pages.eye.xyz);
    for (; level < inti_pages.chain.x; level = level + 1u) {
        let extent = base * exp2(f32(level));
        let texel_world = extent / f32(side * page_texels);
        // 🔴 The step is sized for the texel the screen asked for. A level the pool pushed coarser
        // reads a texel `2^bias` wider, and the short step let each caster triangle shadow it (#2128).
        let widen = select(1.0, max(texel_world / asked, 1.0), asked > 0.0);
        let sampled = world_position + normal * step * widen;

        // The plane is ABSOLUTE and the grid is snapped, so a texel's
        // footprint does not slide with the camera. See `sun_centre`.
        let centre = sun_centre(inti_pages.eye.xyz, basis, base, side, level);
        let along = dot(sampled - inti_pages.eye.xyz, basis[2])
            + sun_drift(inti_pages.eye.xyz, basis, base, side, level);
        // Reversed-Z along the sun's axis, matching `page_depth.wgsl`.
        let span = sun_span(inti_pages.world.y, base, level);
        let receiver = 1.0 - (along + span) / (2.0 * span);

        // The same absolute-world key the marking wrote. See `sun_cell`.
        let cell = sun_cell(sampled, inti_pages.eye.xyz, basis, base, side, level);
        // 🔴 The view is the key's high part: two viewports are two clipmaps.
        let page = inti_pages.views.x * inti_pages.views.y
            + inti_pages.space.w * inti_pages.space.x
            + level * side * side
            + cell.y * side
            + cell.x;
        let slot = inti_page_lookup(page);
        if slot == PAGE_MISS {
            continue;
        }

        // Where the point sits inside its own page, in texels.
        let rect = sun_page_rect(level, cell, inti_pages.eye.xyz, basis, base, side);
        let within = (sun_plane(sampled, basis) - rect.xy) / rect.z + vec2<f32>(0.5);
        let place = page_place(slot, inti_pages.views.z, inti_pages.pool.z, page_texels);
        let origin = vec2<f32>(place.xy);
        let layer = i32(place.z);
        let texel = within * f32(page_texels);

        // 🔴 The receiver-plane gradient, in the texels of THIS level. Always on, as Unreal's
        // `ComputeVirtualShadowMapOptimalSlopeBias`.
        let slope = receiver_slope(normal, basis, texel_world, span, RECEIVER_SLOPE_LIMIT);
        let grid = PageGrid(page - cell.y * side - cell.x, cell, side, true);

        // Contact hardening (#2124): reversed-Z along the sun, so depth × 2·span is metres, and
        // the disc widens the shadow by `tan` of its radius per metre of gap.
        if inti_pages.bias.w > 0.0 {
            let lit = inti_page_pcss(
                origin,
                layer,
                texel,
                receiver,
                slope,
                page_texels,
                grid,
                texel_world,
                vec2<f32>(2.0 * span, inti_pages.bias.z),
                0u,
                inti_page_rotation(world_position),
            );
            return vec2<f32>(lit, f32(level));
        }
        // Bilinear PCF, clamped inside the page — see `inti_page_filter` for both halves.
        let lit = inti_page_filter(
            origin,
            layer,
            texel,
            receiver,
            slope,
            page_texels,
            grid,
            max(inti_pages.world.w, 1.0),
        );
        return vec2<f32>(lit, f32(level));
    }
    // No page anywhere in the chain. Lit, not shadowed: a point nobody marked is a point the frame
    // never looked at, and guessing dark there would put shadow where no data exists.
    return vec2<f32>(1.0, f32(level));
}

/// A local light's shadow from the page pool, so lamps past the cube budget still shadow. Walks
/// finest first and never lands coarser than marked; a spot writes the one face `mark_local`
/// assigns.
fn inti_local_page_shadow(
    light: u32,
    is_spot: bool,
    light_position: vec3<f32>,
    // The spot's axis; unread for a point. A spot's one face is aligned with it — see `spot_local`.
    light_direction: vec3<f32>,
    world_position: vec3<f32>,
    normal: vec3<f32>,
    to_light: vec3<f32>,
) -> f32 {
    let side0 = inti_pages.space.z;
    let page_texels = inti_pages.pool.w;
    let stride = inti_pages.space.x;
    let face_pages = inti_pages.space.y;
    // The chain stops where a whole level is one page. Mirrors `PageConfig::levels`.
    let levels = u32(log2(f32(max(side0, 1u)))) + 1u;
    let view_base = inti_pages.views.x * inti_pages.views.y;

    // 🔴 Starts at the floor, not at zero. The marking cannot pick a
    // level below it, so the levels under it hold no pages for anybody —
    // walking them is three table lookups a pixel that can only miss.
    for (var level = local_level_floor(side0 * page_texels); level < levels; level = level + 1u) {
        let side = level_side_of(level, side0);
        let raw = world_position - light_position;
        let distance = max(length(raw), PAGE_NEAR);
        // A 90° face covers `2 * distance` across `side * page_texels` texels — the identity
        // `page_level` inverts.
        let texel_world = 2.0 * distance / f32(side * page_texels);
        // 🔴 The point pair: `INTI_POINT_DEPTH_BIAS` is 4× the sun's. Borrowing the sun's printed
        // the self-shadow square under lamps.
        let sampled = world_position
            + normal * (texel_world * INTI_POINT_NORMAL_BIAS)
            + to_light * INTI_POINT_DEPTH_BIAS;

        var offset = sampled - light_position;
        if is_spot {
            offset = spot_local(light_direction, offset);
        }
        let hit = cube_face(offset);
        let face = select(u32(hit.w), 0u, is_spot);
        let cell = vec2<u32>(
            clamp(hit.xy, vec2<f32>(0.0), vec2<f32>(0.99999)) * f32(side)
        );
        // 🔴 The VIEW is the high part of the key, the same as the sun's: two viewports are two
        // page sets and a lookup without it finds whichever camera marked last.
        // The face's grid at this level, which a penumbra's taps cross into (#2124).
        let grid = PageGrid(
            view_base
                + light * stride
                + face * face_pages
                + local_level_base(level, side0, page_texels),
            cell,
            side,
            false,
        );
        let page = grid.base + cell.y * side + cell.x;
        let slot = inti_page_lookup(page);
        if slot == PAGE_MISS {
            continue;
        }

        // Major-axis depth, as `page_depth.wgsl` stores `PAGE_NEAR / major`; radial distance drifts
        // toward face corners by up to 1.73×.
        let major = max(max(abs(offset.x), abs(offset.y)), abs(offset.z));
        let receiver = clamp(PAGE_NEAR / max(major, PAGE_NEAR), 0.0, 1.0);

        // Where the point sits inside its own cell, in texels.
        let step = 1.0 / f32(side);
        let low = vec2<f32>(cell) * step;
        let within = (hit.xy - low) / step;
        let place = page_place(slot, inti_pages.views.z, inti_pages.pool.z, page_texels);
        let origin = vec2<f32>(place.xy);
        let layer = i32(place.z);
        let texel = within * f32(page_texels);

        // No slope yet, deliberately: a perspective page needs a different derivation, and zero is
        // the old behaviour.
        let slope = vec2<f32>(0.0);

        // The emitting sphere's penumbra (#2124); a zero radius stays on the narrow box.
        let radius = inti_page_lights[light].radius;
        if inti_pages.bias.w > 0.0 && radius > 0.0 {
            return inti_page_pcss(
                origin,
                layer,
                texel,
                receiver,
                slope,
                page_texels,
                grid,
                texel_world,
                vec2<f32>(0.0, radius),
                1u,
                inti_page_rotation(world_position),
            );
        }

        // Bilinear PCF across the face's pages (see `inti_page_filter`); off the face it clamps.
        return inti_page_filter(
            origin,
            layer,
            texel,
            receiver,
            slope,
            page_texels,
            grid,
            max(inti_pages.world.w, 1.0),
        );
    }
    // No page anywhere in the chain: lit, for the same reason the sun's
    // reader is. A point nobody marked is a point the frame never looked
    // at, and guessing dark there puts shadow where no data exists.
    return 1.0;
}

/// Sun occlusion at `world_position`, 1 = lit. Near a cascade split both cascades are sampled and
/// mixed, or the handover draws a line on the ground.
fn inti_shadow(
    world_position: vec3<f32>,
    normal: vec3<f32>,
    to_light: vec3<f32>,
    view_depth: f32,
    n_dot_l: f32,
) -> f32 {
    if (inti.shadows_enabled == 0u) {
        return 1.0;
    }
    // 🔴 Pages replace cascades rather than blending: two techniques disagree at their boundaries
    // and draw a seam.
    if (inti_pages.sun.w > 0.5) {
        return inti_page_shadow(world_position, normal, to_light, n_dot_l);
    }
    let picked = inti_pick_cascade(view_depth);
    let index = u32(picked.x);
    if (index >= 4u) {
        return 1.0;
    }

    var lit = inti_sample_cascade(index, world_position, normal, to_light, n_dot_l);
    if (picked.y <= 0.0) {
        return lit;
    }

    // Inside the overlap band. The last cascade has no successor, so it fades to lit instead — a
    // gradient into "no shadow data" rather than an edge at the end of the world.
    if (index == 3u) {
        return mix(lit, 1.0, picked.y);
    }
    let next = inti_sample_cascade(index + 1u, world_position, normal, to_light, n_dot_l);
    return mix(lit, next, picked.y);
}

// Everything about a shaded point independent of the light, built once per pixel — a struct so
