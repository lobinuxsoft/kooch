// The probe tables' passes, in the frame's order (#2202): the current table is rebuilt from the
// visible tiles and the probes still kept, each key takes its old slot or a free one, and the slots
// left without a probe are listed for the next frame. Nothing here depends on the light.

// Which cascade a pass runs for.
override CASCADE: u32 = 0u;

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

// A tile's surface this frame.
struct TileSpot {
    seen: bool,
    world: vec3<f32>,
    normal: vec3<f32>,
    spot: Spot,
}

// Another pixel of the tile every frame, so what falls between tiles is seen within a few. The
// insert, the count and the ray all ask here, and get the same one.
fn tile_spot(tile: vec2<u32>) -> TileSpot {
    var out: TileSpot;
    let corner = tile * split.tiles.w;
    if any(corner >= split.size.xy) {
        return out;
    }
    let seed = mix_key(tile.y * split.tiles.x + tile.x);
    let random = vec2<u32>(seed, mix_key(seed)) + split.clock.x * vec2<u32>(3242174889u, 2447445413u);
    let within = ((random >> vec2<u32>(16u)) * split.tiles.w) >> vec2<u32>(16u);
    let pixel = min(corner + within, split.size.xy - vec2<u32>(1u));
    let depth = textureLoad(depth_tex, vec2<i32>(pixel), 0);
    if depth <= 0.0 {
        return out;
    }
    out.world = world_at(pixel, depth);
    out.normal = depth_normal(pixel, out.world);
    out.spot = spot_at(out.world, out.normal);
    out.seen = out.spot.lod.level >= 0;
    return out;
}

fn tile_keys(tile: vec2<u32>) -> vec2<u32> {
    let own = tile_spot(tile);
    if !own.seen {
        return vec2<u32>(SPLIT_NONE);
    }
    return spot_keys(own.spot);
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
    var slot = find_slot(CASCADE, key, 1u - split.clock.y);
    if slot == SPLIT_NONE {
        let turn = atomicAdd(&counters[counter_at(COUNT_ASKED + CASCADE)], 1u);
        if turn < atomicLoad(&counters[last_counter(COUNT_FREED + CASCADE)]) {
            slot = free_slots[c.w + turn];
            born[c.w + slot] = split.clock.x;
            atomicStore(&expiry[c.w + slot], 0u);
        }
    }
    slot_of[entry] = slot;
    if slot == SPLIT_NONE {
        return;
    }
    keys[c.w + slot] = whole_key(key, CASCADE);
    alive[c.w + slot] = split.clock.x;
    atomicAdd(&counters[counter_at(COUNT_PROBES + CASCADE)], 1u);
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

@compute @workgroup_size(64)
fn split_free(@builtin(global_invocation_id) id: vec3<u32>) {
    if id.x >= split.size.w {
        return;
    }
    atomicStore(&ray_words[id.x], 0u);
    atomicStore(&ray_words[split.size.w * 2u + id.x], 0u);
    if alive[id.x] == split.clock.x {
        return;
    }
    let n = cascade_of(id.x);
    let c = split.cascades[n];
    let top = atomicAdd(&counters[counter_at(COUNT_FREED + n)], 1u);
    free_slots[c.w + top] = id.x - c.w;
}
