//! The surfel pool's buffers, one set per camera.

/// List entries per surfel: one near the camera spans several tiles.
/// Listed over twice its radius (`SURFEL_REACH`), a surfel covers four times the tiles it did.
const ITEMS_PER_SURFEL: u64 = 16;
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
    pub(super) uniform: wgpu::Buffer,
    pub(super) place: wgpu::Buffer,
    pub(super) meta: wgpu::Buffer,
    pub(super) stack: wgpu::Buffer,
    pub(super) state: wgpu::Buffer,
    pub(super) tiles: wgpu::Buffer,
    pub(super) items: wgpu::Buffer,
    pub(super) sh: wgpu::Buffer,
    /// The resolve's output, the filter's middle step, and what the shading reads.
    pub(super) raw: wgpu::TextureView,
    pub(super) across: wgpu::TextureView,
    pub(super) irradiance: wgpu::TextureView,
    /// The filter's two directions.
    pub(super) hops: [wgpu::Buffer; 2],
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

/// Four taps either side, three pixels apart: the filter reaches about a surfel's radius.
fn hop_buffer(device: &wgpu::Device, step: [i32; 2]) -> wgpu::Buffer {
    use wgpu::util::DeviceExt;
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("gi_filter_hop"),
        contents: bytemuck::cast_slice(&[step[0], step[1], 4, 0]),
        usage: wgpu::BufferUsages::UNIFORM,
    })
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
            raw: irradiance_view(device, size),
            across: irradiance_view(device, size),
            irradiance: irradiance_view(device, size),
            hops: [hop_buffer(device, [3, 0]), hop_buffer(device, [0, 3])],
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
            self.raw = irradiance_view(device, size);
            self.across = irradiance_view(device, size);
            self.irradiance = irradiance_view(device, size);
        }
    }

    /// The irradiance the shading's ambient reads, resolved this frame.
    pub fn irradiance(&self) -> &wgpu::TextureView {
        &self.irradiance
    }
}
