//! Which blocks can hold surface (#2073). Each counted block answers for itself and its eight
//! children from its own tile, on the GPU, as GDVoxelTerrain's `has_surface` does from a node's
//! value: the selection never waits on a CPU bound, and splits one level per count.

use std::collections::{HashMap, HashSet};

use crate::{BlockKey, BlockPool, CountedBlock, Part};

/// Whether a block can hold surface, as its own count or its parent's answered.
#[derive(Clone, Copy)]
pub(super) struct Known {
    /// Its planet's revision when answered.
    pub revision: u32,
    /// The last frame the selection asked.
    pub seen: u32,
    pub surface: bool,
    /// A stamp edit reached it: answered again by the next count that covers it.
    pub stale: bool,
    /// Answered by its own samples, finer than its parent's: a parent's answer does not replace it.
    pub own: bool,
}

/// What the selection asks of `key`. An unknown block waits for its parent's count, so the levels
/// split one per count instead of flooding the pool with blocks nobody proved; a root has no
/// parent and answers itself once drawn. An outdated `false` waits too: its parent is drawn again
/// and answers it, which is how an edit raises ground where there was none. Taking an unknown block
/// as surface flooded a stamp's box with empty blocks past what `known` holds (#2076).
pub(super) fn answer(
    known: &mut HashMap<BlockKey, Known>,
    pool: &BlockPool,
    key: BlockKey,
    revision: Option<u32>,
    root: u8,
    frame: u32,
) -> Option<bool> {
    let Some(known) = known.get_mut(&key) else {
        return (key.level == root).then_some(true);
    };
    known.seen = frame;
    let fresh = Some(known.revision) == revision && !known.stale;
    match fresh || known.surface || pool.slot(key).is_some() {
        true => Some(known.surface),
        false => None,
    }
}

/// Takes in what the counts just read answered; whether any answer changed.
pub(super) fn learn(
    known: &mut HashMap<BlockKey, Known>,
    meshed: &[CountedBlock],
    frame: u32,
) -> bool {
    let mut changed = false;
    for block in meshed.iter().filter(|b| b.part == Part::Interior) {
        let mut put = |key: BlockKey, surface: bool, own: bool| {
            let new = Known {
                revision: block.revision,
                seen: frame,
                surface,
                stale: false,
                own,
            };
            let old = known.get(&key).copied();
            let finer = old.is_some_and(|o| o.own && o.revision == block.revision && !o.stale);
            if !own && finer {
                return;
            }
            known.insert(key, new);
            changed |=
                old.is_none_or(|o| o.surface != surface || o.stale || o.revision != block.revision);
        };
        put(block.key, block.surface & 0x100 != 0, true);
        if block.key.level > 0 {
            for i in 0..8 {
                put(block.key.child(i), block.surface & (1 << i) != 0, false);
            }
        }
    }
    changed
}

/// Answers kept before the longest unmet are dropped, ~6 MB: an answer only changes with the data,
/// so returning to a place must not count it again (#2061). A floor: the pool's own need scales it.
pub(super) const KNOWN_CAP: usize = 1 << 17;

/// Answers per pool slot: a block's own and its eight children's, with room for the split blocks'.
const PER_SLOT: usize = 16;

/// Past the cap, drops the least recently met answers down to three quarters of it. What the next
/// choice reads stays whatever its age: a resident or split block's answers and its children's.
/// Dropping a split block's children's collapsed the tree to its roots every ~15 s (#2076).
pub(super) fn trim(
    known: &mut HashMap<BlockKey, Known>,
    pool: &BlockPool,
    split: &HashSet<BlockKey>,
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
