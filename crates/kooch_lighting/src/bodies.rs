//! The planets' solid cores, for the sun's analytic occlusion: band 2 of ADR 0004 (#2027). What no
//! shadow page can hold: the night side, the exact terminator, an eclipse.

use glam::{DVec3, I64Vec3, Quat, Vec3};
use kooch_ecs::hierarchy::CELL;

/// Bodies the shading tests, at most: each costs every lit pixel one sphere test.
pub const MAX_BODIES: usize = 16;

/// Every body's core this frame, filled by whoever owns the bodies (`kooch_terrain`). A centre is
/// kept as its grid cell and a position in it, so a rebase never moves it.
#[derive(Default)]
pub struct Bodies {
    cells: Vec<I64Vec3>,
    centres: Vec<DVec3>,
    radii: Vec<f64>,
    ids: Vec<u64>,
    turns: Vec<Quat>,
}

/// A body as a space of its own: what stands on it keeps its place in it while it turns and moves.
#[derive(Clone, Copy, Debug)]
pub struct BodySpace {
    /// Which body, the same every frame.
    pub id: u64,
    /// xyz the centre from the origin's cell, w the core's radius.
    pub sphere: [f32; 4],
    /// Its rotation, a quaternion.
    pub turn: [f32; 4],
    /// The eye in it: an `f32` that far from the centre steps by half a metre on an Earth.
    pub eye: DVec3,
}

impl Bodies {
    pub fn clear(&mut self) {
        self.cells.clear();
        self.centres.clear();
        self.radii.clear();
        self.ids.clear();
        self.turns.clear();
    }

    /// A sphere the ground never dips below, so it never shades twice what the pages already do.
    /// `id` names the body from frame to frame, `turn` is its rotation.
    pub fn push(&mut self, id: u64, cell: I64Vec3, centre: DVec3, turn: Quat, radius: f64) {
        self.cells.push(cell);
        self.centres.push(centre);
        self.radii.push(radius);
        self.ids.push(id);
        self.turns.push(turn);
    }

    /// The body whose ground is nearest `eye`, as [`Self::packed`] gives it: the ambient's up.
    pub fn nearest(&self, origin: I64Vec3, eye: Vec3) -> Option<[f32; 4]> {
        self.spheres(origin, eye)
            .min_by(|a, b| a.0.total_cmp(&b.0))
            .map(|(_, sphere)| sphere)
    }

    /// Every body as a space, the one whose ground is nearest `eye` first.
    pub fn spaces(&self, origin: I64Vec3, eye: Vec3) -> Vec<BodySpace> {
        let mut near: Vec<(f64, BodySpace)> = self
            .spheres(origin, eye)
            .zip(self.ids.iter().zip(&self.turns))
            .zip(self.cells.iter().zip(&self.centres))
            .map(|(((gap, sphere), (&id, turn)), (&cell, &centre))| {
                let away = (origin - cell).as_dvec3() * CELL + eye.as_dvec3() - centre;
                let space = BodySpace {
                    id,
                    sphere,
                    turn: turn.to_array(),
                    eye: turn.as_dquat().normalize().inverse() * away,
                };
                (gap, space)
            })
            .collect();
        near.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
        near.into_iter().map(|(_, space)| space).collect()
    }

    /// Each body as the gap from `eye` to its ground, and its sphere from the origin's cell.
    fn spheres(&self, origin: I64Vec3, eye: Vec3) -> impl Iterator<Item = (f64, [f32; 4])> + '_ {
        self.cells.iter().zip(&self.centres).zip(&self.radii).map(
            move |((&cell, &centre), &radius)| {
                // In integers first, so it stays exact however far both are from zero.
                let at = (cell - origin).as_dvec3() * CELL + centre;
                let gap = (at - eye.as_dvec3()).length() - radius;
                (gap, [at.x as f32, at.y as f32, at.z as f32, radius as f32])
            },
        )
    }

    /// Up to [`MAX_BODIES`] as the shading reads them: xyz the centre from the origin's cell, w the
    /// radius. Past the cap, the ones whose ground is nearest `eye`.
    pub(crate) fn packed(&self, origin: I64Vec3, eye: Vec3) -> ([[f32; 4]; MAX_BODIES], u32) {
        let mut near: Vec<(f64, [f32; 4])> = self.spheres(origin, eye).collect();
        if near.len() > MAX_BODIES {
            kooch_core::warn_once!(
                bodies = near.len(),
                kept = MAX_BODIES,
                "more bodies than the shading tests; the farthest cast no analytic shadow"
            );
            near.select_nth_unstable_by(MAX_BODIES - 1, |a, b| a.0.total_cmp(&b.0));
            near.truncate(MAX_BODIES);
        }
        let mut out = [[0.0; 4]; MAX_BODIES];
        for (slot, (_, sphere)) in out.iter_mut().zip(&near) {
            *slot = *sphere;
        }
        (out, near.len() as u32)
    }
}
