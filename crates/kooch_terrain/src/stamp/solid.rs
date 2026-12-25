//! How far out a planet's stamps reach, and the ball at its centre none of them opens.

use super::*;

impl Shape {
    /// With `reach` covering every stamp and `core` under all they dig. Relief and depth stay as
    /// authored: grown, they would put a wide stamp's height around the whole planet (#2055).
    pub(crate) fn hold(mut self, stamps: &[Stamp]) -> Self {
        for (min, max) in reaches(stamps, self.base) {
            self.reach = self.reach.max(min.abs().max(max.abs()).length());
        }
        let authored = self.core;
        self.core = stamps
            .iter()
            .filter(|stamp| stamp.enabled)
            .map(|stamp| solid_under(&place(stamp, self.base), authored))
            .fold(authored, f64::min)
            .max(0.0);
        self
    }
}

/// Radius of the ball `stamp` leaves solid in a core of `core`. Hidden behind the authored core,
/// the floor of a trench dug deeper than `depth` showed the sky through it (#2119).
fn solid_under(stamp: &Placed, core: f64) -> f64 {
    let low = match (stamp.operation, stamp.shape) {
        (OPERATION_SUBTRACT, _) => stamp.centre.length() - rise(stamp),
        // An intersect leaves only its inside, and a volume may be hollow there.
        (OPERATION_INTERSECT, SHAPE_VOLUME) => 0.0,
        (OPERATION_INTERSECT, _) => -distance(stamp, stamp.turn * -stamp.centre, None),
        _ => return core,
    };
    // A smooth blend moves the hard result by at most a quarter of its radius.
    core.min(low) - stamp.smooth * 0.25
}

/// How far the shape reaches along its own up.
fn rise(stamp: &Placed) -> f64 {
    let s = stamp.size;
    match stamp.shape {
        SHAPE_BOX | SHAPE_FIELD | SHAPE_TORUS | SHAPE_CONE => s.y,
        SHAPE_CAPSULE => s.x + s.y,
        _ => s.x,
    }
}
