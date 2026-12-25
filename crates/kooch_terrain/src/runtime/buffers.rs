//! The runtime's buffers (#2076). Lists and stacks share one buffer each, cut by capacities into
//! segments; growing moves every segment to its new offset with a copy on the GPU, so a generation
//! in flight carries on.

use super::layout::{
    ARGS_SLOTS, CONTROL_BYTES, COUNT_WORDS, DRAW_BYTES, JOB_META_BYTES, MAX_PASSES, MESH_BYTES,
    NODE_BYTES, RuntimeStats, SLICE_STRIDE, SLICES, heap_init,
};

/// How many of each the buffers hold.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct Capacity {
    pub nodes: u32,
    /// Atlas tiles; every one can be drawn, so draws follow it.
    pub slots: u32,
    /// Mesh ids of the region.
    pub meshes: u32,
    pub planets: u32,
    /// Tiles one generation generates.
    pub gen_tiles: u32,
    /// Count jobs one generation holds.
    pub jobs: u32,
    pub moved: u32,
}

/// Units of tiles a generation queues, per count job (#2067). A job's own are at most 256, and few
/// take more than 12; one that finds no room is made again by the next generation.
const UNITS_JOB: u32 = 32;

impl Capacity {
    /// Units of tiles one generation holds.
    pub fn units(&self) -> u32 {
        self.jobs * UNITS_JOB
    }

    /// Where each list and stack starts, in words: (lists, stacks).
    pub fn offsets(&self) -> ([u32; 4], [u32; 4]) {
        let n = self.nodes;
        let lists = [0, n, 2 * n, 3 * n];
        let broods = n / 8;
        let stacks = [0, broods, broods + self.slots, broods + 2 * self.slots];
        (lists, stacks)
    }

    fn stack_words(&self) -> u32 {
        self.nodes / 8 + 3 * self.slots
    }
}

pub(crate) struct Buffers {
    pub capacity: Capacity,
    pub frame: wgpu::Buffer,
    pub control: wgpu::Buffer,
    pub args: wgpu::Buffer,
    pub slices: wgpu::Buffer,
    pub nodes: wgpu::Buffer,
    pub draws: wgpu::Buffer,
    pub lists: wgpu::Buffer,
    pub stacks: wgpu::Buffer,
    pub planets: wgpu::Buffer,
    pub levels: wgpu::Buffer,
    pub views: wgpu::Buffer,
    pub eyes: wgpu::Buffer,
    pub boxes: wgpu::Buffer,
    pub held: wgpu::Buffer,
    pub count_jobs: wgpu::Buffer,
    pub counts: wgpu::Buffer,
    pub job_meta: wgpu::Buffer,
    pub write_jobs: wgpu::Buffer,
    pub gen_jobs: wgpu::Buffer,
    /// Per count job, its block as the paint passes read it.
    pub paint_jobs: wgpu::Buffer,
    pub units: wgpu::Buffer,
    pub meshes: wgpu::Buffer,
    /// The free mesh ids, a stack counted in the heap (#2114).
    pub free_ids: wgpu::Buffer,
    pub heap: wgpu::Buffer,
    pub moved: wgpu::Buffer,
    pub stats: wgpu::Buffer,
    /// Slots per planet as a plan begins, cleared every frame.
    pub census: wgpu::Buffer,
    /// The write pass's drop count, which the runtime reads from each job instead.
    pub scratch: wgpu::Buffer,
    /// Bumped whenever a buffer is replaced, so the bind groups are made again.
    pub version: u64,
}

const STORAGE: wgpu::BufferUsages = wgpu::BufferUsages::STORAGE
    .union(wgpu::BufferUsages::COPY_DST)
    .union(wgpu::BufferUsages::COPY_SRC);

fn make(
    device: &wgpu::Device,
    label: &'static str,
    size: u64,
    usage: wgpu::BufferUsages,
) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(16).next_multiple_of(16),
        usage,
        mapped_at_creation: false,
    })
}

fn filled(
    device: &wgpu::Device,
    queue: &wgpu::Queue,
    label: &'static str,
    size: u64,
) -> wgpu::Buffer {
    let buffer = make(device, label, size, STORAGE);
    queue.write_buffer(&buffer, 0, &vec![0xff; buffer.size() as usize]);
    buffer
}

