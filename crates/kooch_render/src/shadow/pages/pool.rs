//! The physical page pool and its table (#866).

use super::PageConfig;

/// Words per page in the table the SHADING reads: the slot, the content stamp, the LOD hint.
/// Mirrors `PAGE_READ` in `page_table.wgsl`, which is where the reason lives.
pub const PAGE_READ: u32 = 3;

/// Words per page in the table only the PAGE PASSES touch: the frame requested, the listing, the
/// frame allocated.
pub const PAGE_WORK: u32 = 3;

/// The widest of the two, which is what the device's binding limit is spent on (#1579).
pub const PAGE_WIDEST: u32 = if PAGE_READ > PAGE_WORK {
    PAGE_READ
} else {
    PAGE_WORK
};

/// `KOOCH_SHADOW_POOL_PAGES`, read once.
pub fn pages_from_environment() -> u32 {
    static PAGES: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *PAGES.get_or_init(|| {
        std::env::var("KOOCH_SHADOW_POOL_PAGES")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(DEFAULT_PAGES)
            .clamp(PAGES_RANGE.0, PAGES_RANGE.1)
    })
}

/// What the pool is sized to when nobody says otherwise.
pub const DEFAULT_PAGES: u32 = 2048;

/// What the pool may be sized to.
pub const PAGES_RANGE: (u32, u32) = (4, 8192);

/// Views a single pool may hold page tables for.
pub const VIEWS_RANGE: (u32, u32) = (1, 8);

/// How the physical pool is laid out.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolConfig {
    /// Physical pages the budget asks for, shared by every view. Epic's
    /// default is 4096; see [`POOL_PAGES`](super::POOL_PAGES).
    pub pages: u32,
    /// Cameras with a page table of their own; they all draw from the same pages.
    pub views: u32,
    /// Pages a layer may hold across, from the device's texture limit (#1016).
    pub row_cap: u32,
}

impl Default for PoolConfig {
    fn default() -> Self {
        Self {
            pages: pages_from_environment(),
            views: 1,
            // No device has spoken yet; `fit_atlas` is what narrows it.
            row_cap: u32::MAX,
        }
    }
}

impl PoolConfig {
    /// The same pool, told how wide a layer the device can hold.
    pub fn fit_atlas(mut self, max_side: u32, page: u32) -> Self {
        let device = (max_side / page.max(1)).max(1);
        // 🔴 An override that can only make the layer SMALLER, and it exists because the multi-layer
        // path is otherwise unreachable where anyone can look at it.
        self.row_cap = row_cap_from_environment().unwrap_or(device).min(device);
        self
    }

    /// The same pool, with a page table for each of `views` cameras.
    pub fn with_views(self, views: u32) -> Self {
        Self {
            views: views.clamp(VIEWS_RANGE.0, VIEWS_RANGE.1),
            ..self
        }
    }

    fn clamped(&self) -> (u32, u32) {
        (
            self.pages.clamp(PAGES_RANGE.0, PAGES_RANGE.1),
            self.views.clamp(VIEWS_RANGE.0, VIEWS_RANGE.1),
        )
    }

    /// Pages across one layer, in both axes. 🔴 Not divided by the views: every view draws from the
    /// whole pool, so a camera that is not drawing holds nothing (#2130).
    pub fn per_row(&self) -> u32 {
        let pages = self.clamped().0;
        let square = (pages as f64).sqrt().ceil().max(1.0) as u32;
        square.min(self.row_cap.max(1))
    }

    /// Pages ONE LAYER holds. `page_place` reads a slot as
    /// `slot % slice` inside the layer and `slot / slice` for the layer
    /// itself, so this is the number the shaders address by.
    pub fn slice(&self) -> u32 {
        self.per_row().pow(2)
    }

    /// The atlas's array depth: as many layers as the budget needs (#1016).
    pub fn layers(&self) -> u32 {
        self.clamped().0.div_ceil(self.slice().max(1)).max(1)
    }

