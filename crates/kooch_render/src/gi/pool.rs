//! The surfel pool's buffers, one set per camera.

/// Froxel list entries per surfel: two froxels a side and one or two slices deep, ~8 on average.
const ITEMS_PER_SURFEL: u64 = 16;
/// The froxel grid's depth slices and smallest side in pixels, as `SURFEL_SLICES` and
/// `SURFEL_FROXEL_MIN` in `gi_surfels.wgsl`.
const SLICES: u32 = 128;
const FROXEL_MIN: f32 = 16.0;
/// What the shading's ambient reads (#2150).
pub(super) const IRRADIANCE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// One camera's surfels, as parallel arrays indexed by slot, the froxel grid's lists, and the
/// irradiance it resolves for the shading.
pub struct SurfelPool {
    pub(super) capacity: u32,
    /// Froxels in the grid, sized by the render size and the surfels' radius in pixels.
    pub(super) cells: u32,
    /// Which half of `lists` is this frame's alive list; flips every frame.
    pub(super) flip: bool,
    /// Whether the next frame starts from an empty pool.
    pub(super) fresh: bool,
    /// The scene epoch and floating origin the positions were written in.
    pub(super) world: Option<(u32, glam::DVec3)>,
    /// The spawn radius the live surfels were sized with.
    pub(super) pixels: f32,
    pub(super) uniform: wgpu::Buffer,
    pub(super) place: wgpu::Buffer,
    pub(super) meta: wgpu::Buffer,
    pub(super) lists: wgpu::Buffer,
    pub(super) state: wgpu::Buffer,
    pub(super) grid: wgpu::Buffer,
    pub(super) items: wgpu::Buffer,
    pub(super) sh: wgpu::Buffer,
    /// Two `vec4<u32>` a slot: the instance a surfel rides and where on it.
    pub(super) anchor: wgpu::Buffer,
    /// The resolve's output, the filter's middle step, and what the shading reads.
    pub(super) raw: wgpu::TextureView,
    pub(super) across: wgpu::TextureView,
    pub(super) irradiance: wgpu::TextureView,
    /// The filter's three strides.
    pub(super) hops: [wgpu::Buffer; 3],
    /// The gathered light a pixel, last frame's and this frame's, swapped each frame with `flip`.
    pub(super) history: [wgpu::TextureView; 2],
    /// The matrix and eye `history` was last written with; `None` when it is not this view's.
    pub(super) last: Option<(glam::Mat4, glam::Vec3)>,
    /// The multiscale mean estimator's state, 16 bytes a slot.
    pub(super) estimate: wgpu::Buffer,
    /// What each slot learnt of the albedo under it, rgba8 (#2158).
    pub(super) albedo: wgpu::Buffer,
    /// webgiya's guiding lobes, 72 f32 a slot, and radial depth, 16 moments a slot (#2166).
    pub(super) guiding: wgpu::Buffer,
    pub(super) radial: wgpu::Buffer,
    /// src-dgi's intervals (#2178), rgba16f: 16 a slot for c0, then 64 a fourth slot for c1.
    pub(super) cascades: wgpu::Buffer,
    /// Whether the rays run as src-dgi's cascades this frame.
    pub(super) cascaded: bool,
    /// This frame's bindings, kept from the update for the paint after the shading.
    pub(super) bound: Option<wgpu::BindGroup>,
    /// `state` read back for the capture, and the ring slot this frame copied into.
    pub(super) requests: crate::meshlet::CounterRing<{ super::requests::STATE_WORDS }>,
    pub(super) pending: Option<usize>,
}

fn storage(device: &wgpu::Device, label: &str, size: u64) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: size.max(16),
        usage: wgpu::BufferUsages::STORAGE,
        mapped_at_creation: false,
    })
}

/// The froxels a render size holds at two surfel radii a side, as `froxel_dims` in the shader.
fn froxels_of(size: (u32, u32), pixels: f32) -> u32 {
    let side = (2.0 * pixels).max(FROXEL_MIN);
    let across = |n: u32| (n.max(1) as f32 / side).ceil() as u32;
    across(size.0)
        .saturating_mul(across(size.1))
        .saturating_mul(SLICES)
}

