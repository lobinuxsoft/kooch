//! Async CPU mirror of a few GPU counters: the cull pipeline's per-stage survivors (#454.6) and the
//! surfel GI's ray requesters (#2173).
//!
//! A 3-slot ring of `MAP_READ` buffers mapped with `map_async` after the frame's submit, so the
//! CPU never stalls on `device.poll` for a few bytes; when every slot is in flight the frame skips
//! the copy and the last good value stays. Same state machine as
//! [`super::gpu_timers::MeshletGpuTimers`]:
//!
//! ```text
//!   Writable ── encode + submit + map_async ──► InFlight
//!       ▲                                          │
//!       │                                          │  callback fires
//!       │                                          ▼
//!       └───── drain_ready: read + unmap ◄──── Ready
//! ```

use std::sync::{Arc, Mutex, PoisonError};

const SLOT_COUNT: usize = 3;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum SlotState {
    Writable,
    InFlight,
    Ready,
}

struct CounterSlot {
    buffer: wgpu::Buffer,
    state: Arc<Mutex<SlotState>>,
}

fn state_of(slot: &CounterSlot) -> std::sync::MutexGuard<'_, SlotState> {
    slot.state.lock().unwrap_or_else(PoisonError::into_inner)
}

/// 4-element snapshot pulled out of the cull shader's `stage_counters[]` buffer.
pub type CullStageCounts = [u32; 4];

/// The cull's survivor counters.
pub type MeshletStageCounters = CounterRing<4>;

/// `N` u32 counters read back from the GPU a few frames late. See the module docs.
pub struct CounterRing<const N: usize> {
    slots: Vec<CounterSlot>,
    next_write_idx: usize,
    last_frame_counts: Option<[u32; N]>,
}

impl<const N: usize> CounterRing<N> {
    const BYTES: u64 = (N * 4) as u64;

    /// Allocates the ring of MAP_READ buffers: `3 × N × 4` bytes of GPU memory.
    pub fn new(device: &wgpu::Device, label: &str) -> Self {
        let slots = (0..SLOT_COUNT)
            .map(|i| CounterSlot {
                buffer: device.create_buffer(&wgpu::BufferDescriptor {
                    label: Some(&format!("{label}_readback_{i}")),
                    size: Self::BYTES,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                }),
                state: Arc::new(Mutex::new(SlotState::Writable)),
            })
            .collect();
        Self {
            slots,
            next_write_idx: 0,
            last_frame_counts: None,
        }
    }

    /// Most recent successfully-read counts, or `None` until the first slot completes.
    pub fn last_frame_counts(&self) -> Option<[u32; N]> {
        self.last_frame_counts
    }

    /// Reads every slot whose callback fired into [`Self::last_frame_counts`] and frees it.
    pub fn drain_ready(&mut self) {
        for slot in &self.slots {
            let mut state = state_of(slot);
            if *state != SlotState::Ready {
                continue;
            }
            if let Ok(view) = slot.buffer.slice(..).get_mapped_range() {
                let words: &[u32] = bytemuck::cast_slice(&view);
                let mut counts = [0u32; N];
                for (out, word) in counts.iter_mut().zip(words) {
                    *out = *word;
                }
                self.last_frame_counts = Some(counts);
            }
            slot.buffer.unmap();
            *state = SlotState::Writable;
        }
    }

    /// The next `Writable` slot, or `None` when every slot is in flight: skip this frame's copy.
    pub fn acquire_slot(&mut self) -> Option<usize> {
        for _ in 0..self.slots.len() {
            let idx = self.next_write_idx;
            self.next_write_idx = (self.next_write_idx + 1) % self.slots.len();
            if *state_of(&self.slots[idx]) == SlotState::Writable {
                return Some(idx);
            }
        }
        None
    }

    /// Copies `N` words of `source` from byte `offset` into the slot. Pair with
    /// [`Self::submit_readback`] AFTER `queue.submit`.
    pub fn write_copy(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        source: &wgpu::Buffer,
        offset: u64,
        slot_idx: usize,
    ) {
        if let Some(slot) = self.slots.get(slot_idx) {
            encoder.copy_buffer_to_buffer(source, offset, &slot.buffer, 0, Self::BYTES);
        }
    }

    /// Maps the slot; wgpu's driver thread fires the closure once the copy has landed.
    pub fn submit_readback(&self, slot_idx: usize) {
        let Some(slot) = self.slots.get(slot_idx) else {
            return;
        };
        *state_of(slot) = SlotState::InFlight;
        let state = slot.state.clone();
        slot.buffer
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                // A map error is device loss: the slot stays InFlight, acquires skip it, and the
                // last good counts keep being reported.
                if result.is_ok() {
                    *state.lock().unwrap_or_else(PoisonError::into_inner) = SlotState::Ready;
                }
            });
    }
}

#[cfg(test)]
mod tests;
