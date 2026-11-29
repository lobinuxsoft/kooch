//! How far above and below its base a generator can put the ground (#2069), so `relief` and
//! `depth` come from the graph and never hide ground it makes.

use super::num::{Mode, Num};
use super::{Generator, PlanetValue};
use crate::lod::{Base, Shape};

/// The furthest altitude searched; a generator reaching past it keeps the authored values.
const FAR: f64 = 1.0e5;
/// Halvings after the doubling: the answer is within `bracket / 2^STEPS` of the true reach.
const STEPS: u32 = 12;

impl Generator {
    /// `(relief, depth)`: past them along altitude, no slab of the planet holds a zero. `None` when
    /// the graph cannot be bounded there.
    pub fn shell(&self, shape: &Shape, planet: u32) -> Option<(f64, f64)> {
        let up = self.reach(shape, planet, 1.0)?;
        let down = self.reach(shape, planet, -1.0)?;
        // The GPU evaluates in f32, a hair from the interval's ends.
        Some((up + shape.voxel, down + shape.voxel))
    }

    /// The lowest altitude along `sign` past which the slab out to [`FAR`] holds no zero.
    fn reach(&self, shape: &Shape, planet: u32, sign: f64) -> Option<f64> {
        let holds = |at: f64| -> Option<bool> {
            let (a, b) = (at * sign, (at + FAR) * sign);
            let (lo, hi) = self.slab(shape, planet, a.min(b), a.max(b))?;
            Some(lo <= 0.0 && hi >= 0.0)
        };
        let mut high = 1.0;
        while holds(high)? {
            high *= 2.0;
            if high > FAR {
                return None;
            }
        }
        let mut low = 0.0;
        for _ in 0..STEPS {
            let mid = (low + high) * 0.5;
            match holds(mid)? {
                true => low = mid,
                false => high = mid,
            }
        }
        Some(high)
    }

    /// The SDF's range over every point whose altitude lies in `lo..hi`, anywhere on the planet.
    fn slab(&self, shape: &Shape, planet: u32, lo: f64, hi: f64) -> Option<(f64, f64)> {
        let (position, direction) = match shape.base {
            Base::Sphere => {
                let r = shape.radius + lo.abs().max(hi.abs());
                ([Num::new(-r, r); 3], [Num::new(-1.0, 1.0); 3])
            }
            Base::Plane => {
                let e = Num::new(-shape.extent, shape.extent);
                ([e, Num::new(lo, hi), e], [0.0, 1.0, 0.0].map(Num::point))
            }
        };
        let input = PlanetValue {
            position,
            altitude: Num::new(lo, hi),
            direction,
            radius: shape.radius,
            planet,
            slope: 0.0,
        };
        let value = input.value(&self.module, Mode::Range).ok()?;
        let out = self.run(value, Mode::Range).ok()?;
        (out.lo.is_finite() && out.hi.is_finite()).then_some((out.lo, out.hi))
    }
}
