//! Giving memory back (#2078): a long stretch at low use arms smaller limits for the atlas and
//! the region. The GPU filters its free lists once, gives up the slots past the limit
//! and meshes again what lies past it; once a sweep finds nothing left, both shrink.

use std::time::{Duration, Instant};

use super::layout::RuntimeStats;
use crate::atlas::LAYER;

/// How long the use stays low before the memory goes back.
const AFTER: Duration = Duration::from_secs(10);

/// What a trim shrinks to: atlas slots, and the region's payload arrays as `GpuMeshSizes` counts.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(super) struct Limits {
    pub slots: u32,
    pub sizes: [u32; 4],
}

#[derive(Default)]
pub(super) struct Trim {
    low_since: Option<Instant>,
    /// Bumped for each trim, so the GPU's filters run once for it.
    id: u32,
    armed: Option<Limits>,
}

impl Trim {
    pub fn armed(&self) -> Option<Limits> {
        self.armed
    }

    pub fn id(&self) -> u32 {
        self.id
    }

    /// The limits to shrink to now: the GPU ran this trim's filters and its sweep found nothing
    /// past them. Otherwise arms one after a long enough stretch of low use.
    pub fn watch(&mut self, s: &RuntimeStats, now: Limits, least: Limits) -> Option<Limits> {
        if let Some(armed) = self.armed {
            if s.trimmed != self.id || s.above > 0 {
                return None;
            }
            self.armed = None;
            return Some(armed);
        }
        let resident = s.slots.saturating_sub(s.free_slots);
        // Live triangles are counted in words, the region in bytes.
        let live = [s.live[0], s.live[1], s.live[2].saturating_mul(4), s.live[3]];
        // The atlas grows by layers, the region's arrays by doubling: each shrinks the same way.
        let slots = match u64::from(resident) * 4 < u64::from(now.slots) {
            true => resident
                .saturating_mul(2)
                .next_multiple_of(LAYER)
                .clamp(least.slots, now.slots),
            false => now.slots,
        };
        let want = Limits {
            slots,
            sizes: std::array::from_fn(|a| halved(now.sizes[a], live[a], least.sizes[a])),
        };
        if want.slots >= now.slots && want.sizes == now.sizes {
            self.low_since = None;
            return None;
        }
        let since = *self.low_since.get_or_insert_with(Instant::now);
        if since.elapsed() >= AFTER {
            self.low_since = None;
            self.id = self.id.wrapping_add(1);
            self.armed = Some(want);
        }
        None
    }
}

/// Under an eighth used, `room` halves while what is used would still fill at most a quarter of
/// it: the meshes past the limit move into the free space under it, which fragments, so it keeps
/// three quarters free, and the growth rules do not undo it at once.
fn halved(room: u32, used: u32, least: u32) -> u32 {
    let used = u64::from(used);
    if used * 8 >= u64::from(room) {
        return room;
    }
    let mut room = room;
    while room / 2 >= least && used * 8 <= u64::from(room) {
        room /= 2;
    }
    room
}

#[cfg(test)]
mod tests {
    use super::halved;

    /// A shrink lands between an eighth and a quarter used, never under the floor.
    #[test]
    fn a_shrink_keeps_headroom() {
        assert_eq!(halved(8192, 3000, 1024), 8192);
        assert_eq!(halved(8192, 1000, 1024), 4096);
        assert_eq!(halved(1 << 20, 10, 1 << 16), 1 << 16);
    }
}