    /// Cameras with a page table of their own, clamped to what the layout allows.
    pub fn view_count(&self) -> u32 {
        self.clamped().1
    }

    /// Pages the pool really holds, shared by every view.
    pub fn total(&self) -> u32 {
        self.slice() * self.layers()
    }

    /// What the atlas costs, at `Depth32Float`.
    pub fn atlas_bytes(&self, config: PageConfig) -> u64 {
        self.total() as u64 * config.page_bytes()
    }
}

/// How long a page outlives the frame that asked for it.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PoolLife {
    /// This frame's index, counting up for the process's lifetime.
    pub frame: u32,
    /// Frames a page may go unrequested before it is evicted.
    pub max_age: u32,
    /// Set when the pool was just rebuilt, which evicts everything: a
    /// slot recorded against the old atlas names a different page in the
    /// new one.
    pub rebuilt: bool,
}

impl Default for PoolLife {
    fn default() -> Self {
        Self {
            frame: 0,
            max_age: age_from_environment(),
            rebuilt: false,
        }
    }
}

impl PoolLife {
    /// The uniform's `life` field.
    pub fn words(&self) -> [u32; 4] {
        [self.frame, self.max_age, u32::from(self.rebuilt), 0]
    }
}

/// Frames a page survives unrequested when nobody says otherwise.
pub const DEFAULT_MAX_AGE: u32 = 60;

/// How long a page survives unrequested, when nobody says otherwise.
pub const DEFAULT_AGE_SECONDS: f32 = 1.0;

/// `KOOCH_SHADOW_ROW_CAP`, read once — pages a layer may hold across.
pub fn row_cap_from_environment() -> Option<u32> {
    static CAP: std::sync::OnceLock<Option<u32>> = std::sync::OnceLock::new();
    *CAP.get_or_init(|| {
        let cap = std::env::var("KOOCH_SHADOW_ROW_CAP")
            .ok()
            .and_then(|v| v.parse::<u32>().ok())
            .filter(|c| *c > 0);
        if let Some(cap) = cap {
            tracing::info!(
                target: "kooch_render::shadow",
                cap,
                "KOOCH_SHADOW_ROW_CAP: the atlas layer is narrowed on purpose",
            );
        }
        cap
    })
}

/// `KOOCH_SHADOW_PAGE_SECONDS`, read once.
pub fn age_seconds() -> f32 {
    static SECONDS: std::sync::OnceLock<f32> = std::sync::OnceLock::new();
    *SECONDS.get_or_init(|| {
        std::env::var("KOOCH_SHADOW_PAGE_SECONDS")
            .ok()
            .and_then(|v| v.parse::<f32>().ok())
            .filter(|s| *s > 0.0)
            .unwrap_or(DEFAULT_AGE_SECONDS)
            .min(16.0)
    })
}

/// `KOOCH_SHADOW_PAGE_AGE`, read once. See [`PoolLife`] for why the
/// default is long rather than short.
pub fn age_from_environment() -> u32 {
    static AGE: std::sync::OnceLock<u32> = std::sync::OnceLock::new();
    *AGE.get_or_init(|| {
        std::env::var("KOOCH_SHADOW_PAGE_AGE")
            .ok()
            .and_then(|v| v.parse().ok())
            .unwrap_or(DEFAULT_MAX_AGE)
            .min(1024)
    })
}

/// The page table and the allocator's state, rebuilt when the pool is resized.
pub struct PagePool {
    /// The FLAT page table the shading reads: `PAGE_READ` words per VIRTUAL page, indexed by the
    /// page id itself. See `page_table.wgsl` for the layout and for why the hash this replaced is
    /// gone.
    slots: wgpu::Buffer,

    /// The same table's other half, touched only by the page passes.
    ///
    /// 🔴 Two buffers, split by which pass reads a word rather than by what the word means. One
    /// cell of six words made the widest binding six words per addressable page, and the binding
    /// limit is what capped the light count (#1579). Split, the widest is three.
    work: wgpu::Buffer,