fn grid_buffer(device: &wgpu::Device, cells: u32) -> wgpu::Buffer {
    // Each froxel's count, then its first item.
    storage(device, "gi_surfel_grid", u64::from(cells) * 2 * 4)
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

/// Strides 2, 4 and 8 reach 28 pixels, about a surfel's radius at the default spawn size.
fn hop_buffer(device: &wgpu::Device, stride: i32) -> wgpu::Buffer {
    use wgpu::util::DeviceExt;
    device.create_buffer_init(&wgpu::util::BufferInitDescriptor {
        label: Some("gi_filter_hop"),
        contents: bytemuck::cast_slice(&[stride, 0, 0, 0]),
        usage: wgpu::BufferUsages::UNIFORM,
    })
}

impl SurfelPool {
    pub(super) fn new(device: &wgpu::Device, capacity: u32, size: (u32, u32)) -> Self {
        let slots = u64::from(capacity);
        let cells = froxels_of(size, FROXEL_MIN / 2.0);
        Self {
            capacity,
            cells,
            flip: false,
            fresh: true,
            world: None,
            pixels: 0.0,
            uniform: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gi_surfel_frame"),
                size: std::mem::size_of::<super::pass::SurfelFrame>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            place: storage(device, "gi_surfel_place", slots * 16),
            meta: storage(device, "gi_surfel_meta", slots * 16),
            lists: storage(device, "gi_surfel_lists", slots * 3 * 4),
            state: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gi_surfel_state"),
                size: super::requests::STATE_WORDS as u64 * 4,
                usage: wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC,
                mapped_at_creation: false,
            }),
            grid: grid_buffer(device, cells),
            items: storage(device, "gi_surfel_items", slots * ITEMS_PER_SURFEL * 4),
            sh: storage(device, "gi_surfel_sh", slots * 24),
            anchor: storage(device, "gi_surfel_anchor", slots * 32),
            raw: irradiance_view(device, size),
            across: irradiance_view(device, size),
            irradiance: irradiance_view(device, size),
            hops: [2, 4, 8].map(|stride| hop_buffer(device, stride)),
            history: [irradiance_view(device, size), irradiance_view(device, size)],
            last: None,
            estimate: storage(device, "gi_surfel_estimate", slots * 16),
            albedo: storage(device, "gi_surfel_albedo", slots * 4),
            guiding: storage(device, "gi_surfel_guiding", slots * 72 * 4),
            radial: storage(device, "gi_surfel_radial", slots * 16 * 16),
            cascades: storage(device, "gi_surfel_cascades", slots * 32 * 8),
            cascaded: false,
            bound: None,
            requests: crate::meshlet::CounterRing::new(device, "gi_surfel_state"),
            pending: None,
        }
    }

    /// Entries the per-tile lists hold before they drop.
    pub(super) fn items(&self) -> u32 {
        u32::try_from(u64::from(self.capacity) * ITEMS_PER_SURFEL).unwrap_or(u32::MAX)
    }

    /// Regrows the froxel grid when the render size or the radius changes its cell count: the grid
    /// is rebuilt every frame, so nothing in it is lost.
    pub(super) fn fit_grid(&mut self, device: &wgpu::Device, size: (u32, u32), pixels: f32) {
        let cells = froxels_of(size, pixels);
        if cells != self.cells {
            self.cells = cells;
            self.grid = grid_buffer(device, cells);
        }
    }

    /// A new render size needs a new irradiance target; the surfels are kept.
    pub(super) fn resize(&mut self, device: &wgpu::Device, size: (u32, u32)) {
        let have = self.irradiance.texture().size();
        if (have.width, have.height) != (size.0.max(1), size.1.max(1)) {
            self.raw = irradiance_view(device, size);
            self.across = irradiance_view(device, size);
            self.irradiance = irradiance_view(device, size);
            self.history = [irradiance_view(device, size), irradiance_view(device, size)];
            self.last = None;
        }
    }

    /// The render size the irradiance was resolved at.
    pub(super) fn render_size(&self) -> (u32, u32) {
        let size = self.raw.texture().size();
        (size.width, size.height)
    }

    /// The irradiance the shading's ambient reads, resolved this frame.
    pub fn irradiance(&self) -> &wgpu::TextureView {
        &self.irradiance
    }
}
