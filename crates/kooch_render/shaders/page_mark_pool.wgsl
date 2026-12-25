// The pool passes: ageing, reaping and seating a view's pages against the shared pool (#942, #2130).

// Ages this view's table entries, and evicts the ones nothing has asked for in `max_age` frames.
@compute @workgroup_size(MARK_GROUP * MARK_GROUP, 1, 1)
fn age_view(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
) {
    // Folded past 65 535 workgroups, the same shape the cull uses (#1579).
    let within = id.y * (groups.x * MARK_GROUP * MARK_GROUP) + id.x;
    if within >= view_span() { return; }
    let entry = view_base() + within;
    // The receiver bound (#940) is a per-FRAME quantity: this pass is the one thread per entry that
    // already runs first, so the reset rides it. Zero means "no receiver recorded", which every
    // reader treats as "never reject".
    let stored = atomicLoad(&table_read[entry * PAGE_READ + PAGE_SLOT]);
    if stored == PAGE_ABSENT { return; }
    // 🔴 An entry naming a slot it no longer owns would read another page's depth. Dropped without
    // touching the owner; the counter says whether it ever happens.
    if !page_owned(entry, stored - 1u) {
        atomicStore(&table_read[entry * PAGE_READ + PAGE_SLOT], PAGE_ABSENT);
        atomicAdd(&counters[10], 1u);
        return;
    }

    // A rebuild empties the view outright — the pool's shape changed
    // under it, so a slot in an old entry names a page in a new atlas.
    if pages.life.z == 0u {
        let age = page_age(entry);
        // Unsigned, so a frame index that ran backwards (a rebuild, a wrap) reads as enormous and
        // evicts. That is the safe way for this comparison to be wrong.
        if pages.life.x - age <= pages.life.y {
            atomicAdd(&counters[11], 1u);
            return;
        }
    }
    atomicStore(&table_read[entry * PAGE_READ + PAGE_SLOT], PAGE_ABSENT);
    page_release(entry, stored - 1u);
    atomicAdd(&counters[12], 1u);
}

// Frees every page of a view that stopped drawing, so its share goes back to the pool (#2130). The
// CPU names the view in `pool.w` once it has been idle `VIEW_IDLE_FRAMES`.
@compute @workgroup_size(MARK_GROUP * MARK_GROUP, 1, 1)
fn reap_view(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
) {
    let within = id.y * (groups.x * MARK_GROUP * MARK_GROUP) + id.x;
    if pages.pool.w == 0u || within >= view_span() { return; }
    let entry = (pages.pool.w - 1u) * view_span() + within;
    let stored = atomicLoad(&table_read[entry * PAGE_READ + PAGE_SLOT]);
    if stored == PAGE_ABSENT { return; }
    atomicStore(&table_read[entry * PAGE_READ + PAGE_SLOT], PAGE_ABSENT);
    page_release(entry, stored - 1u);
    atomicAdd(&counters[12], 1u);
}

// Whether the frame marked this page, without claiming the bit.
fn mark_test(index: u32) -> bool {
    let word = index / 32u;
    if word >= arrayLength(&marks) {
        return false;
    }
    return (atomicLoad(&marks[word]) & (1u << (index % 32u))) != 0u;
}

// The rank of a table entry, decoded from its index within the view —
// the inverse of `local_page_for`/`sun_page_for`'s address arithmetic.
// The seat passes walk entries, and an entry does not carry its level.
fn entry_rank(within: u32) -> u32 {
    let sun_base = pages.sampling.y * pages.strides.z;
    if within >= sun_base {
        let cell = pages.strides.x * pages.strides.x;
        let level = min((within - sun_base) / cell, pages.chain.w - 1u);
        return rank_sun(level);
    }
    // Which level of a face's chain the offset falls in: the running
    // sum `level_base` climbs from the floor, at most `chain.z` steps.
    let face = (within % pages.strides.z) % pages.strides.y;
    var level = local_level_floor(pages.chain.y);
    var next = level_base(level) + level_side(level) * level_side(level);
    while level + 1u < pages.chain.z && face >= next {
        level = level + 1u;
        next = level_base(level) + level_side(level) * level_side(level);
    }
    return rank_local(level);
}

