// The region's payload (#2076, #2114): vertex pages and meshlet slots of one size each, so they
// never fragment, kept free as stacks of indices; the meshlets' descriptors in segregated free
// lists by class, linked through their first word. A dispatch either takes or gives back, never
// both: what a split leaves over spills, and the next give-back pass lists it. Needs `frame`,
// `control` and `meshes`.

@group(0) @binding(24) var<storage, read_write> heap: Heap;
// Words, not floats: a link is a page index, a subnormal as f32 that may flush to zero (#2114).
// Atomic, so a link is read from L2: a plain load can hit a CU's cache holding the unit's old
// link while the atomic head is current, and the list hands one unit out twice (#2114).
@group(0) @binding(25) var<storage, read_write> pool_vertices: array<atomic<u32>>;
@group(0) @binding(26) var<storage, read_write> pool_meshlet_vertices: array<atomic<u32>>;
@group(0) @binding(27) var<storage, read_write> pool_triangles: array<atomic<u32>>;
@group(0) @binding(28) var<storage, read_write> pool_meshlets: array<atomic<u32>>;
// Free mesh ids, pages and slots, each a stack whose count is in `heap`: nothing links through a
// free unit, so neither a write into one nor a pop losing a race can hand it out twice (#2114).
@group(0) @binding(33) var<storage, read_write> free_ids: array<u32>;
@group(0) @binding(34) var<storage, read_write> free_pages: array<u32>;
@group(0) @binding(35) var<storage, read_write> free_slots: array<u32>;

// Mirror `VERTEX_FLOATS` and `MESHLET_WORDS` in write.wgsl.
const VERTEX_FLOATS: u32 = 8u;
const MESHLET_WORDS: u32 = 28u;

// The smallest class holding `n` elements, `n` > 0.
fn class_of(n: u32) -> u32 {
    if (n <= 16u) {
        return n - 1u;
    }
    let o = firstLeadingBit(n);
    let step = 1u << (o - 2u);
    return 16u + (o - 4u) * 4u + (n - (1u << o) + step - 1u) / step;
}

// The largest class no bigger than `n`, `n` > 0.
fn class_below(n: u32) -> u32 {
    if (n <= 16u) {
        return n - 1u;
    }
    let o = firstLeadingBit(n);
    return 16u + (o - 4u) * 4u + (n - (1u << o)) / (1u << (o - 2u));
}

fn class_size(c: u32) -> u32 {
    if (c < 16u) {
        return c + 1u;
    }
    let o = 4u + (c - 16u) / 4u;
    return (1u << o) + ((c - 16u) % 4u) * (1u << (o - 2u));
}

// Elements array `a` holds; triangles are counted in words.
fn capacity(a: u32) -> u32 {
    switch a {
        case 0u: { return frame.sizes.x; }
        case 1u: { return frame.sizes.y; }
        case 2u: { return frame.sizes.z / 4u; }
        default: { return frame.sizes.w; }
    }
}

fn link_of(a: u32, r: u32) -> u32 {
    switch a {
        case 0u: { return atomicLoad(&pool_vertices[r * VERTEX_FLOATS]); }
        case 1u: { return atomicLoad(&pool_meshlet_vertices[r]); }
        case 2u: { return atomicLoad(&pool_triangles[r]); }
        default: { return atomicLoad(&pool_meshlets[r * MESHLET_WORDS]); }
    }
}

fn set_link(a: u32, r: u32, next: u32) {
    switch a {
        case 0u: { atomicStore(&pool_vertices[r * VERTEX_FLOATS], next); }
        case 1u: { atomicStore(&pool_meshlet_vertices[r], next); }
        case 2u: { atomicStore(&pool_triangles[r], next); }
        default: { atomicStore(&pool_meshlets[r * MESHLET_WORDS], next); }
    }
}

// Links `r` before it shows: a head swapped first let a pop read a link not yet written (#2114).
fn push_range(a: u32, c: u32, r: u32) {
    let list = a * CLASSES + c;
    loop {
        let h = atomicLoad(&heap.heads[list]);
        set_link(a, r, h);
        if (atomicCompareExchangeWeak(&heap.heads[list], h, r).exchanged) {
            return;
        }
    }
}