impl Buffers {
    pub fn new(device: &wgpu::Device, queue: &wgpu::Queue, capacity: Capacity) -> Self {
        let c = capacity;
        let jobs = u64::from(c.jobs);
        let heap = make(
            device,
            "kooch_terrain::runtime::heap",
            heap_init().len() as u64 * 4,
            STORAGE,
        );
        queue.write_buffer(&heap, 0, bytemuck::cast_slice(&heap_init()));
        let tables = |label, bytes: usize, count: u32| {
            make(device, label, bytes as u64 * u64::from(count), STORAGE)
        };
        Self {
            capacity,
            frame: make(
                device,
                "kooch_terrain::runtime::frame",
                size_of::<super::layout::Frame>() as u64,
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            ),
            control: make(
                device,
                "kooch_terrain::runtime::control",
                CONTROL_BYTES,
                STORAGE,
            ),
            args: make(
                device,
                "kooch_terrain::runtime::args",
                ARGS_SLOTS * 16,
                STORAGE.union(wgpu::BufferUsages::INDIRECT),
            ),
            slices: make(
                device,
                "kooch_terrain::runtime::slices",
                SLICES * SLICE_STRIDE,
                STORAGE,
            ),
            nodes: make(
                device,
                "kooch_terrain::runtime::nodes",
                u64::from(c.nodes) * NODE_BYTES,
                STORAGE,
            ),
            draws: filled(
                device,
                queue,
                "kooch_terrain::runtime::draws",
                u64::from(c.slots) * DRAW_BYTES,
            ),
            lists: make(
                device,
                "kooch_terrain::runtime::lists",
                u64::from(c.nodes) * 16,
                STORAGE,
            ),
            stacks: make(
                device,
                "kooch_terrain::runtime::stacks",
                u64::from(c.stack_words()) * 4,
                STORAGE,
            ),
            planets: tables(
                "kooch_terrain::runtime::planets",
                size_of::<super::layout::Planet>(),
                c.planets,
            ),
            levels: tables(
                "kooch_terrain::runtime::levels",
                size_of::<super::layout::Level>() * super::layout::LEVELS,
                c.planets,
            ),
            views: tables(
                "kooch_terrain::runtime::views",
                size_of::<super::layout::ViewCell>()
                    * super::layout::LEVELS
                    * super::layout::MAX_VIEWS,
                c.planets,
            ),
            eyes: tables(
                "kooch_terrain::runtime::eyes",
                size_of::<super::layout::Eye>() * super::layout::MAX_VIEWS,
                c.planets,
            ),
            boxes: make(device, "kooch_terrain::runtime::boxes", 256 * 32, STORAGE),
            held: filled(
                device,
                queue,
                "kooch_terrain::runtime::held",
                u64::from(c.planets) * 16,
            ),
            count_jobs: make(
                device,
                "kooch_terrain::runtime::count_jobs",
                jobs * size_of::<crate::mesh::CountJob>() as u64,
                STORAGE,
            ),
            counts: make(
                device,
                "kooch_terrain::runtime::counts",
                jobs * COUNT_WORDS * 4,
                STORAGE,
            ),
            job_meta: make(
                device,
                "kooch_terrain::runtime::job_meta",
                jobs * JOB_META_BYTES,
                STORAGE,
            ),
            write_jobs: make(
                device,
                "kooch_terrain::runtime::write_jobs",
                jobs * size_of::<crate::mesh::WriteJob>() as u64,
                STORAGE,
            ),
            gen_jobs: make(
                device,
                "kooch_terrain::runtime::gen_jobs",
                MAX_PASSES as u64
                    * u64::from(c.gen_tiles)
                    * size_of::<crate::generate::Job>() as u64,
                STORAGE,
            ),
            paint_jobs: make(
                device,
                "kooch_terrain::runtime::paint_jobs",
                jobs * size_of::<crate::generate::Job>() as u64,
                STORAGE,
            ),
            units: make(
                device,
                "kooch_terrain::runtime::units",
                u64::from(c.units()) * 4,
                STORAGE,
            ),
            meshes: make(
                device,
                "kooch_terrain::runtime::meshes",
                u64::from(c.meshes) * MESH_BYTES,
                STORAGE,
            ),
            free_ids: make(
                device,
                "kooch_terrain::runtime::free_ids",
                u64::from(c.meshes) * 4,
                STORAGE,
            ),
            heap,
            moved: make(
                device,
                "kooch_terrain::runtime::moved",
                u64::from(c.moved) * 16,
                STORAGE,
            ),
            stats: make(
                device,
                "kooch_terrain::runtime::stats",
                3 * size_of::<RuntimeStats>() as u64,
                STORAGE,
            ),
            census: make(
                device,
                "kooch_terrain::runtime::census",
                u64::from(c.planets) * 4,
                STORAGE,
            ),
            scratch: make(device, "kooch_terrain::runtime::scratch", 16, STORAGE),
            version: 0,
        }
    }