// Whether view `u` planned recently enough to still count against the shared pool.
fn view_active(u: u32) -> bool {
    let seen = atomicLoad(&rank_state[u * RANK_WORDS + RANK_SEEN]);
    return seen != 0u && pages.life.x + 1u - seen <= VIEW_IDLE_FRAMES;
}

// This view's share of the pool (#2130). Everything fits: its demand plus an even share of the rest
// as cache. It does not: shares in proportion to demand. Either way the shares sum to the pool.
fn view_budget(mine: u32) -> u32 {
    let total = pages.pool.y;
    var sum = 0u;
    var live = 0u;
    let views = arrayLength(&rank_state) / RANK_WORDS;
    for (var u = 0u; u < views; u = u + 1u) {
        if view_active(u) {
            sum = sum + atomicLoad(&rank_state[u * RANK_WORDS + RANK_DEMAND]);
            live = live + 1u;
        }
    }
    atomicStore(&rank_state[rank_base() + RANK_ROOM], total - min(sum - mine, total));
    if sum <= total {
        return mine + (total - sum) / max(live, 1u);
    }
    // 🔴 Integer while the product fits: GPU float division is a reciprocal, and 4 * (15 / 15) came
    // out as 3.9999998, so a lone view was funded one page short.
    if mine <= 0xffffffffu / max(total, 1u) {
        return min(total * mine / sum, total);
    }
    return min(u32(f32(total) * f32(mine) / f32(sum)), total);
}

// Turns the demand histogram into a seating plan: how deep down the ranks this view's share
// reaches. One thread — RANKS is 32 and the loop IS the prefix sum; a parallel scan here would cost
// more to coordinate than it computes.
@compute @workgroup_size(1, 1, 1)
fn plan_view() {
    let base = rank_base();
    var mine = 0u;
    for (var r = 0u; r < RANKS; r = r + 1u) {
        mine = mine + atomicLoad(&rank_state[base + r]);
    }
    atomicStore(&rank_state[base + RANK_DEMAND], mine);
    atomicStore(&rank_state[base + RANK_SEEN], pages.life.x + 1u);
    let budget = view_budget(mine);
    var used = 0u;
    var cutoff = RANKS;
    var quota = 0u;
    for (var r = 0u; r < RANKS; r = r + 1u) {
        let d = atomicLoad(&rank_state[base + r]);
        if used + d > budget {
            cutoff = r;
            quota = budget - used;
            used = budget;
            break;
        }
        used = used + d;
    }
    atomicStore(&rank_state[base + RANK_CUTOFF], cutoff);
    atomicStore(&rank_state[base + RANK_QUOTA], quota);
    atomicStore(&rank_state[base + RANK_SPARE], budget - used);
    atomicStore(&counters[15], cutoff);
}

// Clears the seats the plan did not fund.
@compute @workgroup_size(MARK_GROUP * MARK_GROUP, 1, 1)
fn preempt_view(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
) {
    // Folded past 65 535 workgroups, the same shape the cull uses (#1579).
    let within = id.y * (groups.x * MARK_GROUP * MARK_GROUP) + id.x;
    if within >= view_span() { return; }
    let entry = view_base() + within;
    let stored = atomicLoad(&table_read[entry * PAGE_READ + PAGE_SLOT]);
    if stored == PAGE_ABSENT { return; }
    let base = rank_base();
    if mark_test(entry) {
        let cutoff = atomicLoad(&rank_state[base + RANK_CUTOFF]);
        let rank = entry_rank(within);
        if rank < cutoff { return; }
        if rank == cutoff {
            // Take-then-test: the old value says whether the take was funded.
            let quota = atomicSub(&rank_state[base + RANK_QUOTA], 1u);
            if quota != 0u && quota <= pages.pool.y { return; }
            atomicAdd(&rank_state[base + RANK_QUOTA], 1u);
        }
    } else {
        // Unrequested this frame. It stays as CACHE only while the share has room after the frame's
        // own demand is seated — `age_view` already dropped what went stale, this is the pressure
        // valve on the rest.
        let spare = atomicSub(&rank_state[base + RANK_SPARE], 1u);
        if spare != 0u && spare <= pages.pool.y { return; }
        atomicAdd(&rank_state[base + RANK_SPARE], 1u);
    }
    atomicStore(&table_read[entry * PAGE_READ + PAGE_SLOT], PAGE_ABSENT);
    page_release(entry, stored - 1u);
    atomicAdd(&counters[14], 1u);
}

