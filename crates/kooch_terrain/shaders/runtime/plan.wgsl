// The plan (#2076): one level of the tree a dispatch, coarsest first. A node reads the staged
// state of the levels above it, already final, and the committed state below, which no plan
// changes; it writes only its own staged state, its new children and other nodes' `need` bits.
// Appended to common.wgsl, tree.wgsl and rules.wgsl.

@group(0) @binding(0) var<uniform> frame: Frame;
@group(0) @binding(1) var<storage, read_write> control: Control;
@group(0) @binding(3) var<storage, read_write> nodes: array<Node>;
@group(0) @binding(5) var<storage, read_write> lists: array<u32>;
@group(0) @binding(6) var<storage, read_write> stacks: array<atomic<u32>>;
@group(0) @binding(7) var<storage, read> planets: array<Planet>;
@group(0) @binding(8) var<storage, read> levels: array<Level>;
@group(0) @binding(9) var<storage, read> views: array<ViewCell>;
@group(0) @binding(10) var<storage, read> eyes: array<Eye>;
@group(0) @binding(11) var<storage, read> boxes: array<Box>;
@group(0) @binding(32) var<storage, read> census: array<u32>;

const INDEX_MASK: u32 = 0x7fffffffu;

fn out_base() -> u32 {
    return select(frame.list_b, frame.list_a, control.flip == 1u);
}

fn in_base() -> u32 {
    return select(frame.list_a, frame.list_b, control.flip == 1u);
}

fn push_next(entry: u32) {
    let i = atomicAdd(&control.out_count, 1u);
    if (i < frame.nodes) {
        lists[out_base() + i] = entry;
    }
}

// Puts `x` in the generation's list once.
fn list(x: u32) {
    if ((nodes[x].op & S_LISTED) != 0u) {
        return;
    }
    nodes[x].op |= S_LISTED;
    let i = atomicAdd(&control.listed, 1u);
    if (i < frame.nodes) {
        lists[frame.list_g + i] = x;
    }
}

fn free_slot(x: u32) {
    let slot = nodes[x].slot;
    if (slot == NONE || (nodes[x].flags & TILELESS) != 0u) {
        return;
    }
    nodes[x].op |= S_FREE_SLOT;
    let i = atomicAdd(&control.slot_top, 1u);
    atomicStore(&stacks[frame.stack_slot + i], slot);
}

// Under its floor as the plan began: its work ranks first and the floors' room is its own.
fn starved(p: u32) -> bool {
    return census[p] < planet_floor(planets[p]);
}

// Room a planet past its floor leaves free, so a near one cannot starve a visible far one.
fn kept(p: u32) -> u32 {
    return select(control.deficit, 0u, starved(p));
}

// All or nothing against what was free when the plan began, `keep` of it left; `n` may be zero.
fn reserve(keep: u32, n: u32) -> bool {
    if (n == 0u) {
        return true;
    }
    let before = atomicAdd(&control.reserved, n);
    if (before + n + keep > control.room) {
        atomicSub(&control.reserved, n);
        return false;
    }
    return true;
}

// Tiles this generation generates, under its cap.
fn admit(n: u32) -> bool {
    if (n == 0u) {
        return true;
    }
    let before = atomicAdd(&control.tiles, n);
    if (before + n > frame.target_tiles) {
        atomicSub(&control.tiles, n);
        return false;
    }
    return true;
}

fn unreserve(n: u32) {
    if (n > 0u) {
        atomicSub(&control.reserved, n);
    }
}

fn unadmit(n: u32) {
    if (n > 0u) {
        atomicSub(&control.tiles, n);
    }
}

// Both, or neither: a slot reserved for a tile the cap refuses would leak.
// NONE when granted, else what refused it: the atlas's slots or this generation's tiles.
fn claim(keep: u32, slots: u32, tiles: u32) -> u32 {
    if (!reserve(keep, slots)) {
        return R_SLOTS;
    }
    if (!admit(tiles)) {
        unreserve(slots);
        return R_TILES;
    }
    return NONE;
}

// A brood from the free stack, else past the bump; NONE when the pool is full. No brood is pushed
// during a plan, so a popped entry is stable.
fn pop_brood() -> u32 {
    let top = atomicSub(&control.brood_top, 1u);
    if (top - 1u < STACK_LIMIT) {
        return atomicLoad(&stacks[frame.stack_brood + top - 1u]);
    }
    atomicAdd(&control.brood_top, 1u);
    let b = atomicAdd(&control.brood_bump, 1u);
    if (b >= frame.nodes / 8u) {
        atomicSub(&control.brood_bump, 1u);
        return NONE;
    }
    return b;
}

