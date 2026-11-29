//! A height field's lowest and highest texel over power-of-two squares, as in Tevs, Ihrke and
//! Seidel's maximum mipmaps (2008): any footprint's height range in at most four reads per level.

/// Levels from 1 up, each a cell per 2^level texels a side; level 0 is the field's own texels.
#[derive(Clone, Debug, Default, PartialEq)]
pub(crate) struct Pyramid {
    /// Per level from 1, its cells along x and z, and where it starts in `lo` and `hi`.
    sizes: Vec<[u32; 2]>,
    starts: Vec<usize>,
    lo: Vec<u16>,
    hi: Vec<u16>,
}

impl Pyramid {
    /// Over `texels`, `nx` by `nz`, x fastest. Empty when they do not add up.
    pub(crate) fn of(texels: &[u16], nx: u32, nz: u32) -> Self {
        let mut out = Self::default();
        if nx == 0 || nz == 0 || texels.len() as u64 != u64::from(nx) * u64::from(nz) {
            return out;
        }
        let (mut w, mut d) = (nx, nz);
        while w > 1 || d > 1 {
            let (cw, cd) = (w.div_ceil(2), d.div_ceil(2));
            let start = out.lo.len();
            for cz in 0..cd {
                for cx in 0..cw {
                    let (mut lo, mut hi) = (u16::MAX, 0);
                    for z in (2 * cz)..(2 * cz + 2).min(d) {
                        for x in (2 * cx)..(2 * cx + 2).min(w) {
                            let i = (x + z * w) as usize;
                            let (a, b) = match out.starts.last() {
                                None => {
                                    let t = texels.get(i).copied().unwrap_or(0);
                                    (t, t)
                                }
                                Some(&below) => (
                                    out.lo.get(below + i).copied().unwrap_or(0),
                                    out.hi.get(below + i).copied().unwrap_or(u16::MAX),
                                ),
                            };
                            (lo, hi) = (lo.min(a), hi.max(b));
                        }
                    }
                    out.lo.push(lo);
                    out.hi.push(hi);
                }
            }
            out.sizes.push([cw, cd]);
            out.starts.push(start);
            (w, d) = (cw, cd);
        }
        out
    }

    /// The lowest and highest of `texels` (as [`of`](Self::of) took them) over columns `x0..=x1`
    /// and rows `z0..=z1`; `None` for an empty pyramid or a span off the field.
    pub(crate) fn range(
        &self,
        texels: &[u16],
        nx: u32,
        (x0, x1): (u32, u32),
        (z0, z1): (u32, u32),
    ) -> Option<(u16, u16)> {
        if x0 > x1 || z0 > z1 {
            return None;
        }
        // The finest level whose cells split the span at most once per axis.
        let mut level = 0;
        while (x1 >> level) - (x0 >> level) > 1 || (z1 >> level) - (z0 >> level) > 1 {
            level += 1;
        }
        let (mut lo, mut hi) = (u16::MAX, 0);
        for cz in (z0 >> level)..=(z1 >> level) {
            for cx in (x0 >> level)..=(x1 >> level) {
                let (a, b) = match level {
                    0 => {
                        let t = *texels.get((cx + cz * nx) as usize)?;
                        (t, t)
                    }
                    _ => {
                        let at = level as usize - 1;
                        let [w, _] = *self.sizes.get(at)?;
                        let i = self.starts.get(at)? + (cx + cz * w) as usize;
                        (*self.lo.get(i)?, *self.hi.get(i)?)
                    }
                };
                (lo, hi) = (lo.min(a), hi.max(b));
            }
        }
        Some((lo, hi))
    }
}
