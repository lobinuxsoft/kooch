//! The surfel pool's buffers, one set per camera.

/// List entries per surfel: one near the camera spans several tiles.
const ITEMS_PER_SURFEL: u64 = 4;
/// The counters `gi_surfels.wgsl` keeps in `state`.
const STATE_WORDS: u64 = 8;
/// What the shading's ambient reads (#2150).
pub(super) const IRRADIANCE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// One camera's surfels, as parallel arrays indexed by slot, its per-tile lists, and the
/// irradiance it resolves for the shading.
pub struct SurfelPool {
    pub(super) capacity: u32,
    pub(super) grid: (u32, u32),
    /// Whether the next frame starts from an empty pool.
    pub(super) fresh: bool,
    /// The scene epoch and floating origin the positions were written in.
    pub(super) world: Option<(u32, glam::DVec3)>,
    /// Last frame's matrix, which drew the radiance this frame's rays read.
    pub(super) previous: Option<glam::Mat4>,
    pub(super) uniform: wgpu::Buffer,
    pub(super) place: wgpu::Buffer,
    pub(super) meta: wgpu::Buffer,
    pub(super) stack: wgpu::Buffer,
    pub(super) state: wgpu::Buffer,
    pub(super) tiles: wgpu::Buffer,
    pub(super) items: wgpu::Buffer,
    pub(super) sh: wgpu::Buffer,
    pub(super) irradiance: wgpu::TextureView,
    /// This frame's bindings, kept from the update for the paint after the shading.
    pub(super) bound: Option<wgpu::BindGroup>,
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

fn irradiance_view(device: &wgpu::Device, size: (u32, u32)) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some("gi_irradiance"),
            size: wgpu::Extent3d {
                width: size.0.max(1),
                height: size.1.max(1),
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: IRRADIANCE_FORMAT,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&wgpu::TextureViewDescriptor::default())
}

impl SurfelPool {
    pub(super) fn new(
        device: &wgpu::Device,
        capacity: u32,
        size: (u32, u32),
        grid: (u32, u32),
    ) -> Self {
        let slots = u64::from(capacity);
        Self {
            capacity,
            grid,
            fresh: true,
            world: None,
            previous: None,
            uniform: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gi_surfel_frame"),
                size: std::mem::size_of::<super::pass::SurfelFrame>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            place: storage(device, "gi_surfel_place", slots * 16),
            meta: storage(device, "gi_surfel_meta", slots * 16),
            stack: storage(device, "gi_surfel_stack", slots * 4),
            state: storage(device, "gi_surfel_state", STATE_WORDS * 4),
            tiles: tiles_buffer(device, grid),
            items: storage(device, "gi_surfel_items", slots * ITEMS_PER_SURFEL * 4),
            sh: storage(device, "gi_surfel_sh", slots * 24),
            irradiance: irradiance_view(device, size),
            bound: None,
        }
    }

    /// Entries the per-tile lists hold before they drop.
    pub(super) fn items(&self) -> u32 {
        u32::try_from(u64::from(self.capacity) * ITEMS_PER_SURFEL).unwrap_or(u32::MAX)
    }

    /// A new render size needs new lists and a new irradiance target; the surfels are kept.
    pub(super) fn resize(&mut self, device: &wgpu::Device, size: (u32, u32), grid: (u32, u32)) {
        if grid != self.grid {
            self.tiles = tiles_buffer(device, grid);
            self.grid = grid;
        }
        let have = self.irradiance.texture().size();
        if (have.width, have.height) != (size.0.max(1), size.1.max(1)) {
            self.irradiance = irradiance_view(device, size);
        }
    }

    /// The irradiance the shading's ambient reads, resolved this frame.
    pub fn irradiance(&self) -> &wgpu::TextureView {
        &self.irradiance
    }
}
