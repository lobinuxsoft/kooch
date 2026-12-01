//! Which blocks can hold surface (#2073). Each counted block answers, from its own tile on the GPU,
//! for itself and its descendants three levels down (#2076), as GDVoxelTerrain's `has_surface`
//! does for a node's children: the selection descends three levels per count, never on a CPU bound.

use rustc_hash::{FxHashMap, FxHashSet};

use crate::{BlockKey, BlockPool, CountedBlock, Part, Surface};

/// What a counted block answered.
#[derive(Clone, Copy)]
pub(super) struct Known {
    /// Its planet's revision when answered.
    pub revision: u32,
    /// The last frame the selection read it.
    pub seen: u32,
    pub surface: Surface,
    /// A stamp edit reached it: answered again by the next count that covers it.
    pub stale: bool,
}

/// How many levels below itself a count answers.
const DEPTH: u8 = 3;

/// What the selection asks of `key`, from the nearest counted block holding it, an up-to-date
/// one first; below `deep`, only its own count or its parent's. An unknown block waits for a count
/// above it, so the levels split as counts prove them instead of flooding the pool; a root has
/// nothing above and answers itself once drawn. An outdated `false` waits too: the block above is
/// drawn again and answers it, which is how an edit raises ground where there was none. Taking an
/// unknown block as surface flooded a stamp's box with empty blocks past what `known` holds.
pub(super) fn answer(
    known: &mut FxHashMap<BlockKey, Known>,
    pool: &BlockPool,
    key: BlockKey,
    revision: Option<u32>,
    (root, deep): (u8, u8),
    frame: u32,
) -> Option<bool> {
    let (mut at, mut index) = (key, 0);
    let mut outdated = None;
    let reach = if key.level >= deep { DEPTH } else { 1 };
    for depth in 0..=reach {
        if let Some(entry) = known.get_mut(&at) {
            entry.seen = frame;
            let surface = match depth {
                0 => Some(entry.surface.whole()),
                _ => entry.surface.below(depth, index),
            };
            if let Some(surface) = surface {
                if Some(entry.revision) == revision && !entry.stale {
                    return Some(surface);
                }
                outdated.get_or_insert(surface);
            }
        }
        if at.level >= root {
            break;
        }
        index |= octant_of(at) << (3 * u32::from(depth));
        at = at.parent();
    }
    match outdated {
        Some(surface) => (surface || pool.slot(key).is_some()).then_some(surface),
        None => (key.level == root).then_some(true),
    }
}

/// Which child of its parent `key` is, as [`BlockKey::child`] numbers them.
fn octant_of(key: BlockKey) -> u32 {
    let o = key.cell.rem_euclid(glam::IVec3::splat(2)).as_uvec3();
    o.x | o.y << 1 | o.z << 2
}

/// Takes in what the counts just read answered; whether any answer changed.
pub(super) fn learn(
    known: &mut FxHashMap<BlockKey, Known>,
    meshed: &[CountedBlock],
    frame: u32,
) -> bool {
    let mut changed = false;
    for block in meshed.iter().filter(|b| b.part == Part::Interior) {
        let new = Known {
            revision: block.revision,
            seen: frame,
            surface: block.surface,
            stale: false,
        };
        let old = known.insert(block.key, new);
        changed |=
            old.is_none_or(|o| o.surface != new.surface || o.stale || o.revision != new.revision);
    }
    changed
}

/// Counts kept before the longest unmet are dropped, ~4 MB: an answer only changes with the data,
/// so returning to a place must not count it again (#2061). A floor: the pool's own need scales it.
pub(super) const KNOWN_CAP: usize = 1 << 15;

/// Counts per pool slot: its own, with room for the split blocks' and those that just left.
const PER_SLOT: usize = 4;

/// Past the cap, drops the least recently met counts down to three quarters of it. What the next
/// choice reads stays whatever its age: a resident or split block's and its children's; the split
/// set holds every resident block's ancestors. Dropping a split block's children's collapsed the
/// tree to its roots every ~15 s (#2076).
pub(super) fn trim(
    known: &mut FxHashMap<BlockKey, Known>,
    pool: &BlockPool,
    split: &FxHashSet<BlockKey>,
    frame: u32,
) {
    let cap = KNOWN_CAP.max(pool.capacity() as usize * PER_SLOT);
    if known.len() <= cap {
        return;
    }
    let read = |key: BlockKey| pool.slot(key).is_some() || split.contains(&key);
    let mut old: Vec<(u32, BlockKey)> = known
        .iter()
        .filter(|(key, _)| !read(**key) && !read(key.parent()))
        .map(|(key, k)| (frame.wrapping_sub(k.seen), *key))
        .collect();
    let drop = (known.len() - cap * 3 / 4).min(old.len());
    if drop == 0 {
        return;
    }
    // By rank, not by age: with ties at the cut, `age < cut` dropped every answer met this frame.
    let keep = old.len() - drop;
    old.select_nth_unstable_by_key(keep, |&(age, _)| age);
    for (_, key) in old.get(keep..).unwrap_or_default() {
        known.remove(key);
    }
}
