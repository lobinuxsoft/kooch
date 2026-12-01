// Dual marching cubes per cell (#2073), appended to nets.wgsl: sheets, their vertices, and which
// sheet an edge's quad meets. `DMC` is the table `dmc.rs` builds and the crate prepends.

// The edge along `axis` from corner `k`; see `dmc.rs`.
fn dmc_edge(k: u32, axis: u32) -> u32 {
    let u = (axis + 1u) % 3u;
    let v = (axis + 2u) % 3u;
    return axis * 4u + ((k >> u) & 1u) + 2u * ((k >> v) & 1u);
}

fn dmc_word(v: array<f32, 8>) -> u32 {
    var signs = 0u;
    for (var k = 0u; k < 8u; k++) {
        signs |= select(0u, 1u << k, v[k] < 0.0);
    }
    return DMC[signs];
}

// A cell's vertices: one a sheet, and one for a cell a finer neighbour borrows with no crossing.
fn sheet_count(word: u32) -> u32 {
    return max(word >> 24u, 1u);
}

// The mean of the crossings of `sheet`, and the cell's gradient there as its normal (#2073). A cell
// with no crossing, which only a finer neighbour borrows, takes one Newton step from its centre.
fn place(v: array<f32, 8>, word: u32, sheet: u32) -> array<vec3<f32>, 2> {
    var mass = vec3<f32>(0.0);
    var count = 0.0;
    for (var k = 0u; k < 8u; k++) {
        for (var axis = 0u; axis < 3u; axis++) {
            let bit = 1u << axis;
            if ((k & bit) != 0u) {
                continue;
            }
            let a = v[k];
            let b = v[k | bit];
            let mine = ((word >> (2u * dmc_edge(k, axis))) & 3u) == sheet;
            if ((a < 0.0) == (b < 0.0) || !mine) {
                continue;
            }
            var p = vec3<f32>(f32(k & 1u), f32((k >> 1u) & 1u), f32(k >> 2u));
            p[axis] = a / (a - b);
            mass += p;
            count += 1.0;
        }
    }
    let g = vec3<f32>(
        (v[1] + v[3] + v[5] + v[7]) - (v[0] + v[2] + v[4] + v[6]),
        (v[2] + v[3] + v[6] + v[7]) - (v[0] + v[1] + v[4] + v[5]),
        (v[4] + v[5] + v[6] + v[7]) - (v[0] + v[1] + v[2] + v[3]),
    );
    let still = !(dot(g, g) > 0.0);
    let fallback = select(normalize(g), vec3<f32>(0.0, 1.0, 0.0), still);
    if (count == 0.0) {
        var mean = 0.0;
        for (var k = 0u; k < 8u; k++) {
            mean += v[k] * 0.125;
        }
        // g is four times the gradient across the cell.
        let newton = select(g * (4.0 * mean / dot(g, g)), vec3<f32>(0.0), still);
        let inside = clamp(vec3<f32>(0.5) - newton, vec3<f32>(0.0), vec3<f32>(1.0));
        return array<vec3<f32>, 2>(inside, fallback);
    }
    let inside = mass / count;
    let grad = trilinear_gradient(v, inside);
    let up = select(normalize(grad), fallback, !(dot(grad, grad) > 0.0));
    return array<vec3<f32>, 2>(inside, up);
}

// A cell's eight samples, its first sample in ours, and how many of ours its side spans. A cell
// across a coarser leaf is the coarse cell holding it, read as that leaf reads it.
struct Frame {
    v: array<f32, 8>,
    first: vec3<f32>,
    scale: f32,
}

