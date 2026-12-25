// 64-bit integers as (low, high) words: WGSL has none, and a point's |A|² needs 58 bits. A generator
// shares the module, so the names say 64.

fn mul32(a: u32, b: u32) -> vec2<u32> {
    let a0 = a & 0xffffu;
    let a1 = a >> 16u;
    let b0 = b & 0xffffu;
    let b1 = b >> 16u;
    let p00 = a0 * b0;
    let p01 = a0 * b1;
    let p10 = a1 * b0;
    let p11 = a1 * b1;
    let mid = (p00 >> 16u) + (p01 & 0xffffu) + (p10 & 0xffffu);
    let lo = (p00 & 0xffffu) | (mid << 16u);
    let hi = p11 + (p01 >> 16u) + (p10 >> 16u) + (mid >> 16u);
    return vec2<u32>(lo, hi);
}

fn add64(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    let lo = a.x + b.x;
    return vec2<u32>(lo, a.y + b.y + select(0u, 1u, lo < a.x));
}

fn sub64(a: vec2<u32>, b: vec2<u32>) -> vec2<u32> {
    return vec2<u32>(a.x - b.x, a.y - b.y - select(0u, 1u, a.x < b.x));
}

// A two's complement value, rounded once per word.
fn round64(a: vec2<u32>) -> f32 {
    let negative = (a.y >> 31u) != 0u;
    var m = a;
    if (negative) {
        m = sub64(vec2<u32>(0u), a);
    }
    let v = f32(m.y) * 4294967296.0 + f32(m.x);
    return select(v, -v, negative);
}

fn square64(v: i32) -> vec2<u32> {
    let m = u32(abs(v));
    return mul32(m, m);
}

// unit² · (|A|² − (r / unit)²) for an integer point `a`, `(r / unit)²` as low and high words and
// what they leave: exact until the last rounding, so two tiles sharing the point agree bit for bit
// (#1933).
fn excess_at(a: vec3<i32>, square: vec2<u32>, rest: f32, unit: f32) -> f32 {
    let s = add64(add64(square64(a.x), square64(a.y)), square64(a.z));
    return (round64(sub64(s, square)) - rest) * unit * unit;
}