    /// `[free count, cursor, free[total], owner[total]]`, shared by every view. The owner words are
    /// the only record of who holds a slot; `page_mark_pool.wgsl` rebuilds the list from them (#2130).
    alloc: wgpu::Buffer,
    config: PoolConfig,
    /// Virtual pages the table holds entries for, across every view.
    entries: u32,
}

impl PagePool {
    pub fn new(device: &wgpu::Device, config: PoolConfig) -> Self {
        // 🔴 Said out loud because a BUILD has no Shadow pages panel. Once per process: every scene
        // change rebuilds the pool, and a layout repeated on each one buried the console.
        static SAID: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
        macro_rules! layout {
            ($level:expr) => {
                tracing::event!(
                    target: "kooch_render::shadow",
                    $level,
                    pages = config.pages,
                    views = config.view_count(),
                    per_row = config.per_row(),
                    per_layer = config.slice(),
                    layers = config.layers(),
                    total = config.total(),
                    "the shadow page atlas is laid out",
                )
            };
        }
        // `event!` takes its level as a constant, hence the macro rather than a variable.
        if SAID.swap(true, std::sync::atomic::Ordering::Relaxed) {
            layout!(tracing::Level::DEBUG);
        } else {
            layout!(tracing::Level::INFO);
        }
        Self {
            slots: table_buffer(device, "shadow_page_read", PAGE_READ),
            work: table_buffer(device, "shadow_page_work", PAGE_WORK),
            alloc: table_buffer(device, "shadow_page_alloc", alloc_words(config)),
            config,
            entries: 1,
        }
    }

    /// What the page table holds on the device — not the atlas, which the rasterizer owns.
    pub fn device_bytes(&self) -> u64 {
        kooch_core::gpu::buffer_bytes(&[&self.slots, &self.work, &self.alloc])
    }

    pub fn config(&self) -> PoolConfig {
        self.config
    }

    /// Virtual pages the table holds entries for.
    pub fn entries(&self) -> u32 {
        self.entries
    }

    /// Resizes if the pool changed, and reports whether it did.
    pub fn resize(&mut self, device: &wgpu::Device, config: PoolConfig) -> bool {
        if config == self.config {
            return false;
        }
        let entries = self.entries;
        *self = Self::new(device, config);
        self.ensure_entries(device, entries);
        true
    }

    /// Grows the table to `entries` virtual pages, and reports whether the buffers were replaced —
    /// in which case every entry is gone and the caller flags a rebuild.
    pub fn ensure_entries(&mut self, device: &wgpu::Device, entries: u32) -> bool {
        if entries <= self.entries {
            return false;
        }
        self.slots = table_buffer(device, "shadow_page_read", entries * PAGE_READ);
        self.work = table_buffer(device, "shadow_page_work", entries * PAGE_WORK);
        self.alloc = table_buffer(device, "shadow_page_alloc", alloc_words(self.config));
        self.entries = entries;
        true
    }

    pub fn slots(&self) -> &wgpu::Buffer {
        &self.slots
    }

    /// The half only the page passes touch.
    pub fn work(&self) -> &wgpu::Buffer {
        &self.work
    }

    pub fn alloc(&self) -> &wgpu::Buffer {
        &self.alloc
    }

    /// Empties the WHOLE table and resets the allocator, every view's entries included.
    pub fn clear(&self, encoder: &mut wgpu::CommandEncoder) {
        encoder.clear_buffer(&self.slots, 0, None);
        encoder.clear_buffer(&self.alloc, 0, None);
    }
}

/// The free count and cursor, then the free list and the owners, one word per slot each.
fn alloc_words(config: PoolConfig) -> u32 {
    2 + 2 * config.total()
}

fn table_buffer(device: &wgpu::Device, label: &str, entries: u32) -> wgpu::Buffer {
    device.create_buffer(&wgpu::BufferDescriptor {
        label: Some(label),
        size: entries as u64 * 4,
        usage: wgpu::BufferUsages::STORAGE
            | wgpu::BufferUsages::COPY_DST
            | wgpu::BufferUsages::COPY_SRC,
        mapped_at_creation: false,
    })
}