fn cell_frame(c: vec3<u32>) -> Frame {
    let d = outside(c);
    let side = side_of(d);
    let up = levels(side);
    if (borrows == 0u || all(d == vec3<i32>(0)) || up == 0u) {
        return Frame(corners(c), vec3<f32>(c), 1.0);
    }
    let base = coarse_base(d, up);
    let t = ((vec3<i32>(c) - vec3<i32>(1) - base) >> vec3<u32>(up)) + vec3<i32>(1);
    var v: array<f32, 8>;
    for (var k = 0u; k < 8u; k++) {
        let tk = t + vec3<i32>(vec3<u32>(k & 1u, (k >> 1u) & 1u, k >> 2u));
        // On our border the coarse leaf reads the sample as we do; past it, from its own tile.
        let s = base + ((tk - vec3<i32>(1)) << vec3<u32>(up)) + vec3<i32>(1);
        let ours = all(s >= vec3<i32>(1)) && all(s <= vec3<i32>(i32(TILE) - 1));
        if (ours) {
            v[k] = at(vec3<u32>(s));
        } else {
            v[k] = coarse_at(side, tk);
        }
    }
    let first = base + ((t - vec3<i32>(1)) << vec3<u32>(up)) + vec3<i32>(1);
    return Frame(v, vec3<f32>(first), f32(1u << up));
}

// Cell `c`'s vertices, one a sheet.
fn cell_sheets(c: vec3<u32>) -> u32 {
    return sheet_count(dmc_word(cell_frame(c).v));
}

// `cell_sheets` of a cell that takes a vertex, else 0. Clear of the tile's faces, `has_vertex` and
// the frame read the same eight corners: read once (#2088).
fn vertex_sheets(c: vec3<u32>) -> u32 {
    if (all(c > vec3<u32>(0u)) && all(c < vec3<u32>(CELLS - 1u))) {
        if (!in_part(c)) {
            return 0u;
        }
        let v = corners(c);
        if (!crosses(v)) {
            return 0u;
        }
        return sheet_count(dmc_word(v));
    }
    if (!has_vertex(c)) {
        return 0u;
    }
    return cell_sheets(c);
}

// Sheet `sheet` of the cell framed by `f`, whose DMC word is `word`: its vertex, in our samples,
// and its normal.
fn frame_vertex(f: Frame, word: u32, sheet: u32) -> array<vec3<f32>, 2> {
    let placed = place(f.v, word, sheet);
    return array<vec3<f32>, 2>(f.first + placed[0] * f.scale, placed[1]);
}

// The sheet of a multi cell `c` that the edge from `s` along `axis` meets. In a coarse cell the edge
// is no edge of its own: the sheet of its crossing nearest the edge's middle, from the coarse
// samples alone, so the leaf that owns the cell places the same vertex.
fn edge_sheet(c: vec3<u32>, s: vec3<u32>, axis: u32) -> u32 {
    let f = cell_frame(c);
    let word = dmc_word(f.v);
    if ((word >> 24u) < 2u) {
        return 0u;
    }
    if (f.scale == 1.0) {
        let k = s - c;
        return (word >> (2u * dmc_edge(k.x | (k.y << 1u) | (k.z << 2u), axis))) & 3u;
    }
    var mid = vec3<f32>(s);
    mid[axis] += 0.5;
    mid = (mid - f.first) / f.scale;
    var best = 0u;
    var closest = 3.4e38;
    for (var e = 0u; e < 12u; e++) {
        let a = e / 4u;
        let j = e % 4u;
        let k = ((j & 1u) << ((a + 1u) % 3u)) | ((j >> 1u) << ((a + 2u) % 3u));
        if ((f.v[k] < 0.0) == (f.v[k | (1u << a)] < 0.0)) {
            continue;
        }
        var m = vec3<f32>(f32(k & 1u), f32((k >> 1u) & 1u), f32(k >> 2u));
        m[a] = 0.5;
        let d = dot(m - mid, m - mid);
        if (d < closest) {
            closest = d;
            best = (word >> (2u * e)) & 3u;
        }
    }
    return best;
}

// The sheet `edge_sheet` gives, for a cell the pass knows is multi; 0 for the rest.
fn sheet_at(c: vec3<u32>, s: vec3<u32>, axis: u32) -> u32 {
    if (!is_multi(cell_index(c))) {
        return 0u;
    }
    return edge_sheet(c, s, axis);
}
