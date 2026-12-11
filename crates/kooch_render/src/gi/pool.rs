//! The surfel pool's buffers, one set per camera.

/// List entries per surfel: one near the camera spans several tiles.
const ITEMS_PER_SURFEL: u64 = 4;
/// The counters `gi_surfels.wgsl` keeps in `state`.
const STATE_WORDS: u64 = 8;

/// One camera's surfels, as parallel arrays indexed by slot, and its per-tile lists.
pub struct SurfelPool {
    pub(super) capacity: u32,
    pub(super) grid: (u32, u32),
    /// Whether the next frame starts from an empty pool.
    pub(super) fresh: bool,
    /// The scene epoch and floating origin the positions were written in.
    pub(super) world: Option<(u32, glam::DVec3)>,
    pub(super) uniform: wgpu::Buffer,
    pub(super) place: wgpu::Buffer,
    pub(super) normal: wgpu::Buffer,
    pub(super) life: wgpu::Buffer,
    pub(super) stack: wgpu::Buffer,
    pub(super) state: wgpu::Buffer,
    pub(super) tiles: wgpu::Buffer,
    pub(super) items: wgpu::Buffer,
}

fn storage(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(16),
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    })
}

/// Count, then first item, per tile, plus the total.
fn tiles_buffer(device: &wgpu::Device, grid: (u32, u32)) -> wgpu::Buffer {
    let tiles = u64::from(grid.0) * u64::from(grid.1);
    storage(device, "gi_surfel_tiles", (tiles * 2 + 1) * 4)
}

impl SurfelPool {
    pub(super) fn new(device: &wgpu::Device, capacity: u32, grid: (u32, u32)) -> Self {
        let slots = u64::from(capacity);
        Self {
            capacity,
            grid,
            fresh: true,
            world: None,
            uniform: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gi_surfel_frame"),
                size: std::mem::size_of::<super::pass::SurfelFrame>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            place: storage(device, "gi_surfel_place", slots * 16),
            normal: storage(device, "gi_surfel_normal", slots * 4),
            life: storage(device, "gi_surfel_life", slots * 8),
            stack: storage(device, "gi_surfel_stack", slots * 4),
            state: storage(device, "gi_surfel_state", STATE_WORDS * 4),
            tiles: tiles_buffer(device, grid),
            items: storage(device, "gi_surfel_items", slots * ITEMS_PER_SURFEL * 4),
        }
    }

    /// Entries the per-tile lists hold before they drop.
    pub(super) fn items(&self) -> u32 {
        u32::try_from(u64::from(self.capacity) * ITEMS_PER_SURFEL).unwrap_or(u32::MAX)
    }

    /// A new tile grid needs only new lists: they are rebuilt every frame, the surfels are kept.
    pub(super) fn regrid(&mut self, device: &wgpu::Device, grid: (u32, u32)) {
        if grid != self.grid {
            self.tiles = tiles_buffer(device, grid);
            self.grid = grid;
        }
    }
}
