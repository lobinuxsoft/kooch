//! One camera's probe tables and the level bias that keeps them from filling.

use super::bindings::{RayFrame, SplitFrame, Turned, Turns};
use super::bodies::BodySlots;
use super::normals;
use super::{CASCADES, DENSITY_RANGE, DIRECTIONS, MAP, PROBES_RANGE};
use crate::gi::GiSettings;

/// Words of one half of `counters`, `COUNT_WORDS` in `gi_split.wgsl`, and where each count starts.
const HALF: usize = 20;
const ASKED: usize = 4;
const FREED: usize = 8;
const LOST: usize = 12;
const TICK: usize = 13;
const RAYS: usize = 14;
const EXTRA: usize = 16;
/// Words of each tile: the bins its rays touched, `SPLIT_RECORD`, and its hit, `HIT_WORDS`.
const RECORD: u64 = 12 + 4;
/// Words of an extra ray: its tile, and the bins it touched, `EXTRA_RECORD`.
const EXTRA_RAY: u64 = 1 + 8;
/// Threads of a pass over the slots: a cascade starts at a whole workgroup.
pub(super) const GROUP: u32 = 64;
/// Words of a point of the screen's grid, `POINT_WORDS`.
const POINT: u64 = 2;
/// Bytes of a cascade's dispatch in `live_args`.
pub(super) const ARGS: u64 = 16;
/// Bytes of a bin's summed rays, the wider of its two halves.
const DEPOSIT: u64 = 16;
const IRRADIANCE: &str = "gi_split_irradiance";
/// The first tick after a reset: the one before it must differ from the cleared slots' 0.
const FIRST_TICK: u32 = 2;

/// Where a cascade's slots and table entries sit.
#[derive(Clone, Copy, Default)]
pub(super) struct Span {
    pub(super) slots: u32,
    pub(super) entries: u32,
    pub(super) table_at: u32,
    pub(super) slots_at: u32,
    /// Bins a probe, where they start, and bins from pole to pole.
    pub(super) bins: u32,
    pub(super) bins_at: u32,
    pub(super) theta: u32,
    /// Merged lights a probe, none in the finest, and where they start.
    outputs: u32,
    pub(super) merged_at: u32,
}

/// The render size in pixels, in rays' tiles and in points, and the extra rays it may shoot.
#[derive(Clone, Copy, Default, PartialEq)]
pub(super) struct Screen {
    pub(super) size: (u32, u32),
    pub(super) tiles: (u32, u32),
    pub(super) points: (u32, u32),
    pub(super) extra: u32,
}

/// The pool a settings file asks for.
#[derive(Clone, Copy, PartialEq)]
pub(super) struct Size {
    pub(super) probes: u32,
    pub(super) cascades: u32,
}

/// What the pool was last built or reset for.
#[derive(Clone, Copy, PartialEq)]
struct Shape {
    epoch: u32,
    spacing: f32,
    density: f32,
}

