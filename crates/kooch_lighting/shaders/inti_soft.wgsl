
// Contact-hardening page shadows (#2124): PCSS with a sparse disc, so a penumbra metres wide costs
// the same taps as a narrow one. The disc turns per pixel and per frame; the temporal resolve
// averages the turns.

/// Taps of the blocker search and of the wide filter.
const PAGE_SOFT_TAPS: u32 = 16u;
/// Widths up to this many texels go through the dense tent, which has no noise.
const PAGE_DENSE_WIDTH: f32 = 4.0;

/// The page grid a sample's page sits in, so a tap off its edge finds the neighbour: `base` is the
/// page id of cell (0, 0). The sun's clipmap wraps; a lamp's face does not, and a tap off the face
/// is not held. `PAGE_UNLISTED` base: no lookup.
struct PageGrid {
    base: u32,
    cell: vec2<u32>,
    side: u32,
    wrap: bool,
}

/// Where a tap `raw` texels from its page's corner reads. 🔴 A tap leaving the page resolves through
/// the table, as Unreal's `VirtualToPhysicalTexel`; clamping drew a band along every seam, and
/// page-shaped blocks under wide lamp penumbrae. Absent neighbour: clamp, and `held` is false.
struct PageTap {
    at: vec2<i32>,
    layer: i32,
    // Whether the texel read is the one asked for. The disc drops the others: clamped, a wide disc
    // smeared the page's edge texels into page-shaped blocks under lamps.
    held: bool,
    // `raw` when a neighbour holds it, else the clamped tap: the receiver plane needs the sample's
    // true distance from the pixel, or seams draw a grey line.
    reach: vec2<f32>,
}

fn inti_page_tap(
    origin: vec2<f32>,
    layer: i32,
    raw: vec2<f32>,
    page_texels: u32,
    grid: PageGrid,
) -> PageTap {
    let last = f32(page_texels) - 1.0;
    let tap = clamp(raw, vec2<f32>(0.0), vec2<f32>(last));
    var out = PageTap(vec2<i32>(origin + tap), layer, all(raw == tap), tap);
    if out.held || grid.base == PAGE_UNLISTED {
        return out;
    }
    // Which page the tap fell into, in whole pages; the sun's grid is the torus `sun_cell` keys by.
    let hop = vec2<i32>(floor(raw / f32(page_texels)));
    let wide = vec2<i32>(i32(grid.side));
    var next = vec2<i32>(grid.cell) + hop;
    if grid.wrap {
        next = (next + wide) % wide;
    } else if any(next < vec2<i32>(0)) || any(next >= wide) {
        return out;
    }
    let page = grid.base + u32(next.y) * grid.side + u32(next.x);
    let found = inti_page_lookup(page);
    if found != PAGE_MISS {
        let place = page_place(found, inti_pages.views.z, inti_pages.pool.z, page_texels);
        out.at = vec2<i32>(vec2<f32>(place.xy) + raw - vec2<f32>(hop) * f32(page_texels));
        out.layer = i32(place.z);
        out.held = true;
        out.reach = raw;
    }
    return out;
}

/// A turn of the disc per pixel and frame, from the position's bits: white noise for the resolve.
fn inti_page_rotation(p: vec3<f32>) -> f32 {
    var h = bitcast<vec3<u32>>(p);
    h = h * 1664525u + vec3<u32>(1013904223u + inti_pages.views.w);
    let mixed = (h.x ^ (h.y * 747796405u) ^ (h.z * 2891336453u)) * 277803737u;
    return f32(mixed >> 8u) * (6.2831853 / 16777216.0);
}

/// Vogel's disc: even coverage with no table, a golden-angle spiral.
fn inti_page_disk(i: u32, rotation: f32) -> vec2<f32> {
    let r = sqrt((f32(i) + 0.5) / f32(PAGE_SOFT_TAPS));
    let a = f32(i) * 2.39996323 + rotation;
    return r * vec2<f32>(cos(a), sin(a));
}