// Gives back a range taken for `n` elements.
fn free_range(a: u32, r: u32, n: u32) {
    if (n > 0u && r != NONE) {
        let c = class_of(n);
        push_range(a, c, r);
        atomicSub(&heap.live[a], class_size(c));
    }
}

fn pop_class(a: u32, c: u32) -> u32 {
    let head = &heap.heads[a * CLASSES + c];
    // Every other job can win the head first: a bound below that fails with ranges left.
    for (var guard = 0u; guard <= frame.jobs; guard++) {
        let h = atomicLoad(head);
        if (h == NONE) {
            return NONE;
        }
        if (atomicCompareExchangeWeak(head, h, link_of(a, h)).exchanged) {
            return h;
        }
    }
    return NONE;
}

fn bump_by(a: u32, size: u32) -> u32 {
    let cap = capacity(a);
    // One add, given back on a miss: a CAS loop under contention failed with room left.
    let b = atomicAdd(&heap.bump[a], size);
    if (b > cap || cap - b < size) {
        atomicSub(&heap.bump[a], size);
        return NONE;
    }
    return b;
}

// A range for `n` > 0 elements: its class, else fresh room, else a larger range split.
fn take_range(a: u32, n: u32) -> u32 {
    let size = class_size(class_of(n));
    let r = find_range(a, n);
    if (r != NONE) {
        atomicAdd(&heap.live[a], size);
    }
    return r;
}

fn find_range(a: u32, n: u32) -> u32 {
    let c = class_of(n);
    let size = class_size(c);
    var r = pop_class(a, c);
    if (r != NONE) {
        return r;
    }
    r = bump_by(a, size);
    if (r != NONE) {
        return r;
    }
    let s = atomicAdd(&control.spills, 1u);
    if (s >= SPILLS) {
        return NONE;
    }
    heap.spill[s * 3u] = a;
    heap.spill[s * 3u + 2u] = 0u;
    for (var k = c + 1u; k < CLASSES; k++) {
        let h = pop_class(a, k);
        if (h != NONE) {
            heap.spill[s * 3u + 1u] = h + size;
            heap.spill[s * 3u + 2u] = class_size(k) - size;
            return h;
        }
    }
    return NONE;
}

// Lists spill `s`'s leftover as class-sized pieces. Push-only passes.
fn drain_spill(s: u32) {
    let a = heap.spill[s * 3u];
    var at = heap.spill[s * 3u + 1u];
    var rest = heap.spill[s * 3u + 2u];
    for (var guard = 0u; guard < 128u && rest > 0u; guard++) {
        let piece = class_below(rest);
        push_range(a, piece, at);
        at += class_size(piece);
        rest -= class_size(piece);
    }
}

fn spill_count() -> u32 {
    return min(atomicLoad(&control.spills), SPILLS);
}

// Elements of array `a` one unit takes: a page of vertices, a slot's meshlet vertices.
fn unit_size(a: u32) -> u32 {
    return select(MV_SLOT, PAGE, a == 0u);
}

// Units array `a` holds; a slot also needs its triangle words.
fn units(a: u32) -> u32 {
    if (a == 0u) {
        return capacity(0u) / PAGE;
    }
    return min(capacity(1u) / MV_SLOT, capacity(2u) / TRI_WORDS);
}

// `heap.tops` of the id stack; pages and slots are counted at their array's index.
const STACK_IDS: u32 = 2u;

// Stack `s`'s top index, NONE when empty. Only a take-only pass calls it: once one call finds the
// stack empty every later one does, so handing the ticket back is safe.
fn take_ticket(s: u32) -> u32 {
    let n = bitcast<i32>(atomicSub(&heap.tops[s], 1u));
    if (n > 0) {
        return u32(n - 1);
    }
    atomicAdd(&heap.tops[s], 1u);
    return NONE;
}

fn stacked(a: u32, i: u32) -> u32 {
    if (a == 0u) {
        return free_pages[i];
    }
    return free_slots[i];
}

