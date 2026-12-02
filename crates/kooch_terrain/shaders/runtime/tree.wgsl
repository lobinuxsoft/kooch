// Walking the node tree: a neighbour is found by climbing to the lowest ancestor holding it and
// descending again, parent and brood links only. Reads `nodes`, `planets` and `control`.

fn node_level(x: u32) -> u32 {
    return level_of(nodes[x].tag);
}

// Whether `x` carries an op of the plan in flight.
fn staged(x: u32) -> bool {
    return nodes[x].gen == control.plan;
}

// Whether the plan in flight takes `x` out of the tree.
fn retiring(x: u32) -> bool {
    return staged(x) && (nodes[x].op & S_RETIRE) != 0u;
}

// `x`'s children as the plan in flight leaves them; final for levels above the one planned.
fn staged_brood(x: u32) -> u32 {
    if (staged(x)) {
        let op = nodes[x].op;
        if ((op & S_SPLIT) != 0u) {
            return nodes[x].next_brood;
        }
        if ((op & (S_COLLAPSE | S_RETIRE)) != 0u) {
            return NONE;
        }
    }
    return nodes[x].brood;
}

// Whether `x` is a present leaf of the tree the plan in flight shows.
fn staged_present(x: u32) -> bool {
    if (staged(x)) {
        let op = nodes[x].op;
        return (op & (S_PRESENT | S_RETIRE)) == S_PRESENT && staged_brood(x) == NONE;
    }
    return (nodes[x].flags & PRESENT) != 0u && nodes[x].brood == NONE;
}

fn holds(x: u32, level: u32, cell: vec3<i32>) -> bool {
    let lx = node_level(x);
    return lx >= level && all(coarser(cell, lx - level) == nodes[x].cell);
}

// The node at `level` holding `cell`, or the leaf above it covering it; NONE outside the roots.
// `start` is any node of the same planet; `committed` ignores the plan in flight.
fn find_in(start: u32, level: u32, cell: vec3<i32>, committed: bool) -> u32 {
    var a = start;
    for (var guard = 0u; guard < 128u; guard++) {
        if ((committed || !retiring(a)) && holds(a, level, cell)) {
            break;
        }
        let up = nodes[a].parent;
        if (up == NONE) {
            let la = node_level(a);
            if (la < level) {
                return NONE;
            }
            let rc = coarser(cell, la - level);
            if (any(rc < vec3<i32>(-1)) || any(rc > vec3<i32>(0))) {
                return NONE;
            }
            a = (a & ~7u) + octant_of(rc + vec3<i32>(1));
            break;
        }
        a = up;
    }
    for (var guard = 0u; guard < 128u; guard++) {
        let la = node_level(a);
        if (la <= level) {
            return a;
        }
        var b = nodes[a].brood;
        if (!committed) {
            b = staged_brood(a);
        }
        if (b == NONE) {
            return a;
        }
        a = b * 8u + octant_of(coarser(cell, la - 1u - level));
    }
    return NONE;
}

fn find(start: u32, level: u32, cell: vec3<i32>) -> u32 {
    return find_in(start, level, cell, false);
}

// Whether `coarse`, one level above `cell`, touches it by a face, an edge or a corner. Mirrors
// `Refine::touching` in lod.rs.
fn touches_coarse(cell: vec3<i32>, coarse: vec3<i32>) -> bool {
    let lo = coarse * 2;
    let hi = lo + vec3<i32>(2);
    return all(cell >= lo - vec3<i32>(1)) && all(cell <= hi);
}

// What `x` answers to "can it hold surface?", as `known::answer`: its own count, else an
// ancestor's within reach, an up-to-date one first. `resident` is the committed tree's.
fn answer(x: u32) -> u32 {
    let tag = nodes[x].tag;
    let p = planet_of(tag);
    let level = level_of(tag);
    let revision = planets[p].revision & 0x7fffffffu;
    var reach = 1u;
    if (level >= planets[p].deep) {
        reach = 3u;
    }
    var at = x;
    var index = 0u;
    var outdated = UNKNOWN;
    for (var depth = 0u; depth <= reach; depth++) {
        let mark = nodes[at].answer[SURFACE_WORDS];
        if (mark != NONE) {
            var bit = 2u;
            if (depth == 0u) {
                bit = select(0u, 1u, (nodes[at].answer[0] & 0x100u) != 0u);
            } else {
                var first = 0u;
                if (depth == 2u) {
                    first = 1u;
                } else if (depth == 3u) {
                    first = 3u;
                }
                let word = nodes[at].answer[first + index / 32u];
                bit = (word >> (index % 32u)) & 1u;
            }
            let found = select(EMPTY_ANSWER, SURFACE, bit == 1u);
            if ((mark & 0x7fffffffu) == revision && (mark & ANSWER_STALE) == 0u) {
                return found;
            }
            if (outdated == UNKNOWN) {
                outdated = found;
            }
        }
        let up = nodes[at].parent;
        if (up == NONE) {
            break;
        }
        index |= octant_of(nodes[at].cell) << (3u * depth);
        at = up;
    }
    if (outdated != UNKNOWN) {
        let resident = (nodes[x].flags & PRESENT) != 0u;
        if (outdated == SURFACE || resident) {
            return outdated;
        }
        return UNKNOWN;
    }
    if (nodes[x].parent == NONE) {
        return SURFACE;
    }
    return UNKNOWN;
}

// A node with nothing staged, no tile and no answer.
fn blank(x: u32, cell: vec3<i32>, tag: u32, parent: u32, flags: u32) {
    nodes[x].cell = cell;
    nodes[x].tag = tag;
    nodes[x].parent = parent;
    nodes[x].brood = NONE;
    nodes[x].slot = NONE;
    nodes[x].draw = NONE;
    nodes[x].flags = flags;
    nodes[x].op = 0u;
    nodes[x].next_brood = NONE;
    nodes[x].tile_rev = 0u;
    nodes[x].shown = vec2<u32>(NONE);
    nodes[x].fresh = vec2<u32>(NONE);
    atomicStore(&nodes[x].need, 0u);
    nodes[x].gen = 0u;
    nodes[x].prio = 0.0;
    nodes[x].answer[SURFACE_WORDS] = NONE;
}
