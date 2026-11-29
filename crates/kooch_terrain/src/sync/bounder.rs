//! Bounding blocks off the main thread (#2061): the selection asks, a rayon task answers, and the
//! answers reach `known` a frame or more later. A bound costs ~400 µs, so inline the selection
//! never finished near a stamp and guessed the rest, drawing levels it then took back.

use std::collections::{HashMap, HashSet};
use std::sync::{Arc, Mutex, PoisonError};

use glam::DVec3;
use rayon::prelude::*;

use super::twin::crosses;
use super::{Known, PlanetTerrain};
use crate::eval::Generator;
use crate::stamp::Stack;
use crate::{BlockKey, Shape};

/// Whether a block can hold surface, and the revisions it was bounded at.
pub(super) struct Answer {
    pub key: BlockKey,
    pub revision: u32,
    /// Its planet's stack revision: an edit after the ask makes the answer stale.
    pub stack: u32,
    pub surface: bool,
}

/// What the generators, stacks and shapes were when a batch was sent.
pub(super) struct Twins<'a> {
    pub generators: &'a [Option<Arc<Generator>>],
    pub stacks: &'a [Arc<Stack>],
    pub shapes: &'a [Shape],
    pub revisions: &'a [u32],
}

#[derive(Default)]
pub(super) struct Bounder {
    asked: Vec<(BlockKey, DVec3, DVec3)>,
    /// Asked and not answered yet, so a block is bounded once however many passes meet it.
    flying: HashSet<BlockKey>,
    answers: Arc<Mutex<Vec<Answer>>>,
}

impl Bounder {
    pub fn ask(&mut self, key: BlockKey, min: DVec3, max: DVec3) {
        if self.flying.insert(key) {
            self.asked.push((key, min, max));
        }
    }

    /// Bounds everything asked since the last call on the rayon pool.
    pub fn send(&mut self, twins: &Twins<'_>) {
        if self.asked.is_empty() {
            return;
        }
        let jobs = std::mem::take(&mut self.asked);
        let generators = twins.generators.to_vec();
        let stacks = twins.stacks.to_vec();
        let shapes = twins.shapes.to_vec();
        let revisions = twins.revisions.to_vec();
        let answers = Arc::clone(&self.answers);
        rayon::spawn(move || {
            let found: Vec<Answer> = jobs
                .par_iter()
                .map(|&(key, min, max)| {
                    let planet = key.planet as usize;
                    let surface = crosses((&generators, &stacks), &shapes, key, min, max);
                    Answer {
                        key,
                        revision: revisions.get(planet).copied().unwrap_or(0),
                        stack: stacks.get(planet).map_or(0, |stack| stack.revision),
                        surface,
                    }
                })
                .collect();
            let mut held = answers.lock().unwrap_or_else(PoisonError::into_inner);
            held.extend(found);
        });
    }

    /// The answers in since the last call; each block answered may be asked again.
    pub fn take(&mut self) -> Vec<Answer> {
        let got = std::mem::take(&mut *self.answers.lock().unwrap_or_else(PoisonError::into_inner));
        for answer in &got {
            self.flying.remove(&answer.key);
        }
        got
    }
}

/// Takes in the bounds answered since last frame; any new one changes what the selection keeps.
pub(super) fn learn(state: &mut PlanetTerrain, revisions: &[u32]) {
    let frame = state.frame;
    for answer in state.bounder.take() {
        let planet = answer.key.planet as usize;
        let stack = state.stacks.get(planet).map_or(0, |stack| stack.revision);
        // A new answer changes the choice; a stale one is asked again by the next pass.
        state.rerun.force();
        if revisions.get(planet) != Some(&answer.revision) || stack != answer.stack {
            continue;
        }
        let known = Known {
            revision: answer.revision,
            seen: frame,
            surface: answer.surface,
            stale: false,
        };
        state.known.insert(answer.key, known);
    }
}

/// Answers kept before the longest unmet are dropped, ~6 MB: an answer only changes with the data,
/// so returning to a place must not bound it again (#2061).
pub(super) const KNOWN_CAP: usize = 1 << 17;

/// Past [`KNOWN_CAP`], drops the least recently met quarter.
pub(super) fn trim(known: &mut HashMap<BlockKey, Known>, frame: u32) {
    if known.len() <= KNOWN_CAP {
        return;
    }
    let mut ages: Vec<u32> = known.values().map(|k| frame.wrapping_sub(k.seen)).collect();
    let (_, &mut cut, _) = ages.select_nth_unstable(KNOWN_CAP * 3 / 4);
    known.retain(|_, k| frame.wrapping_sub(k.seen) < cut);
}