// Rebuilds this frame's free list from the owner words, after every release and before
// `adopt_view`, so a slot freed this frame is reusable and no stale list can hand one out twice.
@compute @workgroup_size(MARK_GROUP * MARK_GROUP, 1, 1)
fn gather_free(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = id.x;
    if slot >= pages.pool.y || atomicLoad(&alloc[owner_word(slot)]) != 0u { return; }
    let at = atomicAdd(&alloc[ALLOC_FREE], 1u);
    atomicStore(&alloc[ALLOC_LIST + at], slot);
}

// Seats this frame's marked pages: everything under the cutoff gets a slot, the cutoff rank
// competes for what the residents left of the quota, and everything past it is DENIED and counted —
// the panel's answer to who the share turned away.
@compute @workgroup_size(MARK_GROUP * MARK_GROUP, 1, 1)
fn adopt_view(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(num_workgroups) groups: vec3<u32>,
) {
    // Folded past 65 535 workgroups, the same shape the cull uses (#1579).
    let within = id.y * (groups.x * MARK_GROUP * MARK_GROUP) + id.x;
    if within >= view_span() { return; }
    let entry = view_base() + within;
    if !mark_test(entry) { return; }
    if atomicLoad(&table_read[entry * PAGE_READ + PAGE_SLOT]) != PAGE_ABSENT { return; }
    let base = rank_base();
    let cutoff = atomicLoad(&rank_state[base + RANK_CUTOFF]);
    let rank = entry_rank(within);
    if rank > cutoff {
        atomicAdd(&counters[13], 1u);
        return;
    }
    if rank == cutoff {
        let quota = atomicSub(&rank_state[base + RANK_QUOTA], 1u);
        if quota == 0u || quota > pages.pool.y {
            atomicAdd(&rank_state[base + RANK_QUOTA], 1u);
            atomicAdd(&counters[13], 1u);
            return;
        }
    }
    let slot = page_alloc(entry);
    if slot == PAGE_MISS {
        atomicAdd(&counters[13], 1u);
        return;
    }
    page_stamp(entry, slot, pages.life.x);
    atomicAdd(&counters[8], 1u);
}