/// One camera's probes, as parallel arrays indexed by slot, and the tables that find them.
pub struct SplitPool {
    pub(super) size: Size,
    pub(super) spans: [Span; CASCADES],
    /// Entries of every table, and slots of every cascade.
    pub(super) entries: u32,
    pub(super) slots: u32,
    /// The pool's own clock: a frame that does not draw this camera does not age its probes.
    pub(super) tick: u32,
    pub(super) bodies: BodySlots,
    /// Octaves the levels are pushed coarser by.
    pub(super) bias: f32,
    shape: Option<Shape>,
    origin: glam::DVec3,
    pub(super) uniform: wgpu::Buffer,
    pub(super) rays: wgpu::Buffer,
    /// Counters, table, slot of each entry, free slots, alive, born, expiry and keys, in binding
    /// order from 1.
    pub(super) buffers: [wgpu::Buffer; 8],
    /// Deposits, bins, the rays' words, their offsets, the probes' quality and the merged light: 11,
    /// 12, 14, 17, 18, 30. The deposits are every camera's: all zero between two cameras' passes.
    pub(super) light: [wgpu::Buffer; 6],
    /// The bins each tile's rays touched and its hit, then the screen's points and the extra rays;
    /// regrown with the render size.
    pub(super) records: wgpu::Buffer,
    pub(super) screen: Screen,
    /// What the shading's ambient reads: the light, and 1 where there is any.
    pub(super) irradiance: wgpu::TextureView,
    /// Every pixel's vertex normal, and the frame its pass reads.
    pub(super) normals: wgpu::TextureView,
    pub(super) normal_frame: wgpu::Buffer,
    /// A dispatch over each cascade's live slots.
    pub(super) args: wgpu::Buffer,
    maps: wgpu::TextureView,
    pub(super) turned: Turned,
    pub(super) bound: Option<wgpu::BindGroup>,
    counts: crate::meshlet::CounterRing<{ HALF * 2 }>,
    pending: Option<usize>,
    /// The tick of the last counts the bias followed.
    read: u32,
}

fn spans_of(size: Size) -> [Span; CASCADES] {
    let mut spans = [Span::default(); CASCADES];
    let probes = size.probes;
    let (mut table_at, mut slots_at, mut bins_at, mut merged_at) = (0, 0, 0, 0);
    for (n, span) in spans.iter_mut().enumerate() {
        // A cascade that does not run starts where the last ends, so no slot is counted as its own.
        if n >= size.cascades as usize {
            *span = Span {
                table_at,
                slots_at,
                bins_at,
                merged_at,
                ..Default::default()
            };
            continue;
        }
        // A coarser cell holds about four finer probes on a surface, fewer at edges.
        let share = 1.25 / 3f32.powi(n as i32);
        let slots = if n == 0 {
            probes
        } else {
            (probes as f32 * share).ceil() as u32
        }
        .next_multiple_of(GROUP);
        let entries = (slots * 4).next_power_of_two();
        let theta = DIRECTIONS << n;
        let bins = 2 * theta * theta;
        let outputs = if n == 0 { 0 } else { bins / 4 };
        *span = Span {
            slots,
            entries,
            table_at,
            slots_at,
            bins,
            bins_at,
            theta,
            outputs,
            merged_at,
        };
        table_at += entries;
        slots_at += slots;
        bins_at += slots * bins;
        merged_at += slots * outputs;
    }
    spans
}

fn bins_of(spans: &[Span; CASCADES]) -> u64 {
    spans
        .iter()
        .map(|s| u64::from(s.slots) * u64::from(s.bins))
        .sum()
}

/// Every coarser cascade's merged lights.
fn merged_of(spans: &[Span; CASCADES]) -> u64 {
    spans
        .iter()
        .map(|s| u64::from(s.slots) * u64::from(s.outputs))
        .sum()
}

/// Light a pass stores and a later one samples.
fn light_target(device: &wgpu::Device, label: &str, size: (u32, u32)) -> wgpu::TextureView {
    device
        .create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d {
                width: size.0,
                height: size.1,
                depth_or_array_layers: 1,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: wgpu::TextureFormat::Rgba16Float,
            usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
            view_formats: &[],
        })
        .create_view(&Default::default())
}

/// The pool a settings file asks for, inside what the passes hold and one binding of this device.
pub(super) fn size_of_pool(settings: &GiSettings, device: &wgpu::Device) -> Size {
    let mut size = Size {
        probes: settings.probes.clamp(PROBES_RANGE.0, PROBES_RANGE.1),
        cascades: settings.probe_cascades.clamp(2, CASCADES as u32),
    };
    let most = device.limits().max_storage_buffer_binding_size;
    while size.probes > PROBES_RANGE.0 && bins_of(&spans_of(size)) * DEPOSIT > most {
        size.probes /= 2;
    }
    size
}

