// The selection's rules, as lod.rs states them: error, horizon, core, band and stamp boxes. Reads
// `planets`, `levels`, `views`, `eyes` and `boxes`. Distances come from per-level integer cells,
// so they stay exact a planet radius out; the band and core tests run in f32 with a margin that
// only ever keeps more blocks.

struct Rel {
    lo: vec3<f32>,
    hi: vec3<f32>,
}

fn level_row(p: u32, level: u32) -> Level {
    return levels[p * LEVELS + level];
}

// The block at `level`, `cell` from view `v`'s viewer.
fn from_view(p: u32, v: u32, level: u32, cell: vec3<i32>) -> Rel {
    let at = views[(p * MAX_VIEWS + v) * LEVELS + level];
    let side = level_row(p, level).side;
    let lo = vec3<f32>(cell - at.cell) * side - at.frac;
    return Rel(lo, lo + vec3<f32>(side));
}

fn box_distance(r: Rel) -> f32 {
    return length(clamp(vec3<f32>(0.0), r.lo, r.hi));
}

// From the nearest viewer; infinite with none.
fn nearest(p: u32, level: u32, cell: vec3<i32>) -> f32 {
    var best = 3.4e38;
    for (var v = 0u; v < min(planets[p].views, MAX_VIEWS); v++) {
        best = min(best, box_distance(from_view(p, v, level, cell)));
    }
    return best;
}

// How many times too close for its level the block sits. Mirrors `Refine::error`.
fn error_of(p: u32, level: u32, cell: vec3<i32>) -> f32 {
    // A viewer inside the block is a voxel away, not zero: the error stays finite and highest.
    let d = max(nearest(p, level, cell), level_row(p, level).voxel);
    return planets[p].lod * exp2(f32(level)) * 0.5 / d;
}

// Whether the solid core hides the block from every viewer. Mirrors `Refine::hidden`.
fn hidden(p: u32, level: u32, cell: vec3<i32>, kept: bool) -> bool {
    let planet = planets[p];
    if ((planet.flags & P_PLANE) != 0u || planet.views == 0u) {
        return false;
    }
    let side = level_row(p, level).side;
    var grow = 1.0;
    var lead = HORIZON_LEAD;
    if (kept) {
        grow = KEEP_SPLIT;
        lead = HORIZON_KEEP;
    }
    let core = planet.radius - planet.depth;
    let reach = core - side * sqrt(3.0) * 0.5 * grow - planet.margin;
    for (var v = 0u; v < min(planet.views, MAX_VIEWS); v++) {
        let r = from_view(p, v, level, cell);
        let eye = eyes[p * MAX_VIEWS + v];
        let beyond = eye.horizon >= 0.0 && box_distance(r) > eye.horizon * lead;
        var behind = false;
        if (reach > 0.0) {
            let c = (r.lo + r.hi) * 0.5;
            let length2 = dot(c, c);
            if (length2 > 0.0) {
                let t = dot(eye.centre, c) / length2;
                behind = t > 0.0 && t < 1.0 && length(c * t - eye.centre) < reach;
            }
        }
        if (!(beyond || behind)) {
            return false;
        }
    }
    return true;
}

// The block in planet space, f32: only the band and box tests read it, with their margin.
fn planet_box(p: u32, level: u32, cell: vec3<i32>) -> Rel {
    let side = level_row(p, level).side;
    let lo = vec3<f32>(cell) * side;
    return Rel(lo, lo + vec3<f32>(side));
}

// Mirrors `touches_shell` in lod/shell.rs.
fn touches_shell(p: u32, r: Rel) -> bool {
    let planet = planets[p];
    let m = planet.margin;
    if ((planet.flags & P_PLANE) != 0u) {
        let e = planet.extent + m;
        return r.lo.y <= planet.relief + m && r.hi.y >= -planet.depth - m
            && r.lo.x <= e && r.hi.x >= -e && r.lo.z <= e && r.hi.z >= -e;
    }
    let near = length(clamp(vec3<f32>(0.0), r.lo, r.hi));
    let far = length(max(abs(r.lo), abs(r.hi)));
    return near <= planet.radius + planet.relief + m && far >= planet.radius - planet.depth - m;
}

// Mirrors `Planets::stamps_meet`; the CPU already widened each box by the margin.
fn stamps_meet(p: u32, r: Rel) -> bool {
    let planet = planets[p];
    for (var i = 0u; i < planet.box_count; i++) {
        let b = boxes[planet.boxes + i];
        if (all(r.lo <= b.hi) && all(r.hi >= b.lo)) {
            return true;
        }
    }
    return false;
}

fn in_band(p: u32, level: u32, cell: vec3<i32>) -> bool {
    let r = planet_box(p, level, cell);
    return touches_shell(p, r) || stamps_meet(p, r);
}

// Whether any viewer's cone reaches the block. Mirrors `sight::sees`; orders work only.
fn seen(p: u32, level: u32, cell: vec3<i32>) -> bool {
    let side = level_row(p, level).side;
    let radius = side * sqrt(3.0) * 0.5;
    for (var v = 0u; v < min(planets[p].views, MAX_VIEWS); v++) {
        let r = from_view(p, v, level, cell);
        let c = (r.lo + r.hi) * 0.5;
        let eye = eyes[p * MAX_VIEWS + v];
        let distance = length(c);
        if (distance <= radius || all(eye.axis == vec3<f32>(0.0))) {
            return true;
        }
        let along = dot(c, eye.axis);
        let across = sqrt(max(distance * distance - along * along, 0.0));
        if (across * eye.cos - along * eye.sin <= radius) {
            return true;
        }
    }
    return false;
}

// The order work is done in, highest first: the error, far lower out of every view.
fn priority(p: u32, level: u32, cell: vec3<i32>, error: f32) -> f32 {
    return select(error * 1.0e-5, error, seen(p, level, cell));
}
