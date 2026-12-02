//! Giving the atlas back (#2078): a long stretch under a quarter full arms a smaller limit, the GPU
//! drops every slot past it between generations and counts the trim, then the texture shrinks.

use std::time::{Duration, Instant};

use crate::DEFAULT_CAPACITY;
use crate::atlas::LAYER;

/// How long the atlas sits under a quarter full before it shrinks.
const AFTER: Duration = Duration::from_secs(10);

#[derive(Default)]
pub(super) struct Trim {
    low_since: Option<Instant>,
    /// The limit the GPU drops slots past, and its trim count when it was armed.
    armed: Option<(u32, u32)>,
}

impl Trim {
    /// The first slot no node may hold.
    pub fn limit(&self, capacity: u32) -> u32 {
        self.armed.map_or(capacity, |(limit, _)| limit)
    }

    pub fn armed(&self) -> bool {
        self.armed.is_some()
    }

    /// The capacity to shrink the atlas to now: once armed, the GPU has trimmed since.
    pub fn watch(&mut self, resident: u32, capacity: u32, trims: u32) -> Option<u32> {
        if let Some((limit, at)) = self.armed {
            if trims == at {
                return None;
            }
            self.armed = None;
            return Some(limit);
        }
        let low = capacity > DEFAULT_CAPACITY && u64::from(resident) * 4 < u64::from(capacity);
        if !low {
            self.low_since = None;
            return None;
        }
        let since = *self.low_since.get_or_insert_with(Instant::now);
        if since.elapsed() < AFTER {
            return None;
        }
        self.low_since = None;
        // Twice what is held, so the growth rule (over 7/8) does not undo it at once.
        let limit = resident
            .saturating_mul(2)
            .next_multiple_of(LAYER)
            .clamp(DEFAULT_CAPACITY, capacity);
        if limit < capacity {
            self.armed = Some((limit, trims));
        }
        None
    }
}