/// The finest spacing and the finest level's reach, both in metres.
pub(super) fn scale_of(settings: &GiSettings) -> (f32, f32) {
    let spacing = settings.probe_spacing.clamp(0.02, 10.0);
    let density = settings
        .probe_density
        .clamp(DENSITY_RANGE.0, DENSITY_RANGE.1);
    (spacing, spacing * density)
}

impl SplitPool {
    /// An empty pool, with the deposits of `sibling` where another camera has them.
    pub(super) fn new(
        device: &wgpu::Device,
        turns: &Turns,
        size: Size,
        sibling: Option<&SplitPool>,
    ) -> Self {
        let spans = spans_of(size);
        let bins = bins_of(&spans);
        let entries = spans.iter().map(|s| s.entries).sum::<u32>();
        let slots = spans.iter().map(|s| s.slots).sum::<u32>();
        let storage = |label: &str, words: u64, extra: wgpu::BufferUsages| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: words * 4,
                usage: wgpu::BufferUsages::STORAGE | extra,
                mapped_at_creation: false,
            })
        };
        let (table, each) = (u64::from(entries) * 2, u64::from(slots));
        let none = wgpu::BufferUsages::empty();
        let (side, columns) = MAP;
        let rows = spans[0].slots.div_ceil(columns);
        let maps = light_target(device, "gi_split_maps", (side * columns, side * rows));
        let args = storage(
            "gi_split_args",
            CASCADES as u64 * ARGS / 4,
            wgpu::BufferUsages::INDIRECT,
        );
        let deposits = sibling
            .filter(|p| p.size == size)
            .map(|p| p.light[0].clone());
        let irradiance = light_target(device, IRRADIANCE, (1, 1));
        Self {
            size,
            spans,
            entries,
            slots,
            tick: FIRST_TICK,
            bodies: BodySlots::default(),
            bias: 0.0,
            shape: None,
            origin: glam::DVec3::ZERO,
            uniform: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gi_split_frame"),
                size: size_of::<SplitFrame>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            rays: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gi_split_rays"),
                size: size_of::<RayFrame>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            light: [
                deposits.unwrap_or_else(|| storage("gi_split_deposits", bins * DEPOSIT / 4, none)),
                storage("gi_split_bins", bins * 3, none),
                storage("gi_split_ray_words", each * 3 + bins / 32, none),
                storage("gi_split_ray_offset", each, none),
                storage("gi_split_quality", each, none),
                storage("gi_split_merged", merged_of(&spans) * 2, none),
            ],
            records: storage("gi_split_records", RECORD, none),
            screen: Screen::default(),
            normals: normals::target(device, (1, 1)),
            normal_frame: device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("gi_split_normal_frame"),
                size: size_of::<normals::NormalFrame>() as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            }),
            buffers: [
                storage(
                    "gi_split_counters",
                    HALF as u64 * 2,
                    wgpu::BufferUsages::COPY_SRC,
                ),
                storage("gi_split_table", table, none),
                storage("gi_split_slot_of", table, none),
                storage("gi_split_free", each * 2, none),
                storage("gi_split_alive", each, none),
                storage("gi_split_born", each, none),
                storage("gi_split_expiry", each, none),
                storage("gi_split_keys", each * 4, none),
            ],
            turned: Turned::new(device, turns, &args, &maps, &irradiance),
            irradiance,
            args,
            maps,
            bound: None,
            counts: crate::meshlet::CounterRing::new(device, "gi_split_counters"),
            pending: None,
            read: 0,
        }
    }

    /// How many cascades run, two at least.
    pub(super) fn cascades(&self) -> usize {
        self.size.cascades as usize
    }

    /// Where the bins' weights start in `bins`, after two words a bin, and the lit bits in
    /// `ray_words`, after three words a slot.
    pub(super) fn parts(&self) -> [u32; 2] {
        [bins_of(&self.spans) as u32 * 2, self.slots * 3]
    }

    /// The irradiance the shading's ambient reads.
    pub fn irradiance(&self) -> &wgpu::TextureView {
        &self.irradiance
    }

    /// Regrows what follows the render size: all of it is rewritten every frame.
    pub(super) fn fit_screen(&mut self, device: &wgpu::Device, turns: &Turns, screen: Screen) {
        if self.screen == screen {
            return;
        }
        if self.screen.size != screen.size {
            self.irradiance = light_target(device, IRRADIANCE, screen.size);
            self.normals = normals::target(device, screen.size);
            self.turned = Turned::new(device, turns, &self.args, &self.maps, &self.irradiance);
        }
        self.screen = screen;
        let area = |(x, y): (u32, u32)| u64::from(x) * u64::from(y);
        // Fresh and zeroed, so no tile bounces from a hit of the old size.
        let words = area(screen.tiles) * RECORD
            + area(screen.points) * POINT
            + u64::from(screen.extra) * EXTRA_RAY;
        self.records = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("gi_split_records"),
            size: words * 4,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
    }

    /// Moves the clock on and returns whether every probe starts over: another scene or another
    /// cell size. A rebase only drops the world's, the bodies' cells being their own.
    pub(super) fn advance(&mut self, world: (u32, glam::DVec3), settings: &GiSettings) -> bool {
        let (spacing, reach) = scale_of(settings);
        let shape = Some(Shape {
            epoch: world.0,
            spacing,
            density: reach / spacing,
        });
        let reset = self.shape != shape;
        self.shape = shape;
        if self.origin != world.1 {
            self.origin = world.1;
            self.bodies.rebase();
        }
        self.tick = self.tick.wrapping_add(1).max(FIRST_TICK);
        reset
    }

    /// Copies this frame's counters into a free ring slot, mapped by [`Self::note_counts`] after
    /// the submit.
    pub(super) fn copy_counts(&mut self, encoder: &mut wgpu::CommandEncoder) {
        self.counts.drain_ready();
        self.pending = self.counts.acquire_slot();
        if let Some(slot) = self.pending {
            self.counts.write_copy(encoder, &self.buffers[0], 0, slot);
        }
    }

    /// Maps the slot copied this frame, steers the bias by the last counts read, and notes them on
    /// a capture's `gi probes`.
    pub fn note_counts(&mut self, scopes: Option<&kooch_core::gpu::GpuScopes>) {
        if let Some(slot) = self.pending.take() {
            self.counts.submit_readback(slot);
        }
        let Some(counts) = self.counts.last_frame_counts() else {
            return;
        };
        let (first, second) = counts.split_at(HALF);
        let (now, last) = if first[TICK] > second[TICK] {
            (first, second)
        } else {
            (second, first)
        };
        if now[TICK] != self.read {
            self.read = now[TICK];
            self.steer(now, last);
        }
        if let Some(scopes) = scopes {
            scopes.note(
                "gi probes",
                format!(
                    "c0={} c1={} c2={} c3={} born={} lost={} rays={} extra={} bias={:.2}",
                    now[0],
                    now[1],
                    now[2],
                    now[3],
                    now[ASKED],
                    now[LOST],
                    now[RAYS],
                    now[EXTRA].min(self.screen.extra),
                    self.bias,
                ),
            );
        }
    }

    /// Up by half the octaves that would bring the fullest cascade to 75 %, down slowly, so a
    /// spike of probes does not leave the levels coarse.
    fn steer(&mut self, now: &[u32], last: &[u32]) {
        let full = self
            .spans
            .iter()
            .enumerate()
            .filter(|(_, span)| span.slots > 0)
            .map(|(n, span)| {
                let refused = now[ASKED + n].saturating_sub(last[FREED + n]);
                (now[n] + refused) as f32 / span.slots as f32
            })
            .fold(0.0, f32::max);
        if full > 0.85 {
            self.bias = (self.bias + ((full / 0.75).log2() / 4.0).max(0.05)).min(8.0);
        } else if full < 0.7 {
            self.bias = (self.bias - 0.01).max(0.0);
        }
    }
}
