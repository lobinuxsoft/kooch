// Extra rays for new probes (#2211): one with few rays behind it is a blotch until more arrive, so
// its tiles shoot several, from a budget the screen shares. A settled view spends none of it.

// Frames a probe may ask, the rays that settle it, and how many more each of its tiles shoots.
const EXTRA_FRAMES: u32 = 16u;
const EXTRA_SETTLED: f32 = 128.0;
const EXTRA_SHOTS: u32 = 3u;
// Bins an extra ray may touch: a cascade's each, in two levels.
const EXTRA_RECORD: u32 = SPLIT_CASCADES * 2u;

fn extra_at() -> u32 {
    let points = (split.size.y + split.mode.y - 1u) / split.mode.y * split.mode.w;
    return split.tiles.x * split.tiles.y * (SPLIT_RECORD + HIT_WORDS) + points * POINT_WORDS;
}

fn extra_count() -> u32 {
    return min(atomicLoad(&counters[counter_at(COUNT_EXTRA)]), split.mode.z);
}

// How many more rays a tile shoots into its probe, each listed for the trace.
fn extra_shots(tile: vec2<u32>, slot: u32) -> u32 {
    let most = split.mode.z;
    let age = split.clock.x - born[slot];
    if most == 0u || age >= EXTRA_FRAMES || (age > 0u && quality[slot] >= EXTRA_SETTLED) {
        return 0u;
    }
    atomicAdd(&counters[counter_at(COUNT_WANTED)], EXTRA_SHOTS);
    // By the last frame's demand, and at random: a list cut short would starve the screen's end.
    let wanted = atomicLoad(&counters[last_counter(COUNT_WANTED)]);
    let share = min(f32(most) / f32(max(wanted, 1u)), 1.0) * f32(EXTRA_SHOTS);
    let seed = mix_key(tile.y * split.tiles.x + tile.x) ^ mix_key(split.clock.x * 197u);
    let shots = u32(share + unit_hash(seed));
    if shots == 0u {
        return 0u;
    }
    let nth = atomicAdd(&counters[counter_at(COUNT_EXTRA)], shots);
    let fits = min(shots, most - min(nth, most));
    for (var i = 0u; i < fits; i = i + 1u) {
        records[extra_at() + nth + i] = tile.x | (tile.y << 16u);
    }
    return fits;
}

// What a lane of a pass over the frame's rays works on: a tile's own, or an extra one of its.
struct Shot {
    real: bool,
    extra: bool,
    tile: vec2<u32>,
    // Where the bins it touched go.
    record: u32,
}

// The rows of workgroups below the tiles' hold the extra rays.
fn shot_at(group: vec2<u32>, tile: vec2<u32>, lane: u32) -> Shot {
    let grid = (split.tiles.xy + vec2<u32>(7u)) / 8u;
    if group.y < grid.y {
        let record = (tile.y * split.tiles.x + tile.x) * SPLIT_RECORD;
        return Shot(all(tile < split.tiles.xy), false, tile, record);
    }
    let nth = ((group.y - grid.y) * grid.x + group.x) * 64u + lane;
    if nth >= extra_count() {
        return Shot(false, true, tile, 0u);
    }
    let packed = records[extra_at() + nth];
    let record = extra_at() + split.mode.z + nth * EXTRA_RECORD;
    return Shot(true, true, vec2<u32>(packed & 0xffffu, packed >> 16u), record);
}
