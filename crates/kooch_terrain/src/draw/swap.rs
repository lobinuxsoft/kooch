//! When an old block leaves the screen and a new one takes its place. A block that left the pool
//! lingers until every block replacing it has its mesh, and a new block waits hidden while an old
//! one still overlaps it, so a level change never opens a hole or draws two levels at once.

use rustc_hash::FxHashSet;

use super::{Blocks, PARTS};
use crate::lod::root_level;
use crate::mesh::Part;
use crate::seam::touching;
use crate::{BlockKey, BlockPool, Planets};

impl Blocks {
    /// Retires the blocks whose replacements are in and shows the new ones nothing overlaps. Runs
    /// before this frame's meshes are drawn, so every block it shows has a propagated transform.
    /// `frontier` is the earliest epoch the terrain still counts: a change goes on screen with every
    /// other of its epoch, so a seam and the block it meets appear in the same frame (#1999).
    pub(crate) fn swap(&mut self, pool: &BlockPool, planets: &Planets, frontier: u64) {
        if self.settled {
            return;
        }
        let asked = self.asked.iter().flatten().map(|asked| asked.block.epoch);
        self.frontier = asked.fold(frontier, u64::min);
        let roots: Vec<u8> = planets.shape.iter().map(root_level).collect();
        let root = |key: BlockKey| roots.get(key.planet as usize).copied().unwrap_or(0);
        // Every block holding a resident one that has no mesh yet.
        let mut awaited = FxHashSet::default();
        for key in pool.keys().filter(|key| !self.built(*key)) {
            for up in key.ancestors(root(key)) {
                if !awaited.insert(up) {
                    break;
                }
            }
        }
        let mut gone = Vec::new();
        let mut lingering = FxHashSet::default();
        for (&key, &i) in &self.of_key {
            let s = i as usize;
            if pool.slot(key).is_some() {
                continue;
            }
            let merging = key
                .ancestors(root(key))
                .find(|up| pool.slot(*up).is_some())
                .is_some_and(|up| !self.built(up));
            // Only what is on screen lingers: a hidden block holds nothing up.
            let waited = self.shown[s] && (awaited.contains(&key) || merging);
            // No timeout: a block leaves only once its replacement is drawn, or the change opens a hole.
            if waited {
                lingering.insert(key);
            } else {
                gone.push(i);
            }
        }
        for i in gone {
            self.retire(i);
        }
        // Every block holding a lingering one: a new block over or under it waits for it to go.
        let mut over = FxHashSet::default();
        for &key in &lingering {
            for up in key.ancestors(root(key)) {
                if !over.insert(up) {
                    break;
                }
            }
        }
        let mut waiting = 0;
        let mut ready = Vec::new();
        // The seams meeting a new block that waits hidden: changed now, they would fit a block not
        // yet drawn and open a hole against the one still there (#1999).
        let mut meets = FxHashSet::default();
        for (&key, &i) in &self.of_key {
            // A new block waits for both its meshes: an interior shown without its seam is a hole.
            let s = i as usize;
            let staged = self.pending[s * PARTS..(s + 1) * PARTS].iter().any(|&p| p);
            if self.shown[s] || !staged || !self.ready(s) {
                continue;
            }
            let covered =
                over.contains(&key) || key.ancestors(root(key)).any(|up| lingering.contains(&up));
            match covered {
                true => {
                    waiting += 1;
                    let near = touching(pool, root(key), key).into_iter();
                    meets.extend(near.filter_map(|slot| pool.key(slot)));
                }
                false => ready.push(i),
            }
        }
        for i in ready {
            self.show(i);
        }
        // What changes on screen: a seam counted again for its neighbours', or one taken away.
        let mut held_back = 0;
        for d in 0..self.pending.len() {
            if !self.pending[d] || !self.shown[d / PARTS] {
                continue;
            }
            let meets_hidden = d % PARTS == Part::Seam as usize
                && self.key[d / PARTS].is_some_and(|key| meets.contains(&key));
            let due = self.due(d);
            match due && !meets_hidden {
                true => self.apply(d),
                false => held_back += 1,
            }
        }
        self.settled = awaited.is_empty() && lingering.is_empty() && waiting == 0 && held_back == 0;
    }

    /// Puts the staged meshes on screen and gives back the ones they replace.
    fn show(&mut self, i: u32) {
        let s = i as usize;
        for d in s * PARTS..(s + 1) * PARTS {
            if self.pending[d] {
                self.apply(d);
            }
        }
        self.shown[s] = true;
    }

    /// Mesh `d`'s waiting change, on screen: the staged mesh, or none.
    fn apply(&mut self, d: usize) {
        self.pending[d] = false;
        let staged = self.staged[d].take();
        if let Some(old) = std::mem::replace(&mut self.mesh[d], staged) {
            self.arena.free(old);
        }
    }

    /// Hides the index, gives its meshes back and frees it.
    fn retire(&mut self, i: u32) {
        let s = i as usize;
        self.drop_meshes(s);
        if let Some(key) = self.key[s].take() {
            self.of_key.remove(&key);
        }
        for d in s * PARTS..(s + 1) * PARTS {
            self.asked[d] = None;
            self.held[d] = false;
            self.triangles[d] = 0;
            self.meshlets[d] = 0;
        }
        self.free.push(i);
    }
}
