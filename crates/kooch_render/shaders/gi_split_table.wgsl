// The probe tables' passes, in the frame's order (#2202): the current table is rebuilt from the
// visible tiles and the probes still kept, each key takes its old slot or a free one, and the slots
// left without a probe are listed for the next frame. Nothing here depends on the light.

// Two halves of keys. Atomic only while it is built: `gi_split_find.wgsl` reads it plain, cached.
@group(0) @binding(2) var<storage, read_write> table: array<atomic<u32>>;
// A dispatch's three words and a pad for every cascade's live slots.
@group(1) @binding(0) var<storage, read_write> live_args: array<vec4<u32>, 4>;

// Lock-free: an insert that meets a larger key takes its entry and carries that key on.
fn insert_key(n: u32, key: u32) {
    let c = split.cascades[n];
    let base = split.clock.y * split.size.z + c.z;
    var item = key;
    var at = mix_key(item) & (c.y - 1u);
    for (var i = 0u; i < SPLIT_WALK; i = i + 1u) {
        let seen = atomicMin(&table[base + at], item);
        if seen == SPLIT_NONE || seen == item {
            return;
        }
        item = max(item, seen);
        at = (at + 1u) & (c.y - 1u);
    }
    atomicAdd(&counters[counter_at(COUNT_LOST)], 1u);
}

// The slot a key had in the last frame's half, counted from the cascade's first.
fn old_slot(n: u32, key: u32) -> u32 {
    let c = split.cascades[n];
    let base = (1u - split.clock.y) * split.size.z + c.z;
    var at = mix_key(key) & (c.y - 1u);
    for (var i = 0u; i < SPLIT_WALK; i = i + 1u) {
        let seen = atomicLoad(&table[base + at]);
        if seen == key {
            return slot_of[base + at];
        }
        if seen == SPLIT_NONE {
            return SPLIT_NONE;
        }
        at = (at + 1u) & (c.y - 1u);
    }
    return SPLIT_NONE;
}

@compute @workgroup_size(64)
fn split_reset(@builtin(global_invocation_id) id: vec3<u32>) {
    let i = id.x;
    if i < split.size.z * 2u {
        atomicStore(&table[i], SPLIT_NONE);
        slot_of[i] = SPLIT_NONE;
    }
    if i < split.size.w {
        let n = cascade_of(i);
        free_slots[i] = i - split.cascades[n].w;
        alive[i] = 0u;
        born[i] = 0u;
        atomicStore(&expiry[i], 0u);
    }
    if i < COUNT_WORDS * 2u {
        let word = i % COUNT_WORDS;
        let freed = word >= COUNT_FREED && word < COUNT_FREED + SPLIT_CASCADES;
        atomicStore(&counters[i], select(0u, split.cascades[(word - COUNT_FREED) & 3u].x, freed));
    }
}

fn cascade_of(slot: u32) -> u32 {
    var n = 0u;
    for (var i = 1u; i < SPLIT_CASCADES; i = i + 1u) {
        n = select(n, i, slot >= split.cascades[i].w);
    }
    return n;
}

@compute @workgroup_size(64)
fn split_clear(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x < split.size.z {
        atomicStore(&table[split.clock.y * split.size.z + id.x], SPLIT_NONE);
    }
    if id.x < COUNT_WORDS {
        atomicStore(&counters[counter_at(id.x)], select(0u, split.clock.x, id.x == COUNT_TICK));
    }
}

var<workgroup> group_keys: array<vec2<u32>, 64>;

// A probe covers many tiles, so only the first of a run in the group inserts it.
@compute @workgroup_size(8, 8)
fn split_insert(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(local_invocation_id) at: vec3<u32>,
    @builtin(local_invocation_index) index: u32,
) {
    let own = tile_keys(id.xy);
    group_keys[index] = own;
    workgroupBarrier();
    var left = vec2<u32>(SPLIT_NONE);
    var above = vec2<u32>(SPLIT_NONE);
    if at.x > 0u {
        left = group_keys[index - 1u];
    }
    if at.y > 0u {
        above = group_keys[index - 8u];
    }
    for (var i = 0u; i < 2u; i = i + 1u) {
        let key = own[i];
        if key != SPLIT_NONE && all(left != vec2<u32>(key)) && all(above != vec2<u32>(key)) {
            insert_key(0u, key);
        }
    }
}