/// The blocker search over a disc of `radius` texels: `x` the mean depth of what occludes the
/// receiver, `y` the share of taps that did.
fn inti_page_blockers(
    origin: vec2<f32>,
    layer: i32,
    texel: vec2<f32>,
    receiver: f32,
    slope: vec2<f32>,
    page_texels: u32,
    grid: PageGrid,
    radius: f32,
    rotation: f32,
) -> vec2<f32> {
    var depth = 0.0;
    var blocked = 0.0;
    var held = 0.0;
    for (var i = 0u; i < PAGE_SOFT_TAPS; i = i + 1u) {
        let raw = floor(texel + inti_page_disk(i, rotation) * radius);
        let tap = inti_page_tap(origin, layer, raw, page_texels, grid);
        if !tap.held {
            continue;
        }
        held = held + 1.0;
        let stored = textureLoad(inti_page_atlas, tap.at, tap.layer, 0);
        // Reversed-Z, with the tap's own receiver depth as `inti_page_filter`.
        if stored > receiver + dot(slope, tap.reach + 0.5 - texel) {
            depth = depth + stored;
            blocked = blocked + 1.0;
        }
    }
    return vec2<f32>(depth / max(blocked, 1.0), blocked / max(held, 1.0));
}

/// The wide filter: the same disc at `width / 2` texels, each tap a compare times its glass.
fn inti_page_disc(
    origin: vec2<f32>,
    layer: i32,
    texel: vec2<f32>,
    receiver: f32,
    slope: vec2<f32>,
    page_texels: u32,
    grid: PageGrid,
    width: f32,
    rotation: f32,
) -> f32 {
    var lit = 0.0;
    var held = 0.0;
    for (var i = 0u; i < PAGE_SOFT_TAPS; i = i + 1u) {
        let raw = floor(texel + inti_page_disk(i, rotation) * (width * 0.5));
        let tap = inti_page_tap(origin, layer, raw, page_texels, grid);
        if !tap.held {
            continue;
        }
        held = held + 1.0;
        let stored = textureLoad(inti_page_atlas, tap.at, tap.layer, 0);
        let here = receiver + dot(slope, tap.reach + 0.5 - texel);
        let glass = exp(-textureLoad(inti_page_glass, tap.at, tap.layer, 0).r * PAGE_GLASS_DENSITY);
        lit = lit + select(glass, 0.0, stored > here);
    }
    // No tap held: the narrow answer is the pixel's own texel, which always is.
    if !(held > 0.0) {
        return inti_page_filter(
            origin,
            layer,
            texel,
            receiver,
            slope,
            page_texels,
            grid,
            1.0,
        );
    }
    return lit / held;
}

/// PCSS for one page sample. `spread` turns the blockers' mean depth into the penumbra in metres:
/// `x` is the receiver-to-metres scale and `y` the light's size, per `kind` (0 the sun's disc, 1 a
/// lamp's sphere, where depth is `PAGE_NEAR / distance`). `reach` caps it in metres.
fn inti_page_pcss(
    origin: vec2<f32>,
    layer: i32,
    texel: vec2<f32>,
    receiver: f32,
    slope: vec2<f32>,
    page_texels: u32,
    grid: PageGrid,
    texel_world: f32,
    spread: vec2<f32>,
    kind: u32,
    rotation: f32,
) -> f32 {
    // A page at most, so a disc reaches no further than the neighbours.
    let reach = min(inti_pages.bias.w / max(texel_world, 1e-6), f32(page_texels));
    let blockers = inti_page_blockers(
        origin,
        layer,
        texel,
        receiver,
        slope,
        page_texels,
        grid,
        max(reach * 0.5, 1.5),
        rotation,
    );
    // Every tap blocked is umbra; none is lit, but the narrow filter still reads the glass.
    if blockers.y > 0.999 {
        return 0.0;
    }
    var width = 1.0;
    if blockers.y > 0.0 {
        var metres = max(blockers.x - receiver, 0.0) * spread.x * spread.y;
        if kind == 1u {
            // Similar triangles from the sphere: `radius · (receiver − blocker) / blocker`.
            let near = PAGE_NEAR / max(blockers.x, 1e-6);
            let far = PAGE_NEAR / max(receiver, 1e-6);
            metres = spread.y * max(far - near, 0.0) / max(near, PAGE_NEAR);
        }
        width = clamp(metres / max(texel_world, 1e-6), 1.0, max(reach, 1.0));
    }
    if width <= PAGE_DENSE_WIDTH {
        return inti_page_filter(
            origin,
            layer,
            texel,
            receiver,
            slope,
            page_texels,
            grid,
            width,
        );
    }
    return inti_page_disc(
        origin,
        layer,
        texel,
        receiver,
        slope,
        page_texels,
        grid,
        width,
        rotation,
    );
}
