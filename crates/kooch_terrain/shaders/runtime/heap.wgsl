// The region's payload ranges (#2076): segregated free lists, linked through each free range's
// first word. WGSL orders no store between workgroups, so a dispatch either pops (by CAS) or
// pushes, never both: what a split leaves over spills, and the next push-only pass lists it.
// Needs `frame`, `control` and `meshes`.

@group(0) @binding(24) var<storage, read_write> heap: Heap;
@group(0) @binding(25) var<storage, read_write> pool_vertices: array<f32>;
@group(0) @binding(26) var<storage, read_write> pool_meshlet_vertices: array<u32>;
@group(0) @binding(27) var<storage, read_write> pool_triangles: array<u32>;
@group(0) @binding(28) var<storage, read_write> pool_meshlets: array<u32>;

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
        case 0u: { return bitcast<u32>(pool_vertices[r * VERTEX_FLOATS]); }
        case 1u: { return pool_meshlet_vertices[r]; }
        case 2u: { return pool_triangles[r]; }
        default: { return pool_meshlets[r * MESHLET_WORDS]; }
    }
}

fn set_link(a: u32, r: u32, next: u32) {
    switch a {
        case 0u: { pool_vertices[r * VERTEX_FLOATS] = bitcast<f32>(next); }
        case 1u: { pool_meshlet_vertices[r] = next; }
        case 2u: { pool_triangles[r] = next; }
        default: { pool_meshlets[r * MESHLET_WORDS] = next; }
    }
}

fn push_range(a: u32, c: u32, r: u32) {
    let next = atomicExchange(&heap.heads[a * CLASSES + c], r);
    set_link(a, r, next);
}

// Gives back a range taken for `n` elements.
fn free_range(a: u32, r: u32, n: u32) {
    if (n > 0u && r != NONE) {
        let c = class_of(n);
        let size = class_size(c);
        // Past a trim's limit it is dropped instead: the region is about to lose it.
        let cap = capacity(a);
        if (r <= cap && cap - r >= size) {
            push_range(a, c, r);
        }
        atomicSub(&heap.live[a], size);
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

// A mesh's ranges and its id go back. Push-only passes.
fn free_mesh(m: u32) {
    if (!holds_mesh(m)) {
        return;
    }
    let held = meshes[m];
    for (var a = 0u; a < 4u; a++) {
        free_range(a, held.first[a], held.sizes[a]);
    }
    meshes[m].first.x = atomicExchange(&heap.ids, m);
}