// Moves the resolution bias one step per frame toward the coarsest marking that fits the room
// (#943).
@compute @workgroup_size(1, 1, 1)
fn bias_view() {
    let base = rank_base();
    let word = atomicLoad(&rank_state[base + RANK_BIAS]);
    // The one this frame marked with, before it moves: the shading works its levels out again.
    atomicStore(&table_read[view_base() * PAGE_READ + PAGE_LOD], word >> 8u);
    var local_bias = word & 0xffu;
    var sun_bias = word >> 8u;
    let cutoff = atomicLoad(&rank_state[base + RANK_CUTOFF]);
    var patience = atomicLoad(&rank_state[base + RANK_PATIENCE]);
    // The room the others leave, not the plan's share: the share shrinks with this view's own
    // demand, so a bias measured against it would chase itself (#2130).
    let budget = atomicLoad(&rank_state[base + RANK_ROOM]);

    // 🔴 Read on BOTH branches now. The raise used to step by one and wait for the next frame to see
    // whether that was enough, so a scene needing four steps took four frames to stop denying and
    // up to ninety-six to give them back.
    var sun_demand = 0u;
    var local_demand = 0u;
    var total = 0u;
    for (var r = 0u; r < RANKS; r = r + 1u) {
        let d = atomicLoad(&rank_state[base + r]);
        total = total + d;
        if r < pages.chain.w {
            sun_demand = sun_demand + d;
        } else {
            local_demand = local_demand + d;
        }
    }

    // 🔴 The allocator's own ledger, taken here because this is the one single-threaded pass that
    // runs AFTER `adopt_view` — so it reports what the seating actually left, not what the plan
    // intended.
    let free = atomicLoad(&alloc[ALLOC_FREE]);
    let left = free - min(atomicLoad(&alloc[ALLOC_CURSOR]), free);
    atomicStore(&counters[17], pages.pool.y - min(left, pages.pool.y));
    atomicStore(&counters[18], left);
    atomicStore(&counters[19], total);

    if cutoff < RANKS {
        // ⚠️ Four pages become one per step is the OPTIMISTIC estimate, and it is chosen on
        // purpose. Raising too little costs one more frame of denials; raising too much costs blur
        // the player sees. The error belongs on the low side.
        var local_room = LOCAL_BIAS_MAX - min(local_bias, LOCAL_BIAS_MAX);
        var extra = local_room;
        for (var k = 1u; k <= local_room; k = k + 1u) {
            if sun_demand + (local_demand >> (2u * k)) <= budget {
                extra = k;
                break;
            }
        }
        local_bias = local_bias + extra;
        let local_left = local_demand >> (2u * extra);
        // The sun pays only when the cut landed among ITS ranks, and
        // only once the lamps have given everything they have.
        if local_bias >= LOCAL_BIAS_MAX && cutoff < pages.chain.w {
            let sun_room = SUN_BIAS_MAX - min(sun_bias, SUN_BIAS_MAX);
            var sun_extra = sun_room;
            for (var k = 1u; k <= sun_room; k = k + 1u) {
                if (sun_demand >> (2u * k)) + local_left <= budget {
                    sun_extra = k;
                    break;
                }
            }
            sun_bias = sun_bias + sun_extra;
        }
        patience = 0u;
    } else {
        patience = patience + 1u;
        // ⚠️ Growth is FOUR times a level here, the pessimistic estimate, for the same reason
        // inverted: an unwind that over-reaches is the blur coming straight back next frame.
        let others = total - sun_demand;
        var back = 0u;
        for (var k = 1u; k <= sun_bias; k = k + 1u) {
            if others + (sun_demand << (2u * k)) <= budget {
                back = k;
            } else {
                break;
            }
        }
        if back > 0u {
            sun_bias = sun_bias - back;
            patience = 0u;
        } else {
            let rest = total - local_demand;
            var local_back = 0u;
            for (var k = 1u; k <= local_bias; k = k + 1u) {
                if rest + (local_demand << (2u * k)) <= budget {
                    local_back = k;
                } else {
                    break;
                }
            }
            if local_back > 0u {
                local_bias = local_bias - local_back;
                patience = 0u;
            } else if patience >= PATIENCE_FRAMES && (sun_bias > 0u || local_bias > 0u) {
                // Trial: the proof is unavailable — coarse levels do not
                // quadruple — so probe, and let the raise arbitrate.
                if sun_bias > 0u {
                    sun_bias = sun_bias - 1u;
                } else {
                    local_bias = local_bias - 1u;
                }
                patience = 0u;
            }
        }
    }
    atomicStore(&rank_state[base + RANK_PATIENCE], patience);
    let packed = local_bias | (sun_bias << 8u);
    atomicStore(&rank_state[base + RANK_BIAS], packed);
    // What the pool is converging to, for the panel.
    atomicStore(&counters[4], packed);
}

