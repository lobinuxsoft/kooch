//! The heap read back and checked on the CPU, for the stress test: an audit in a shader would cost
//! every frame of the engine what only a test needs (#2114).

use std::time::Duration;

use super::Runtime;
use super::layout::{MESH_BYTES, NONE};
use super::payload::{MV_SLOT, units};

// Heap words: `id_bump` follows `heads` and `bump`, the stacks' counts follow it.
const ID_BUMP: usize = 512 + 4;
const TOPS: usize = ID_BUMP + 1;
const MESH_WORDS: usize = MESH_BYTES as usize / 4;
const MESHLET_WORDS: usize = 28;

/// Units two meshes hold, free units a mesh holds, units past the pool, then the same for slots.
pub(crate) type Audit = [u32; 6];

fn read(device: &wgpu::Device, queue: &wgpu::Queue, buffer: &wgpu::Buffer) -> Vec<u32> {
    let staging = device.create_buffer(&wgpu::BufferDescriptor {
        label: Some("kooch_terrain::audit"),
        size: buffer.size(),
        usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
        mapped_at_creation: false,
    });
    let mut encoder = device.create_command_encoder(&Default::default());
    encoder.copy_buffer_to_buffer(buffer, 0, &staging, 0, buffer.size());
    queue.submit([encoder.finish()]);
    staging
        .slice(..)
        .map_async(wgpu::MapMode::Read, |r| r.expect("the audit maps"));
    device
        .poll(wgpu::PollType::Wait {
            submission_index: None,
            timeout: Some(Duration::from_secs(30)),
        })
        .expect("the audit's copy lands");
    bytemuck::cast_slice(&staging.slice(..).get_mapped_range().expect("mapped")).to_vec()
}

/// Marks each of `held` and `free` in `units`; `[twice, free_held, out]` as `Audit` counts them.
fn tally(units: usize, held: impl Iterator<Item = u32>, free: &[u32]) -> [u32; 3] {
    let mut seen = vec![0u8; units];
    let mut found = [0; 3];
    for u in held {
        match seen.get_mut(u as usize) {
            Some(s) if *s != 0 => found[0] += 1,
            Some(s) => *s = 1,
            None => found[2] += 1,
        }
    }
    for &u in free {
        match seen.get_mut(u as usize) {
            Some(1) => found[1] += 1,
            Some(2) => found[0] += 1,
            Some(s) => *s = 2,
            None => found[2] += 1,
        }
    }
    found
}

impl Runtime {
    /// Waits for the GPU, then checks every page and slot is held once or free once.
    pub(crate) fn audit(&self, device: &wgpu::Device, queue: &wgpu::Queue) -> Audit {
        let heap = read(device, queue, &self.buffers.heap);
        let meshes = read(device, queue, &self.buffers.meshes);
        let descriptors = read(device, queue, &self.payload.buffers.meshlets);
        let [pages, slots] = self.payload.free.each_ref().map(|b| read(device, queue, b));
        let ids = heap[ID_BUMP] as usize;
        let held: Vec<&[u32; MESH_WORDS]> = meshes
            .as_chunks::<MESH_WORDS>()
            .0
            .iter()
            .take(ids)
            .filter(|m| m[2] != NONE)
            .collect();
        let held_pages = held
            .iter()
            .flat_map(|m| m[8..].iter().take(m[0] as usize).copied());
        let held_slots = held.iter().flat_map(|m| {
            (m[3]..m[3].saturating_add(m[1])).map(|d| {
                let word = descriptors.get(d as usize * MESHLET_WORDS).copied();
                word.map_or(u32::MAX, |w| w / MV_SLOT)
            })
        });
        let [page_units, slot_units] = units(self.payload.sizes).map(|u| u as usize);
        let free =
            |stack: &[u32], k: usize| stack[..(heap[TOPS + k] as usize).min(stack.len())].to_vec();
        let [a, b, c] = tally(page_units, held_pages, &free(&pages, 0));
        let [d, e, f] = tally(slot_units, held_slots, &free(&slots, 1));
        [a, b, c, d, e, f]
    }
}
