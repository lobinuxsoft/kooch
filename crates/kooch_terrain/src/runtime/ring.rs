//! The stats, read back a few frames late through a ring of three staging buffers (#2076): never
//! waited on, so the CPU only learns what to grow and whether to keep recording.

use std::sync::Arc;
use std::sync::atomic::{AtomicU8, Ordering};

use super::layout::RuntimeStats;

const FREE: u8 = 0;
const MAPPING: u8 = 1;
const MAPPED: u8 = 2;

struct Slot {
    staging: wgpu::Buffer,
    state: Arc<AtomicU8>,
}

pub(crate) struct Ring {
    slots: [Slot; 3],
    /// The newest stats read.
    pub last: Option<RuntimeStats>,
}

const BYTES: u64 = size_of::<RuntimeStats>() as u64;

impl Ring {
    pub fn new(device: &wgpu::Device) -> Self {
        let slot = || Slot {
            staging: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("kooch_terrain::runtime::stats"),
                size: BYTES,
                usage: wgpu::BufferUsages::COPY_DST | wgpu::BufferUsages::MAP_READ,
                mapped_at_creation: false,
            }),
            state: Arc::new(AtomicU8::new(FREE)),
        };
        Self {
            slots: [slot(), slot(), slot()],
            last: None,
        }
    }

    /// Takes whatever finished mapping, newest frame last.
    pub fn collect(&mut self) {
        let mut ready: Vec<RuntimeStats> = Vec::new();
        for slot in &self.slots {
            if slot.state.load(Ordering::Acquire) != MAPPED {
                continue;
            }
            if let Ok(view) = slot.staging.slice(..).get_mapped_range() {
                ready.push(bytemuck::pod_read_unaligned(&view[..BYTES as usize]));
            }
            slot.staging.unmap();
            slot.state.store(FREE, Ordering::Release);
        }
        if let Some(newest) = ready.into_iter().max_by_key(|s| s.frame) {
            self.last = Some(newest);
        }
    }

    /// Copies frame `frame`'s stats out, if its staging buffer is free.
    pub fn copy(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        stats: &wgpu::Buffer,
        frame: u32,
    ) -> Option<usize> {
        let k = frame as usize % 3;
        if self.slots[k].state.load(Ordering::Acquire) != FREE {
            return None;
        }
        encoder.copy_buffer_to_buffer(stats, k as u64 * BYTES, &self.slots[k].staging, 0, BYTES);
        Some(k)
    }

    /// After the submit that copied into slot `k`.
    pub fn map(&self, k: usize) {
        let slot = &self.slots[k];
        slot.state.store(MAPPING, Ordering::Release);
        let state = Arc::clone(&slot.state);
        slot.staging
            .slice(..)
            .map_async(wgpu::MapMode::Read, move |result| {
                state.store(
                    if result.is_ok() { MAPPED } else { FREE },
                    Ordering::Release,
                );
            });
    }
}