/// What the allocator did, alongside what marking found.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PoolCounts {
    /// Pages that asked for a physical slot.
    pub claims: u32,
    /// Requests that found their page ALREADY RESIDENT, so nothing was allocated and nothing has to
    /// be rasterised again.
    pub reused: u32,
    /// Resident pages this view carried over — requested recently enough
    /// not to be evicted.
    pub alive: u32,
    /// Pages freed this frame for going unrequested past `max_age`.
    pub evicted: u32,
    /// Entries that named a slot another page owns, dropped before anything read them.
    /// 🔴 Always zero, or something wrote a slot without going through its owner.
    pub orphaned: u32,
    /// Claims past the end of the pool. Non-zero means pages went unshadowed this frame; Epic's own
    /// overflow shows up as checkerboard corruption, so the counter exists to name it before anyone
    /// has to recognise it by sight.
    pub overflow: u32,
    /// Marked pages the seating plan turned away: their rank was past the cutoff the slice's budget
    /// reaches (#942).
    pub denied: u32,
    /// Residents evicted by pressure rather than by age: the plan did not fund their rank this
    /// frame, so their seat went to a higher rank. Persistent churn here with a still camera means
    /// the demand is oscillating around the cutoff.
    pub preempted: u32,
    /// The rank the plan funded down to. `RANKS` (32) when everything
    /// fit; the sun's clipmap occupies ranks 0..17, the local chains
    /// the ranks after it, coarsest first.
    pub cutoff: u32,
    /// Levels of resolution the LOCAL lights are marked coarser than
    /// the screen asked for (#943). Zero when the demand fits; each
    /// step is a quarter of the pages. Locals pay before the sun.
    pub bias_local: u32,
    /// Levels the SUN is marked coarser. Paid only once the locals
    /// have given up `LOCAL_BIAS_MAX` levels and the demand still does
    /// not fit — the shadow everyone sees degrades last.
    pub bias_sun: u32,
    /// Slots some view owns after this frame was seated, across the whole shared pool.
    pub held: u32,
    /// Slots nobody owns after this frame was seated.
    pub free: u32,
    /// Pages the frame's screen asked for — the total `plan_view` budgeted against.
    pub demand: u32,
    /// Slots taken off the frame's free list.
    pub taken: u32,
    /// Slots whose owner this view cleared.
    pub released: u32,
    /// Physical pages in the pool every view shares, so the numbers above are readable without
    /// knowing how the build was configured.
    pub capacity: u32,
}

impl PoolCounts {
    /// Slots the pool is holding after this frame: what survived the ageing, plus what was
    /// allocated on top of it.
    pub fn allocated(&self) -> u32 {
        // `alive` is counted by the ageing, BEFORE the seat passes run;
        // what pressure then preempted is no longer held.
        (self.alive + self.claims)
            .saturating_sub(self.preempted)
            .min(self.capacity)
    }

    /// Pages the frame marked and could not spend a slot on, because
    /// nothing draws them yet.
    pub fn unspent(&self, resident: u32) -> u32 {
        resident.saturating_sub(self.claims + self.reused)
    }

    /// Requests that reached the pool at all — a reuse or an allocation.
    pub fn requests(&self) -> u32 {
        self.claims + self.reused
    }

    /// How much of this frame's work the pool answered from what it already had, as a percentage.
    pub fn hit_rate(&self) -> f32 {
        let requests = self.requests();
        if requests == 0 {
            return 0.0;
        }
        self.reused as f32 / requests as f32 * 100.0
    }

    /// How full the pool ran, as a percentage.
    pub fn load(&self) -> f32 {
        if self.capacity == 0 {
            return 0.0;
        }
        self.allocated() as f32 / self.capacity as f32 * 100.0
    }
}

#[cfg(test)]
mod atlas_layer_tests;
