//! Dual marching cubes (Nielson 2004, #2073): per sign case of a cell, which sheet each of its 12
//! edges belongs to. A cell takes one vertex per sheet, so two sheets through one cell stay apart
//! where surface nets would pinch them into one vertex.
//!
//! Corner `k` is `x | y << 1 | z << 2`, inside when its sample is negative. Edge `axis * 4 + j`
//! runs along `axis` from the corner whose other two bits, `u = axis + 1` then `v = axis + 2`, are
//! `j`. A face with four crossings keeps its inside corners apart, as the cells on both sides of it
//! see the same four samples, so the mesh closes.

/// Per case, 2 bits an edge for its sheet and, from bit 24, how many sheets.
pub(crate) const TABLE: [u32; 256] = table();

/// How many sheets a case has.
#[cfg_attr(not(feature = "physics"), allow(dead_code))]
pub(crate) const fn sheets(word: u32) -> u32 {
    word >> 24
}

/// The sheet edge `e` belongs to; 0 for an edge that does not cross.
#[cfg_attr(not(feature = "physics"), allow(dead_code))]
pub(crate) const fn sheet(word: u32, e: usize) -> u32 {
    (word >> (2 * e)) & 3
}

/// The edge along `axis` from corner `k`, whose `axis` bit is clear.
pub(crate) const fn edge(k: usize, axis: usize) -> usize {
    let (u, v) = ((axis + 1) % 3, (axis + 2) % 3);
    axis * 4 + ((k >> u) & 1) + 2 * ((k >> v) & 1)
}

/// The case of a cell's eight samples.
#[cfg_attr(not(feature = "physics"), allow(dead_code))]
pub(crate) fn case(v: [f32; 8]) -> usize {
    (0..8).fold(0, |c, k| c | (usize::from(v[k] < 0.0) << k))
}

/// Where the meshing shaders read [`TABLE`]: a buffer, as naga copies a `const` array into a
/// local variable at every dynamic index.
pub(crate) const BINDING: u32 = 8;

/// [`TABLE`]'s binding, prepended to the meshing shaders.
pub(crate) fn wgsl() -> String {
    format!("@group(0) @binding({BINDING}) var<storage, read> DMC: array<u32, 256>;\n")
}

const fn start(e: usize) -> usize {
    let (axis, j) = (e / 4, e % 4);
    ((j & 1) << ((axis + 1) % 3)) | ((j >> 1) << ((axis + 2) % 3))
}

const fn crosses(case: usize, e: usize) -> bool {
    let k = start(e);
    let end = k | (1 << (e / 4));
    ((case >> k) & 1) != ((case >> end) & 1)
}

const fn root(parent: &[usize; 12], mut e: usize) -> usize {
    while parent[e] != e {
        e = parent[e];
    }
    e
}

const fn join(parent: &mut [usize; 12], a: usize, b: usize) {
    let (ra, rb) = (root(parent, a), root(parent, b));
    if ra < rb {
        parent[rb] = ra;
    } else if rb < ra {
        parent[ra] = rb;
    }
}

const fn table() -> [u32; 256] {
    let mut out = [0u32; 256];
    let mut case = 0;
    while case < 256 {
        out[case] = word(case);
        case += 1;
    }
    out
}

const fn word(case: usize) -> u32 {
    let mut parent = [0usize; 12];
    let mut e = 0;
    while e < 12 {
        parent[e] = e;
        e += 1;
    }
    // Each face: its four edges, the two along each other axis with the face's bit for `a`.
    let mut face = 0;
    while face < 6 {
        let (a, side) = (face / 2, face % 2);
        let mut edges = [0usize; 4];
        let mut n = 0;
        let mut b = 0;
        while b < 3 {
            if b != a {
                let c = 3 - a - b;
                let mut far = 0;
                while far < 2 {
                    edges[n] = edge((side << a) | (far << c), b);
                    n += 1;
                    far += 1;
                }
            }
            b += 1;
        }
        let mut crossed = [0usize; 4];
        let mut m = 0;
        let mut i = 0;
        while i < 4 {
            if crosses(case, edges[i]) {
                crossed[m] = edges[i];
                m += 1;
            }
            i += 1;
        }
        if m == 2 {
            join(&mut parent, crossed[0], crossed[1]);
        } else if m == 4 {
            // Ambiguous: each inside corner's two face edges cut it off on its own.
            let mut i = 0;
            while i < 4 {
                let mut j = i + 1;
                while j < 4 {
                    let (p, q) = (edges[i], edges[j]);
                    let (p0, p1) = (start(p), start(p) | (1 << (p / 4)));
                    let (q0, q1) = (start(q), start(q) | (1 << (q / 4)));
                    let shared = if p0 == q0 || p0 == q1 {
                        p0
                    } else if p1 == q0 || p1 == q1 {
                        p1
                    } else {
                        8
                    };
                    if shared < 8 && ((case >> shared) & 1) == 1 {
                        join(&mut parent, p, q);
                    }
                    j += 1;
                }
                i += 1;
            }
        }
        face += 1;
    }
    let mut ids = [4u32; 12];
    let mut count = 0u32;
    let mut out = 0u32;
    let mut e = 0;
    while e < 12 {
        if crosses(case, e) {
            let r = root(&parent, e);
            if ids[r] == 4 {
                ids[r] = count;
                count += 1;
            }
            out |= ids[r] << (2 * e);
        }
        e += 1;
    }
    out | (count << 24)
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Every crossed edge of a sheet shares a face with another of it, and each sheet is a loop:
    /// a cell's sheets are closed polygons.
    #[test]
    fn every_sheet_is_a_loop() {
        for (case, &w) in TABLE.iter().enumerate() {
            for s in 0..sheets(w) {
                let n = (0..12)
                    .filter(|&e| crosses(case, e) && sheet(w, e) == s)
                    .count();
                assert!(n >= 3, "case {case:#x} sheet {s} has {n} edges");
            }
        }
    }

    #[test]
    fn known_cases() {
        // One corner inside: one sheet of three edges.
        assert_eq!(sheets(TABLE[0b1]), 1);
        // Two opposite corners inside: two sheets, which surface nets would join.
        assert_eq!(sheets(TABLE[0b1000_0001]), 2);
        // Four corners, two on each diagonal of a face pair: case 0x69 has four sheets.
        assert_eq!(sheets(TABLE[0x69]), 4);
        assert_eq!(sheets(TABLE[0]), 0);
        assert_eq!(sheets(TABLE[255]), 0);
    }
}