// Why a split or an entry was refused, indexing `Control.refused` (#2114).
const R_SLOTS: u32 = 0u;
const R_TILES: u32 = 1u;
const R_UNKNOWN: u32 = 2u;
const R_BLOCKED: u32 = 3u;
const R_BROODS: u32 = 4u;

fn refused(error: f32, reason: u32) {
    atomicMax(&control.worst, ordered(min(error, 3.0e38)));
    atomicAdd(&control.refused[reason], 1u);
}

fn tally(priority: f32, tiles: u32) {
    atomicAdd(&control.hist[hist_bin(priority)], tiles);
}

fn tally_slots(priority: f32, slots: u32) {
    atomicAdd(&control.slot_hist[hist_bin(priority)], slots);
}

// Sixteen octaves up: a starved planet's work fills the generation before any other's.
fn rank(p: u32, level: u32, cell: vec3<i32>, error: f32) -> f32 {
    return select(1.0, 65536.0, starved(p)) * priority(p, level, cell, error);
}

// What child `i` of `x`, which has none yet, answers: `x`'s own count, else an ancestor's within
// reach. Mirrors `known::answer` for a block not resident.
fn answer_child(x: u32, i: u32) -> u32 {
    let tag = nodes[x].tag;
    let p = planet_of(tag);
    let level = level_of(tag) - 1u;
    let revision = planets[p].revision & 0x7fffffffu;
    var reach = 1u;
    if (level >= planets[p].deep) {
        reach = 3u;
    }
    var at = x;
    var index = i;
    var outdated = UNKNOWN;
    for (var depth = 1u; depth <= reach; depth++) {
        let mark = nodes[at].answer[SURFACE_WORDS];
        if (mark != NONE) {
            var first = 0u;
            if (depth == 2u) {
                first = 1u;
            } else if (depth == 3u) {
                first = 3u;
            }
            let word = nodes[at].answer[first + index / 32u];
            let found = select(EMPTY_ANSWER, SURFACE, ((word >> (index % 32u)) & 1u) == 1u);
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
    if (outdated == SURFACE) {
        return SURFACE;
    }
    return UNKNOWN;
}

// Whether a child would be present: band, surface, not hidden. UNKNOWN when unanswered.
fn child_state(x: u32, i: u32) -> u32 {
    let tag = nodes[x].tag;
    let p = planet_of(tag);
    let level = level_of(tag) - 1u;
    let cell = nodes[x].cell * 2 + octant(i);
    if (!in_band(p, level, cell)) {
        return EMPTY_ANSWER;
    }
    let a = answer_child(x, i);
    if (a != SURFACE) {
        return a;
    }
    if (hidden(p, level, cell, false)) {
        return EMPTY_ANSWER;
    }
    return SURFACE;
}

// Whether a leaf one level finer touching split node `x` is split or wants to be: then `x` stays
// split, so a finer neighbour that asked for it does not lose it again (2:1). Committed tree.
fn finer_wants(x: u32) -> bool {
    let tag = nodes[x].tag;
    let level = level_of(tag);
    if (level == 0u) {
        return false;
    }
    let p = planet_of(tag);
    let c = nodes[x].cell;
    let first = c * 2;
    for (var k = 0u; k < 64u; k++) {
        let at = first - vec3<i32>(1) + vec3<i32>(i32(k % 4u), i32((k / 4u) % 4u), i32(k / 16u));
        if (all(coarser(at, 1u) == c)) {
            continue;
        }
        let n = find_in(x, level - 1u, at, true);
        if (n == NONE || node_level(n) != level - 1u) {
            continue;
        }
        if (nodes[n].brood != NONE) {
            return true;
        }
        if ((nodes[n].flags & PRESENT) != 0u && level - 1u > 0u
            && error_of(p, level - 1u, at) > 1.0) {
            return true;
        }
    }
    return false;
}

// Whether a coarser present leaf touching `x` stops it splitting; flags each such leaf so the next
// plan splits it. Mirrors `balanced_split`'s check, one level at a time.
fn blocked(x: u32) -> bool {
    let up = nodes[x].parent;
    if (up == NONE) {
        return false;
    }
    let level = node_level(x);
    let parent = nodes[up].cell;
    let bit = 1u << (control.plan & 1u);
    var stop = false;
    for (var d = 0u; d < 26u; d++) {
        let across = parent + direction(d);
        if (!touches_coarse(nodes[x].cell, across)) {
            continue;
        }
        let n = find(x, level + 1u, across);
        if (n != NONE && node_level(n) >= level + 1u && staged_present(n)) {
            atomicOr(&nodes[n].need, bit);
            stop = true;
        }
    }
    return stop;
}

fn init_child(b: u32, i: u32, parent: u32, present: bool) {
    let c = b * 8u + i;
    let tag = nodes[parent].tag;
    blank(c, nodes[parent].cell * 2 + octant(i), (tag & ~0xffu) | (level_of(tag) - 1u), parent, LIVE);
    nodes[c].op = S_NEW | select(0u, S_PRESENT, present);
    nodes[c].gen = control.plan;
}

fn retire(x: u32) {
    nodes[x].gen = control.plan;
    nodes[x].op = S_RETIRE;
    if ((nodes[x].flags & PRESENT) != 0u) {
        free_slot(x);
    }
    list(x);
    let b = nodes[x].brood;
    if (b != NONE) {
        for (var i = 0u; i < 8u; i++) {
            push_next((b * 8u + i) | RETIRE_BIT);
        }
    }
}

// A split node: stays split, or collapses into a leaf and retires its subtree.
fn plan_split(x: u32, present: bool, error: f32, need: bool) {
    let tag = nodes[x].tag;
    let p = planet_of(tag);
    let level = level_of(tag);
    let small = (planets[p].flags & P_SMALL) != 0u && nodes[x].parent == NONE;
    let b = nodes[x].brood;
    var keep = present && level > 0u && !small && (error * KEEP_SPLIT > 1.0 || need);
    if (keep) {
        let prio = rank(p, level, nodes[x].cell, error);
        var children = 0u;
        for (var i = 0u; i < 8u; i++) {
            children += select(0u, 1u, (nodes[b * 8u + i].flags & PRESENT) != 0u);
        }
        tally_slots(prio, children - min(children, 1u));
        // Out of view or far, under half the tier: its slots go to what the tier lets split.
        keep = need || !(prio < control.sigma * 0.5);
    }
    if (keep || (present && finer_wants(x))) {
        nodes[x].op = select(0u, S_PRESENT, present);
        for (var i = 0u; i < 8u; i++) {
            push_next(b * 8u + i);
        }
        return;
    }
    if (present) {
        // A collapse frees seven slots: the floors do not hold it back.
        let denied = claim(0u, 1u, 1u);
        if (denied != NONE) {
            refused(error, denied);
            nodes[x].op = S_PRESENT;
            for (var i = 0u; i < 8u; i++) {
                push_next(b * 8u + i);
            }
            return;
        }
        nodes[x].op = S_COLLAPSE | S_ENTER | S_PRESENT | S_SLOT;
    } else {
        nodes[x].op = S_COLLAPSE;
    }
    list(x);
    for (var i = 0u; i < 8u; i++) {
        push_next((b * 8u + i) | RETIRE_BIT);
    }
}

// A present leaf that wants to split: NONE when it did, else what refused it. `held` is the slot it
// holds or was reserved, `credit` the tile already admitted for it; both pass to a child.
fn try_split(x: u32, error: f32, held: u32, credit: u32) -> u32 {
    var present = 0u;
    var states = 0u;
    for (var i = 0u; i < 8u; i++) {
        let s = child_state(x, i);
        if (s == UNKNOWN) {
            refused(error, R_UNKNOWN);
            return R_UNKNOWN;
        }
        if (s == SURFACE) {
            present += 1u;
            states |= 1u << i;
        }
    }
    if (blocked(x)) {
        refused(error, R_BLOCKED);
        return R_BLOCKED;
    }
    let slots = present - min(present, held);
    let tiles = present - min(present, credit);
    let denied = claim(kept(planet_of(nodes[x].tag)), slots, tiles);
    if (denied != NONE) {
        refused(error, denied);
        return denied;
    }
    let b = pop_brood();
    if (b == NONE) {
        unreserve(slots);
        unadmit(tiles);
        refused(error, R_BROODS);
        return R_BROODS;
    }
    unreserve(held - min(held, present));
    unadmit(credit - min(credit, present));
    for (var i = 0u; i < 8u; i++) {
        init_child(b, i, x, ((states >> i) & 1u) != 0u);
    }
    nodes[x].next_brood = b;
    nodes[x].op = S_SPLIT | (nodes[x].op & S_NEW);
    for (var i = 0u; i < 8u; i++) {
        push_next(b * 8u + i);
    }
    return NONE;
}

fn plan_leaf(x: u32, present: bool, visible: bool, error: f32, need: bool, state: u32) {
    let tag = nodes[x].tag;
    let p = planet_of(tag);
    let level = level_of(tag);
    let flags = nodes[x].flags;
    let fresh = (nodes[x].op & S_NEW) != 0u;
    let was = (flags & PRESENT) != 0u && !fresh;
    let prio = rank(p, level, nodes[x].cell, error);
    let ready = prio >= control.tau;
    // Ground bare or stale in view waits for no tier: it is a hole, whatever detail is due.
    let urgent = prio >= min(control.tau, IN_VIEW);
    nodes[x].prio = prio;
    // A fresh present child holds the slot and the tile its parent claimed for it.
    let credit = select(0u, 1u, fresh && present);
    let held = select(credit, 1u, was && (flags & TILELESS) == 0u);
    if (present) {
        let small = (planets[p].flags & P_SMALL) != 0u && nodes[x].parent == NONE;
        let due = level > 0u && !small && (error > 1.0 || need);
        let fits = !(prio < control.sigma);
        // Tiles for a mesh the next plans replace would hold up the ones that stay (#2067).
        let passing = due && (need || fits);
        let tiled = level >= control.detail && !passing;
        let plain = select(S_PLAIN, 0u, tiled);
        if (due) {
            // About half of eight children hold surface; `try_split` counts them only when it runs.
            tally_slots(prio, 3u);
            var denied = select(R_SLOTS, R_TILES, fits);
            if (need || (ready && fits)) {
                denied = try_split(x, error, held, credit);
            }
            // Only a split a generation could make holds the tier up. One that waits for a slot, an
            // answer or a neighbour would keep it over the very work it waits for.
            tally(prio, select(0u, 8u, denied == NONE || denied == R_TILES));
            if (denied == NONE) {
                if (was) {
                    free_slot(x);
                }
                list(x);
                return;
            }
        }
        if (fresh) {
            nodes[x].op = S_NEW | S_PRESENT | S_ENTER | S_SLOT | plain;
            list(x);
            return;
        }
        if (was) {
            let revision = planets[p].revision & 0x7fffffffu;
            let stale = (flags & (STALE_TILE | TILELESS)) != 0u
                || (!passing && tiled != ((flags & TILED) != 0u))
                || (nodes[x].tile_rev & 0x7fffffffu) != revision;
            nodes[x].op = S_PRESENT;
            if (stale) {
                tally(prio, 1u);
                if (!urgent) {
                    return;
                }
                let slot = select(0u, 1u, (flags & TILELESS) != 0u);
                let denied = claim(kept(p), slot, 1u);
                if (denied == NONE) {
                    nodes[x].op = S_PRESENT | S_REGEN | select(0u, S_SLOT, slot == 1u) | plain;
                    list(x);
                } else {
                    refused(error, denied);
                }
            }
            return;
        }
        tally(prio, 1u);
        nodes[x].op = 0u;
        if (urgent) {
            let denied = claim(kept(p), 1u, 1u);
            if (denied == NONE) {
                nodes[x].op = S_PRESENT | S_ENTER | S_SLOT | plain;
                list(x);
                return;
            }
            refused(error, denied);
        }
        return;
    }
    if (fresh) {
        nodes[x].op = S_NEW;
        return;
    }
    nodes[x].op = 0u;
    if (was) {
        free_slot(x);
        list(x);
        return;
    }
    // Absent, its answer outdated: counted on its own, as the CPU would after merging its parent.
    if (state == UNKNOWN && visible) {
        tally(prio, 1u);
        if (urgent && claim(kept(p), 1u, 1u) == NONE) {
            nodes[x].op = S_PRESENT | S_ENTER | S_PROBE | S_SLOT;
            list(x);
        }
    }
}

@compute @workgroup_size(64)
fn plan_main(
    @builtin(workgroup_id) wid: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
    @builtin(local_invocation_index) lid: u32,
) {
    let i = flat(wid, groups) * 64u + lid;
    if (i >= control.in_count) {
        return;
    }
    let entry = lists[in_base() + i];
    let x = entry & INDEX_MASK;
    if ((entry & RETIRE_BIT) != 0u) {
        retire(x);
        return;
    }
    let tag = nodes[x].tag;
    let p = planet_of(tag);
    let level = level_of(tag);
    let cell = nodes[x].cell;
    let fresh = nodes[x].gen == control.plan && (nodes[x].op & S_NEW) != 0u;
    // A node's op is rewritten whole: what survives of an earlier plan is only `S_NEW`.
    nodes[x].op = select(0u, S_NEW, fresh);
    nodes[x].gen = control.plan;
    let parity = control.plan & 1u;
    let asked = (atomicLoad(&nodes[x].need) >> (1u - parity)) & 1u;
    atomicAnd(&nodes[x].need, ~(1u << (1u - parity)));
    let need = asked != 0u;
    let root = nodes[x].parent == NONE;
    let split = nodes[x].brood != NONE && !fresh;
    // The hysteresis reads last plan's tree: the parent's split, or a root's own.
    let kept = select(!fresh, split, root);
    let state = answer(x);
    let visible = planets[p].views > 0u && in_band(p, level, cell) && !hidden(p, level, cell, kept);
    let present = visible && state == SURFACE;
    let error = error_of(p, level, cell);
    if (root && present) {
        atomicAdd(&control.roots, 1u);
    }
    if (split) {
        plan_split(x, present, error, need);
        return;
    }
    plan_leaf(x, present, visible, error, need, state);
}
