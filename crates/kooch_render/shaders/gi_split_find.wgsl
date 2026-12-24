// The probe tables once built (#2202): the passes after them only look keys up.

@group(0) @binding(2) var<storage, read_write> table: array<u32>;

// A key's slot this frame, counted from the cascade's first. Both loads go out together: the slot is
// almost always the first entry's.
fn find_slot(n: u32, key: u32) -> u32 {
    let c = split.cascades[n];
    let base = split.clock.y * split.size.z + c.z;
    var at = mix_key(key) & (c.y - 1u);
    for (var i = 0u; i < SPLIT_WALK; i = i + 1u) {
        let seen = table[base + at];
        let slot = slot_of[base + at];
        if seen == key {
            return slot;
        }
        if seen == SPLIT_NONE {
            return SPLIT_NONE;
        }
        at = (at + 1u) & (c.y - 1u);
    }
    return SPLIT_NONE;
}

// [`find_slot`] for four keys at once.
fn find_four(n: u32, keys: vec4<u32>) -> vec4<u32> {
    let c = split.cascades[n];
    let base = vec4<u32>(split.clock.y * split.size.z + c.z);
    let mask = vec4<u32>(c.y - 1u);
    var at = vec4<u32>(mix_key(keys.x), mix_key(keys.y), mix_key(keys.z), mix_key(keys.w)) & mask;
    var found = vec4<u32>(SPLIT_NONE);
    var walking = vec4<bool>(true);
    for (var i = 0u; i < SPLIT_WALK; i = i + 1u) {
        let e = base + at;
        let seen = vec4<u32>(table[e.x], table[e.y], table[e.z], table[e.w]);
        let slots = vec4<u32>(slot_of[e.x], slot_of[e.y], slot_of[e.z], slot_of[e.w]);
        found = select(found, slots, walking & (seen == keys));
        walking = walking & (seen != keys) & (seen != vec4<u32>(SPLIT_NONE));
        if !any(walking) {
            break;
        }
        at = (at + vec4<u32>(1u)) & mask;
    }
    return found;
}

// The keys of the four cells that share the lowest one's z, x first.
fn four_keys(low: vec3<i32>, level: i32, body: u32) -> vec4<u32> {
    return vec4<u32>(
        key_of(low, level, body),
        key_of(low + vec3<i32>(1, 0, 0), level, body),
        key_of(low + vec3<i32>(0, 1, 0), level, body),
        key_of(low + vec3<i32>(1, 1, 0), level, body),
    );
}

// The live slot a workgroup of a list's dispatch takes.
fn listed_slot(group: vec3<u32>) -> u32 {
    let nth = group.y * SLOT_ROW + group.x;
    if nth >= atomicLoad(&counters[counter_at(COUNT_PROBES + CASCADE)]) {
        return SPLIT_NONE;
    }
    return free_slots[split.size.w + split.cascades[CASCADE].w + nth];
}