// The probes the last frame's hits read their bounce from.
@compute @workgroup_size(8, 8)
fn split_insert_hits(@builtin(global_invocation_id) id: vec3<u32>) {
    let hit = tile_hit(id.xy);
    if hit.seen {
        insert_key(0u, spot_key(hit.spot, hit.spot.lod.level + HIT_COARSER));
    }
}

// Last frame's finest probes still inside their lifetime. One whose body left, or that fell out of
// the window its wrapped cell is unique in, ends here.
@compute @workgroup_size(64)
fn split_keep(@builtin(global_invocation_id) id: vec3<u32>) {
    let slot = id.x;
    if slot >= split.cascades[0].x || alive[slot] != split.clock.x - 1u {
        return;
    }
    if atomicLoad(&expiry[slot]) < split.clock.x {
        return;
    }
    let key = keys[slot];
    let level = key.w & 15;
    let body = u32(key.w >> 4u);
    if !body_stands(body) || any(abs(key.xyz - eye_cell(level, body, 0u)) > vec3<i32>(62)) {
        return;
    }
    insert_key(0u, key_of(key.xyz, level, body));
}

// A newborn's bins, unlit: they still hold what the slot's last probe saw.
fn darken(slot: u32) {
    let words = split.bins[CASCADE].x / 32u;
    let first = split.parts.y + split.bins[CASCADE].y / 32u + slot * words;
    for (var i = 0u; i < words; i = i + 1u) {
        atomicStore(&ray_words[first + i], 0u);
    }
}

@compute @workgroup_size(64)
fn split_assign(@builtin(global_invocation_id) id: vec3<u32>) {
    let c = split.cascades[CASCADE];
    if id.x >= c.y {
        return;
    }
    let entry = split.clock.y * split.size.z + c.z + id.x;
    let key = atomicLoad(&table[entry]);
    if key == SPLIT_NONE {
        return;
    }
    var slot = old_slot(CASCADE, key);
    if slot == SPLIT_NONE {
        let turn = atomicAdd(&counters[counter_at(COUNT_ASKED + CASCADE)], 1u);
        if turn < atomicLoad(&counters[last_counter(COUNT_FREED + CASCADE)]) {
            slot = free_slots[c.w + turn];
            born[c.w + slot] = split.clock.x;
            darken(slot);
            atomicStore(&expiry[c.w + slot], 0u);
        }
    }
    slot_of[entry] = slot;
    if slot == SPLIT_NONE {
        return;
    }
    keys[c.w + slot] = whole_key(key, CASCADE);
    alive[c.w + slot] = split.clock.x;
    let nth = atomicAdd(&counters[counter_at(COUNT_PROBES + CASCADE)], 1u);
    free_slots[split.size.w + c.w + nth] = slot;
}

// The cells of a cascade that hold the finer one's probes.
@compute @workgroup_size(64)
fn split_fill(@builtin(global_invocation_id) id: vec3<u32>) {
    let finer = split.cascades[CASCADE - 1u];
    if id.x >= finer.x || alive[finer.w + id.x] != split.clock.x {
        return;
    }
    let key = keys[finer.w + id.x];
    // An arithmetic shift, so it halves toward minus infinity as a cell's parent does.
    insert_key(CASCADE, key_of(key.xyz >> vec3<u32>(1u), key.w & 15, u32(key.w >> 4u)));
}

// A workgroup a live slot, laid in rows.
@compute @workgroup_size(1)
fn split_args() {
    for (var n = 0u; n < SPLIT_CASCADES; n = n + 1u) {
        let live = atomicLoad(&counters[counter_at(COUNT_PROBES + n)]);
        live_args[n] = vec4<u32>(min(live, SLOT_ROW), (live + SLOT_ROW - 1u) / SLOT_ROW, 1u, 0u);
    }
}

// Every cascade starts at a whole workgroup (`GROUP` in `gi/split/pool.rs`), so a group's lanes share
// one counter and the driver adds them up in one atomic.
@compute @workgroup_size(64)
fn split_free(
    @builtin(global_invocation_id) id: vec3<u32>,
    @builtin(workgroup_id) group: vec3<u32>,
) {
    if id.x >= split.size.w {
        return;
    }
    atomicStore(&ray_words[id.x], 0u);
    atomicStore(&ray_words[split.size.w * 2u + id.x], 0u);
    if alive[id.x] == split.clock.x {
        return;
    }
    let n = cascade_of(group.x * 64u);
    let first = split.cascades[n].w;
    let top = atomicAdd(&counters[counter_at(COUNT_FREED + n)], 1u);
    free_slots[first + top] = id.x - first;
}
