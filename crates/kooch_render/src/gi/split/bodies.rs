//! Which index each body's space has in the probes' keys, steady while the body stays near.

use glam::Vec3;
use kooch_lighting::BodySpace;

use super::bindings::SplitBody;

/// Indices a key can hold.
pub(super) const SLOTS: usize = 16;
/// The world's two, swapped on a rebase so no probe of the old origin is found again.
const WORLDS: usize = 2;
/// Cores a body's space reaches from its centre: buildings and caves ride it, its moon does not.
const REACH: f32 = 2.0;
/// Finest cells between the places a body's space may count from: near enough to the eye that an
/// `f32` tells its cells apart on a planet of any size, and a multiple of every key's wrap out to
/// level 11, so a probe keeps its key when the place changes.
const ANCHOR: f64 = (1u32 << 18) as f64;

/// The bodies' indices, and when each was last held.
#[derive(Default)]
pub(super) struct BodySlots {
    held: [Option<u64>; SLOTS],
    left: [u32; SLOTS],
    world: usize,
}

impl BodySlots {
    /// The origin moved: the world's cells name other places, the bodies' do not.
    pub(super) fn rebase(&mut self) {
        self.world = 1 - self.world;
    }

    pub(super) fn world(&self) -> u32 {
        self.world as u32
    }

    /// One past the last index a body holds.
    pub(super) fn end(&self) -> u32 {
        self.held
            .iter()
            .rposition(Option::is_some)
            .map_or(0, |i| i as u32 + 1)
    }

    /// This frame's table for the shader. `near` is sorted by its ground's distance to the eye;
    /// past the cap the far ones light in the world's space.
    pub(super) fn fit(
        &mut self,
        near: &[BodySpace],
        eye: Vec3,
        spacing: f32,
        tick: u32,
    ) -> [SplitBody; SLOTS] {
        let anchor = f64::from(spacing) * ANCHOR;
        let near = near.get(..SLOTS - WORLDS).unwrap_or(near);
        for i in WORLDS..SLOTS {
            if self.held[i].is_some_and(|id| !near.iter().any(|b| b.id == id)) {
                self.held[i] = None;
                self.left[i] = tick;
            }
        }
        let mut out = [SplitBody::world(eye); SLOTS];
        for body in near {
            let held = (WORLDS..SLOTS).find(|&i| self.held[i] == Some(body.id));
            // The index empty longest: a newly emptied one may still name live probes.
            let free = (WORLDS..SLOTS)
                .filter(|&i| self.held[i].is_none())
                .min_by_key(|&i| self.left[i]);
            let Some(i) = held.or(free) else {
                continue;
            };
            self.held[i] = Some(body.id);
            let [x, y, z, radius] = body.sphere;
            out[i] = SplitBody {
                centre: [x, y, z, radius * REACH],
                turn: body.turn,
                eye: (body.eye - (body.eye / anchor).round() * anchor)
                    .as_vec3()
                    .extend(0.0)
                    .to_array(),
            };
        }
        out
    }
}