    /// Room for `want`; what it held moves with it. Recorded before the frame's passes.
    pub fn grow(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        encoder: &mut wgpu::CommandEncoder,
        want: Capacity,
    ) {
        let old = self.capacity;
        let want = Capacity {
            nodes: want.nodes.max(old.nodes),
            slots: want.slots.max(old.slots),
            meshes: want.meshes.max(old.meshes),
            planets: want.planets.max(old.planets),
            moved: want.moved.max(old.moved),
            ..old
        };
        if want == old {
            return;
        }
        let fresh = Self::new(device, queue, want);
        let copy = |encoder: &mut wgpu::CommandEncoder,
                    from: &wgpu::Buffer,
                    to: &wgpu::Buffer,
                    at: u64,
                    into: u64,
                    bytes: u64| {
            if bytes > 0 {
                encoder.copy_buffer_to_buffer(from, at, to, into, bytes);
            }
        };
        let whole = |encoder: &mut wgpu::CommandEncoder,
                     from: &wgpu::Buffer,
                     to: &wgpu::Buffer,
                     bytes: u64| {
            copy(
                encoder,
                from,
                to,
                0,
                0,
                bytes.min(from.size()).min(to.size()),
            );
        };
        whole(encoder, &self.control, &fresh.control, CONTROL_BYTES);
        whole(encoder, &self.args, &fresh.args, ARGS_SLOTS * 16);
        whole(encoder, &self.slices, &fresh.slices, SLICES * SLICE_STRIDE);
        whole(
            encoder,
            &self.nodes,
            &fresh.nodes,
            u64::from(old.nodes) * NODE_BYTES,
        );
        whole(
            encoder,
            &self.draws,
            &fresh.draws,
            u64::from(old.slots) * DRAW_BYTES,
        );
        whole(
            encoder,
            &self.held,
            &fresh.held,
            u64::from(old.planets) * 16,
        );
        whole(
            encoder,
            &self.meshes,
            &fresh.meshes,
            u64::from(old.meshes) * MESH_BYTES,
        );
        whole(
            encoder,
            &self.free_ids,
            &fresh.free_ids,
            u64::from(old.meshes) * 4,
        );
        whole(encoder, &self.heap, &fresh.heap, self.heap.size());
        // A generation in flight reads its jobs after the growth.
        let jobs = [
            &self.count_jobs,
            &self.counts,
            &self.job_meta,
            &self.write_jobs,
            &self.gen_jobs,
            &self.paint_jobs,
            &self.units,
        ];
        let into = [
            &fresh.count_jobs,
            &fresh.counts,
            &fresh.job_meta,
            &fresh.write_jobs,
            &fresh.gen_jobs,
            &fresh.paint_jobs,
            &fresh.units,
        ];
        for (from, to) in jobs.into_iter().zip(into) {
            whole(encoder, from, to, from.size());
        }
        let (old_lists, old_stacks) = old.offsets();
        let (new_lists, new_stacks) = want.offsets();
        for k in 0..4 {
            let at = u64::from(old_lists[k]) * 4;
            copy(
                encoder,
                &self.lists,
                &fresh.lists,
                at,
                u64::from(new_lists[k]) * 4,
                u64::from(old.nodes) * 4,
            );
        }
        let lengths = [old.nodes / 8, old.slots, old.slots, old.slots];
        for k in 0..4 {
            let at = u64::from(old_stacks[k]) * 4;
            let into = u64::from(new_stacks[k]) * 4;
            copy(
                encoder,
                &self.stacks,
                &fresh.stacks,
                at,
                into,
                u64::from(lengths[k]) * 4,
            );
        }
        let version = self.version + 1;
        *self = fresh;
        self.version = version;
    }
}
