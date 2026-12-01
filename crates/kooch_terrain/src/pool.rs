//! The shared block pool: slots as parallel arrays, handed out by a free-list.

use rustc_hash::FxHashMap;

use glam::IVec3;

use super::BlockKey;
use super::atlas::LAYER;

/// Which slots changed in one [`BlockPool::apply`]: `added` need generating, `removed` are free.
#[derive(Clone, Debug, Default)]
pub struct Residency {
    pub added: Vec<u32>,
    pub removed: Vec<u32>,
    /// The blocks `removed` held: their neighbours' seams read them.
    pub gone: Vec<BlockKey>,
}

impl Residency {
    /// No block came or went this frame.
    pub fn clear(&mut self) {
        self.added.clear();
        self.removed.clear();
        self.gone.clear();
    }
}

/// Block slots shared by every planet, grown a layer of atlas tiles at a time up to `ceiling`. The key → slot map is CPU-side
/// streaming bookkeeping; the GPU only ever sees slot indices.
pub struct BlockPool {
    planet: Vec<u32>,
    level: Vec<u8>,
    cell: Vec<IVec3>,
    /// The `apply` call that last wanted each slot.
    stamp: Vec<u32>,
    frame: u32,
    free: Vec<u32>,
    slots: FxHashMap<BlockKey, u32>,
    ceiling: u32,
}

impl BlockPool {
    pub fn new(capacity: u32) -> Self {
        let len = capacity as usize;
        Self {
            planet: vec![0; len],
            level: vec![0; len],
            cell: vec![IVec3::ZERO; len],
            stamp: vec![0; len],
            frame: 0,
            free: (0..capacity).rev().collect(),
            slots: FxHashMap::with_capacity_and_hasher(len, Default::default()),
            ceiling: capacity,
        }
    }

    /// The most slots the pool may grow to: what the device's atlas can hold.
    pub fn set_ceiling(&mut self, ceiling: u32) {
        self.ceiling = ceiling.max(self.capacity());
    }

    pub fn ceiling(&self) -> u32 {
        self.ceiling
    }

    /// Room for `needed` slots, in whole atlas layers, up to the ceiling.
    fn grow(&mut self, needed: usize) {
        let old = self.capacity();
        let target = (needed as u64)
            .next_multiple_of(u64::from(LAYER))
            .min(u64::from(self.ceiling)) as u32;
        if target <= old {
            return;
        }
        let len = target as usize;
        self.planet.resize(len, 0);
        self.level.resize(len, 0);
        self.cell.resize(len, IVec3::ZERO);
        self.stamp.resize(len, 0);
        // Popped from the back, so the lowest new slot goes first.
        self.free.splice(0..0, (old..target).rev());
    }

    pub fn capacity(&self) -> u32 {
        self.stamp.len() as u32
    }

    pub fn resident(&self) -> u32 {
        self.slots.len() as u32
    }

    pub fn slot(&self, key: BlockKey) -> Option<u32> {
        self.slots.get(&key).copied()
    }

    /// Every resident block, in no order.
    pub fn keys(&self) -> impl Iterator<Item = BlockKey> + '_ {
        self.slots.keys().copied()
    }

    /// The slots `planet` holds, in no order.
    pub fn slots_of(&self, planet: u32) -> impl Iterator<Item = u32> + '_ {
        self.slots
            .iter()
            .filter(move |(key, _)| key.planet == planet)
            .map(|(_, slot)| *slot)
    }

    /// The block a resident slot holds.
    pub fn key(&self, slot: u32) -> Option<BlockKey> {
        let i = slot as usize;
        let key = BlockKey {
            planet: *self.planet.get(i)?,
            level: *self.level.get(i)?,
            cell: *self.cell.get(i)?,
        };
        (self.slots.get(&key) == Some(&slot)).then_some(key)
    }

    /// Makes `wanted` resident and frees every other slot. Frees before it allocates, so a full
    /// pool can swap its blocks; grows when `wanted` needs more, and leaves out a key past the
    /// ceiling.
    pub fn apply(&mut self, wanted: &[BlockKey], out: &mut Residency) {
        out.clear();
        self.frame = self.frame.wrapping_add(1);
        let frame = self.frame;
        for key in wanted {
            if let Some(&slot) = self.slots.get(key) {
                self.stamp[slot as usize] = frame;
            }
        }
        let (stamp, free) = (&self.stamp, &mut self.free);
        self.slots.retain(|key, slot| {
            let keep = stamp[*slot as usize] == frame;
            if !keep {
                free.push(*slot);
                out.removed.push(*slot);
                out.gone.push(*key);
            }
            keep
        });
        let missing = wanted
            .iter()
            .filter(|key| !self.slots.contains_key(key))
            .count();
        self.grow(self.slots.len() + missing);
        for &key in wanted {
            if self.slots.contains_key(&key) {
                continue;
            }
            let Some(slot) = self.free.pop() else {
                break;
            };
            let i = slot as usize;
            self.planet[i] = key.planet;
            self.level[i] = key.level;
            self.cell[i] = key.cell;
            self.stamp[i] = frame;
            self.slots.insert(key, slot);
            out.added.push(slot);
        }
    }
}