// Gives unit `u` back; each unit is in the stack once, so it never overflows.
fn stack(a: u32, u: u32) {
    let i = atomicAdd(&heap.tops[a], 1u);
    if (a == 0u && i < arrayLength(&free_pages)) {
        free_pages[i] = u;
    } else if (a == 1u && i < arrayLength(&free_slots)) {
        free_slots[i] = u;
    }
}

// One vertex page (`a` 0) or meshlet slot (`a` 1): a freed one, else fresh room.
fn take_unit(a: u32) -> u32 {
    let size = unit_size(a);
    var u = NONE;
    let n = take_ticket(a);
    if (n != NONE) {
        u = stacked(a, n);
    } else {
        let b = atomicAdd(&heap.bump[a], size);
        if (b / size >= units(a)) {
            atomicSub(&heap.bump[a], size);
            return NONE;
        }
        u = b / size;
        if (a == 1u) {
            atomicAdd(&heap.bump[2], TRI_WORDS);
        }
    }
    atomicAdd(&heap.live[a], size);
    if (a == 1u) {
        atomicAdd(&heap.live[2], TRI_WORDS);
    }
    return u;
}

fn free_unit(a: u32, u: u32) {
    stack(a, u);
    atomicSub(&heap.live[a], unit_size(a));
    if (a == 1u) {
        atomicSub(&heap.live[2], TRI_WORDS);
    }
}

// A freed mesh waits `QUARANTINE` generations before its pages, slots, descriptors and id go back,
// so nothing still reading it sees them taken again (#2114). Its owner word holds the generation.
const QUARANTINE: u32 = 2u;
const RETIRED: u32 = 0x80000000u;

// What mesh `m` counts for in `heap.live`, which leaves out the ones in quarantine: read as need,
// they made the budget and the LOD scale swing under a still camera (#2118).
fn live_of(m: u32) -> vec4<u32> {
    let held = meshes[m];
    return vec4<u32>(
        min(held.held.x, PAGES) * unit_size(0u),
        held.held.y * unit_size(1u),
        held.held.y * TRI_WORDS,
        class_size(class_of(held.sizes.w)),
    );
}

// `owner` is the node part that took it: an id freed and taken again by another part is not
// the caller's to free (#2114). Push-only passes.
fn free_mesh(m: u32, owner: u32) {
    if (!holds_mesh(m)) {
        return;
    }
    let held = meshes[m];
    if (held.held.z != owner || held.sizes.w == 0u) {
        atomicAdd(&heap.doubles, 1u);
        return;
    }
    meshes[m].held.z = RETIRED | (control.plan & ~RETIRED);
    let live = live_of(m);
    for (var a = 0u; a < 4u; a++) {
        atomicSub(&heap.live[a], live[a]);
    }
}

// Thread `m` of a push-only pass gives back mesh `m` once its quarantine is over.
fn release_due(m: u32) {
    if (m >= atomicLoad(&heap.id_bump)) {
        return;
    }
    let held = meshes[m];
    let z = held.held.z;
    if (z < RETIRED || z == NONE || ((control.plan - z) & ~RETIRED) < QUARANTINE) {
        return;
    }
    // `free_mesh` took it off the count already, and giving it back does again.
    let live = live_of(m);
    for (var a = 0u; a < 4u; a++) {
        atomicAdd(&heap.live[a], live[a]);
    }
    for (var i = 0u; i < min(held.held.x, PAGES); i++) {
        free_unit(0u, held.pages[i]);
    }
    // Read before the descriptors go back: a freed range links through its first word.
    for (var t = 0u; t < held.held.y; t++) {
        let first_mv = atomicLoad(&pool_meshlets[(held.held.w + t) * MESHLET_WORDS]);
        free_unit(1u, first_mv / MV_SLOT);
    }
    free_range(3u, held.held.w, held.sizes.w);
    meshes[m].sizes = vec4<u32>(0u);
    meshes[m].held.z = NONE;
    meshes[m].held.x = 0u;
    let i = atomicAdd(&heap.tops[STACK_IDS], 1u);
    if (i < arrayLength(&free_ids)) {
        free_ids[i] = m;
    }
}
